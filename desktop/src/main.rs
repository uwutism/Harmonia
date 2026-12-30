#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harmonia_shared::artwork::{
    crop_and_resize_rgba, crop_resize_encode_png, inspect_image_bytes, normalized_square_crop,
    DEFAULT_PLAYLIST_ARTWORK_SIZE, MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES,
};
use harmonia_shared::i18n::SUPPORTED_LANGUAGES;
use harmonia_shared::motion::MotionSpec;
use harmonia_shared::theme::{
    derive_theme_tokens, hsv_to_rgb, mix_rgb, parse_hsl_channels, rgb_to_hsl, rgb_to_hsv,
    AppearanceMode, ContrastSeverity, CustomThemeConfig, RgbColor, ThemeColorSlot,
    ThemeColorTarget, ThemeEditorState, ThemePreferences,
};
use harmonia_shared::{
    discover_lan_servers, merge_endpoints, resolve_server_endpoint, resolve_track_credit_pairs,
    search_catalog, AddPlaylistTrackRequest, Album, ApiClient, Artist, BestSearchResult, Device,
    DiscoveredServer, EndpointResolutionError, PairingPayload, PendingPairingRequest, Playlist,
    PlaylistDetail, PlaylistTrackEntry, RenamePlaylistRequest, ReorderPlaylistTracksRequest,
    SearchResponse, SharedError, Track, Uuid, DISCOVERY_DEFAULT_PORT,
};
use slint::{ComponentHandle, LogicalSize, ModelRc, VecModel, WindowSize};

#[cfg(feature = "embedded-server")]
mod embedded_server;
mod folder_picker;
mod i18n;
#[cfg(feature = "lite")]
mod lite_library;
mod pairing;
mod renderer;
mod snapshot;
mod streaming;
mod sync;
mod tailscale;
mod window_chrome;

use chrono::Utc;
use i18n::{LibraryCounts, Locale, PairingState, StatusState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RepeatMode {
    Off,
    Track,
    Album,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct MetadataEditBaseline {
    track_id: String,
    title: String,
    artists_csv: String,
    album: String,
    year: String,
    genre: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum AlbumSortMode {
    #[default]
    ReleaseYear = 0,
    Artist = 1,
    Title = 2,
    YearGroupedByArtist = 3,
}

impl AlbumSortMode {
    fn from_i32(raw: i32) -> Self {
        match raw {
            0 => Self::ReleaseYear,
            1 => Self::Artist,
            2 => Self::Title,
            3 => Self::YearGroupedByArtist,
            _ => Self::ReleaseYear,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SortDirection {
    Asc,
    #[default]
    Desc,
}

impl SortDirection {
    fn flip(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }

    fn is_desc(self) -> bool {
        matches!(self, Self::Desc)
    }
}

#[derive(Debug, Clone, Default)]
struct ThemeUiState {
    editor: ThemeEditorState,
    error: String,
    os_prefers_dark: Option<bool>,
    os_reduced_motion: bool,
    blur_forced_off: bool,
    os_poll_ticks: u8,
}

#[cfg(target_os = "windows")]
fn detect_os_prefers_dark() -> Option<bool> {
    use std::ffi::c_void;
    const HKEY_CURRENT_USER: isize = -2147483647i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    let sub_key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value_name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut value: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub_key.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast::<c_void>(),
            &mut size,
        )
    };
    if status == 0 && size == std::mem::size_of::<u32>() as u32 {
        Some(value == 0)
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn detect_os_prefers_dark() -> Option<bool> {
    if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            if s.contains("prefer-dark") {
                return Some(true);
            }
            if s.contains("prefer-light") {
                return Some(false);
            }
        }
    }
    if let Ok(theme) = std::env::var("GTK_THEME") {
        let lower = theme.to_ascii_lowercase();
        if lower.contains("dark") {
            return Some(true);
        }
        if lower.contains("light") {
            return Some(false);
        }
    }
    if let Ok(colorfgbg) = std::env::var("COLORFGBG") {
        if let Some(bg) = colorfgbg
            .rsplit(';')
            .next()
            .and_then(|v| v.parse::<u8>().ok())
        {
            return Some(bg <= 6 || bg == 8);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn detect_os_reduced_motion() -> bool {
    use std::ffi::c_void;
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut c_void,
            f_win_ini: u32,
        ) -> i32;
    }

    let mut anim_enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut anim_enabled as *mut i32).cast::<c_void>(),
            0,
        )
    };
    if ok != 0 {
        anim_enabled == 0
    } else {
        false
    }
}

#[cfg(not(target_os = "windows"))]
fn detect_os_reduced_motion() -> bool {
    if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "enable-animations"])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout);
            if s.trim().eq_ignore_ascii_case("false") {
                return true;
            }
        }
    }
    false
}

#[derive(Debug, Clone, Default)]
struct PlaylistUiState {
    playlists: Vec<Playlist>,
    selected_playlist_id: Option<String>,
    selected_detail: Option<PlaylistDetail>,
    editing_playlist_id: Option<String>,
    deleting_playlist_id: Option<String>,
    add_target_track_id: Option<String>,
    notice_text: String,
    artwork_stamps: HashMap<String, String>,
    crop_playlist_id: Option<String>,
    crop_source_rgba: Vec<u8>,
    crop_source_w: u32,
    crop_source_h: u32,
    crop_x: f32,
    crop_y: f32,
    crop_scale: f32,
}

#[derive(Debug, Clone, Default)]
struct LibraryUiState {
    library_indexed_dir: String,
    library_selected_dir: String,
    library_folder_pending_scan: bool,
    library_folder_dirty: bool,
    library_folder_picking: bool,
    library_folder_error: String,
    scan_status: harmonia_shared::ScanProgressStatus,
    scan_poll_active: bool,
    meta_baseline: Option<MetadataEditBaseline>,
    search_best: Option<BestSearchResult>,
    search_albums: Vec<Album>,
    search_artists: Vec<Artist>,
    album_sort_mode: AlbumSortMode,
    album_sort_dir: SortDirection,
    album_grouped_mode: bool,
}

impl LibraryUiState {
    fn clear_search(&mut self) {
        self.search_best = None;
        self.search_albums.clear();
        self.search_artists.clear();
    }

    fn apply_server_folder_config(&mut self, cfg: &harmonia_shared::LibraryFolderConfig) {
        self.library_indexed_dir = cfg.indexed_dir.clone().unwrap_or_default();
        if !self.library_folder_dirty {
            self.library_selected_dir = cfg.selected_dir.clone();
            self.library_folder_pending_scan = cfg.pending_scan;
            self.library_folder_error = cfg.validation_error.clone().unwrap_or_default();
        }
    }

    fn apply_local_selection(&mut self, dir: String) {
        self.library_selected_dir = dir;
        self.library_folder_error.clear();
        self.library_folder_dirty = !self.library_selected_dir.is_empty()
            && !same_folder_str(&self.library_selected_dir, &self.library_indexed_dir);
    }

    fn revert_to_indexed(&mut self) {
        self.library_selected_dir = self.library_indexed_dir.clone();
        self.library_folder_dirty = false;
        self.library_folder_error.clear();
    }
}

fn same_folder_str(a: &str, b: &str) -> bool {
    let at = a.trim().trim_end_matches(['\\', '/']);
    let bt = b.trim().trim_end_matches(['\\', '/']);
    if cfg!(target_os = "windows") {
        at.eq_ignore_ascii_case(bt)
    } else {
        at == bt
    }
}
use pairing::ApprovalHandoffController;
use streaming::{
    BoundedFileCache, CacheStreamError, HttpRangeSource, StreamCancellation,
    MAX_ARTWORK_CACHE_BYTES, MAX_ARTWORK_CACHE_ENTRIES, MAX_AUDIO_CACHE_BYTES,
    MAX_AUDIO_CACHE_ENTRIES,
};
use sync::{RevisionTracker, SyncMessage, WsSyncHandle};

mod app_window {
    slint::include_modules!();
}
use app_window::{
    AlbumGroupItem, AlbumItem, App, ArtistCreditItem, ArtistItem, ContrastIssueItem, DeviceItem,
    DiscoveredServerItem, HarmoniaStrings, HarmoniaTheme, LanguageOption, PendingRequestItem,
    PlaylistItem, PlaylistTrackItem, QueueItem, ThemeColorSlotItem, ThemePaletteItem, TrackItem,
};

struct SharedState {
    runtime: Arc<tokio::runtime::Runtime>,
    http_client: reqwest::Client,
    server_url: String,
    pairing_server_url: String,
    server_id: Option<String>,
    server_name: String,
    endpoint_urls: Vec<String>,
    server_advertised_endpoints: Vec<String>,
    server_magic_dns: Option<String>,
    tailscale_status: tailscale::LocalTailscaleStatus,
    discovered_servers: Vec<DiscoveredServer>,
    explicit_connect_target: Option<String>,
    devices_poll_ticks: u8,
    token: String,
    connected: bool,
    albums: Vec<Album>,
    artists: Vec<Artist>,
    tracks: Vec<Track>,
    search_tracks: Vec<Track>,
    search_offline_fallback: bool,
    album_tracks: Vec<Track>,
    artist_albums: Vec<Album>,
    artist_tracks: Vec<Track>,
    recent_track_ids: Vec<String>,
    selected_album_id: Option<String>,
    selected_artist_id: Option<String>,
    artist_names: HashMap<String, String>,
    album_titles: HashMap<String, String>,
    artwork_paths: HashMap<String, PathBuf>,
    artwork_versions: HashMap<String, u64>,
    art_file_cache: BoundedFileCache,
    audio_file_cache: BoundedFileCache,
    queue: Vec<Track>,
    queue_index: Option<usize>,
    shuffle: bool,
    repeat_mode: RepeatMode,
    repeat_album_id: Option<String>,
    shuffle_remaining: Vec<usize>,
    shuffle_cycle: u64,
    current_track: Option<Track>,
    current_duration_ms: i64,
    player: Option<Arc<rodio::Player>>,
    audio_sink: Arc<Mutex<Option<rodio::MixerDeviceSink>>>,
    playing: bool,
    paused: bool,
    can_seek: bool,
    is_seeking_drag: bool,
    volume: f32,
    pre_mute_volume: f32,
    muted: bool,
    devices: Vec<Device>,
    pending_requests: Vec<PendingPairingRequest>,
    library_summary: String,
    library_counts: Option<LibraryCounts>,
    last_search_query: String,
    locale: Locale,
    prefs_path: Option<PathBuf>,
    status_state: StatusState,
    pairing_state: PairingState,
    approval_handoff: ApprovalHandoffController,
    active_qr_uri: Option<String>,
    rendered_qr_scale: f32,
    ws_sync: WsSyncHandle,
    revision_tracker: RevisionTracker,
    playback_gen: u64,
    seek_gen: u64,
    pending_seek_until: Option<Instant>,
    seek_serial: Arc<tokio::sync::Mutex<()>>,
    active_stream_cancel: Option<StreamCancellation>,
    no_keyring: bool,
    verify_mode: bool,
    art_cache_dir: PathBuf,
    lib_ui: LibraryUiState,
    theme_ui: ThemeUiState,
    playlist_ui: PlaylistUiState,
    #[cfg(feature = "lite")]
    lite_data_dir: PathBuf,
    #[cfg(feature = "lite")]
    lite_playlists: lite_library::LitePlaylistStore,
}

impl SharedState {
    fn api_client(&self) -> Option<ApiClient> {
        if self.server_url.is_empty() {
            None
        } else {
            Some(ApiClient::new(&self.server_url, &self.token))
        }
    }

    fn effective_duration_ms(&self) -> i64 {
        let meta_ms = self
            .current_track
            .as_ref()
            .map(|t| t.duration_ms)
            .unwrap_or(0);
        if meta_ms > 0 {
            meta_ms
        } else {
            self.current_duration_ms.max(0)
        }
    }

    fn resolve_track_credits(&self, track: &Track) -> Vec<(String, String)> {
        let album_artist_id = self
            .albums
            .iter()
            .find(|a| a.id == track.album_id)
            .and_then(|a| a.album_artist_id);
        resolve_track_credit_pairs(
            track,
            |aid| self.artist_names.get(&aid.to_string()).map(String::as_str),
            album_artist_id,
        )
    }

    fn resolve_artist_name(&self, track: &Track) -> String {
        self.resolve_track_credits(track)
            .into_iter()
            .map(|(_, name)| name)
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn resolve_artist_id(&self, track: &Track) -> String {
        let album_artist_id = self
            .albums
            .iter()
            .find(|a| a.id == track.album_id)
            .and_then(|a| a.album_artist_id);
        if let Some(first_credited) = track.artist_ids.first() {
            if album_artist_id.is_some_and(|aid| track.artist_ids.contains(&aid)) {
                return album_artist_id.unwrap().to_string();
            }
            return first_credited.to_string();
        }
        album_artist_id.map(|id| id.to_string()).unwrap_or_default()
    }

    fn resolve_album_title(&self, track: &Track) -> String {
        self.album_titles
            .get(&track.album_id.to_string())
            .cloned()
            .unwrap_or_default()
    }

    fn clear_search(&mut self) {
        self.last_search_query.clear();
        self.search_tracks.clear();
        self.search_offline_fallback = false;
        self.lib_ui.clear_search();
    }

    fn apply_search_response(&mut self, query: String, resp: SearchResponse, offline: bool) {
        self.last_search_query = query;
        self.search_tracks = resp.tracks;
        self.lib_ui.search_best = resp.best;
        self.lib_ui.search_albums = resp.albums;
        self.lib_ui.search_artists = resp.artists;
        self.search_offline_fallback = offline;
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let renderer_policy =
        renderer::resolve_renderer_policy(&args, std::env::var("SLINT_BACKEND").ok().as_deref());
    renderer::select_desktop_backend(&renderer_policy)?;
    let is_verify_mode = args.iter().any(|a| a == "--verify-screenshots");
    let auto_connect = args.iter().any(|a| a == "--auto-connect");
    let no_keyring =
        is_verify_mode || cfg!(feature = "lite") || std::env::var("HARMONIA_NO_KEYRING").is_ok();
    #[cfg(feature = "lite")]
    let prefs_path = if std::env::var_os("HARMONIA_PREFS_PATH").is_some() {
        i18n::default_prefs_path()
    } else if !is_verify_mode {
        Some(lite_library::lite_data_dir().join("preferences.json"))
    } else {
        None
    };
    #[cfg(not(feature = "lite"))]
    let prefs_path = if std::env::var_os("HARMONIA_PREFS_PATH").is_some() || !is_verify_mode {
        i18n::default_prefs_path()
    } else {
        None
    };
    let initial_locale = i18n::resolve_initial_locale(prefs_path.as_deref());
    let initial_recent_track_ids = i18n::load_recent_track_ids(prefs_path.as_deref());
    let initial_library_folder = if is_verify_mode {
        String::new()
    } else {
        i18n::load_library_folder_path(prefs_path.as_deref()).unwrap_or_default()
    };
    let (initial_shuffle, initial_repeat_mode) = i18n::load_playback_prefs(prefs_path.as_deref());
    let initial_theme_prefs = if is_verify_mode {
        harmonia_shared::theme::ThemePreferences::default()
    } else {
        i18n::load_theme_prefs(prefs_path.as_deref())
    };
    let os_prefers_dark = if is_verify_mode {
        None
    } else {
        detect_os_prefers_dark()
    };
    let os_reduced_motion = if is_verify_mode {
        false
    } else {
        detect_os_reduced_motion()
    };
    let blur_forced_off = args.iter().any(|a| a == "--noblur")
        || std::env::var("HARMONIA_BLUR").as_deref() == Ok("0")
        || matches!(
            renderer_policy,
            renderer::RendererPolicy::RequireSkiaSoftware
        );
    let mut initial_theme_editor = ThemeEditorState::new(initial_theme_prefs);
    if !is_verify_mode {
        let effective = initial_theme_editor.effective_theme(os_prefers_dark);
        initial_theme_editor.prefs.active = effective.clone();
        initial_theme_editor.preview = effective;
    }

    #[cfg(feature = "embedded-server")]
    let runtime_workers: usize = 4;
    #[cfg(not(feature = "embedded-server"))]
    let runtime_workers: usize = 2;
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(runtime_workers)
            .max_blocking_threads(4)
            .thread_stack_size(1024 * 1024)
            .enable_all()
            .build()?,
    );
    let http_client = streaming::build_shared_http_client();

    #[cfg(feature = "embedded-server")]
    let embedded_server: Result<Option<embedded_server::EmbeddedServer>, String> =
        if !is_verify_mode {
            match embedded_server::EmbeddedServer::start(&runtime) {
                Ok(srv) => Ok(Some(srv)),
                Err(err) => {
                    eprintln!("Embedded server startup failed: {}", err);
                    Err(err)
                }
            }
        } else {
            Ok(None)
        };

    #[cfg(feature = "embedded-server")]
    let (
        initial_url,
        initial_pairing_url,
        initial_token,
        initial_server_id,
        initial_endpoints,
        initial_server_advertised_endpoints,
        has_auto_reconnect_creds,
        initial_status_state,
    ) = match &embedded_server {
        Ok(Some(srv)) => {
            let local_url = srv.local_url();
            let pairing_url = srv.remote_url().unwrap_or("").to_string();
            let advertised = srv.remote_urls().to_vec();
            (
                local_url.clone(),
                pairing_url,
                srv.operator_token().to_string(),
                Some(srv.server_id().to_string()),
                merge_endpoints(&local_url, &advertised, &[]),
                advertised,
                true,
                StatusState::Offline,
            )
        }
        Err(err) => (
            String::new(),
            String::new(),
            String::new(),
            None,
            Vec::new(),
            Vec::new(),
            false,
            StatusState::EmbeddedServerError(err.clone()),
        ),
        Ok(None) => {
            let initial_url = std::env::var("HARMONIA_SERVER_URL").unwrap_or_default();
            let initial_pairing_url =
                std::env::var("HARMONIA_PAIRING_SERVER_URL").unwrap_or_default();
            if auto_connect && !pairing::is_loopback_url(&initial_url) {
                return Err(
                    "Verification mode with --auto-connect requires a loopback HARMONIA_SERVER_URL"
                        .into(),
                );
            }
            let initial_token = std::env::var("HARMONIA_TOKEN")
                .ok()
                .or_else(|| if no_keyring { None } else { load_token() })
                .unwrap_or_default();
            (
                initial_url,
                initial_pairing_url,
                initial_token,
                None,
                Vec::new(),
                Vec::new(),
                false,
                StatusState::Offline,
            )
        }
    };

    #[cfg(all(not(feature = "embedded-server"), not(feature = "lite")))]
    let (
        initial_url,
        initial_pairing_url,
        initial_token,
        initial_server_id,
        initial_endpoints,
        initial_server_advertised_endpoints,
        has_auto_reconnect_creds,
        initial_status_state,
    ) = {
        let initial_url = if is_verify_mode {
            std::env::var("HARMONIA_SERVER_URL").unwrap_or_default()
        } else {
            std::env::var("HARMONIA_SERVER_URL")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .or_else(|| i18n::load_server_url(prefs_path.as_deref()))
                .unwrap_or_else(|| "http://127.0.0.1:8083".to_string())
        };
        let initial_pairing_url = if is_verify_mode {
            std::env::var("HARMONIA_PAIRING_SERVER_URL").unwrap_or_default()
        } else {
            std::env::var("HARMONIA_PAIRING_SERVER_URL")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .or_else(|| i18n::load_pairing_server_url(prefs_path.as_deref()))
                .unwrap_or_else(|| {
                    if !initial_url.is_empty() && !pairing::is_loopback_url(&initial_url) {
                        initial_url.clone()
                    } else {
                        String::new()
                    }
                })
        };
        if is_verify_mode && auto_connect && !pairing::is_loopback_url(&initial_url) {
            return Err(
                "Verification mode with --auto-connect requires a loopback HARMONIA_SERVER_URL"
                    .into(),
            );
        }
        let initial_token = std::env::var("HARMONIA_TOKEN")
            .ok()
            .or_else(|| if no_keyring { None } else { load_token() })
            .unwrap_or_default();
        let initial_server_id = if is_verify_mode {
            None
        } else {
            i18n::load_server_id(prefs_path.as_deref())
        };
        let mut initial_endpoints = if is_verify_mode {
            Vec::new()
        } else {
            i18n::load_endpoint_urls(prefs_path.as_deref())
        };
        if !initial_url.is_empty() && !is_verify_mode {
            initial_endpoints = merge_endpoints(&initial_url, &initial_endpoints, &[]);
        }
        let has_auto_reconnect_creds = !is_verify_mode
            && !initial_token.is_empty()
            && (!initial_url.is_empty() || !initial_endpoints.is_empty());
        (
            initial_url,
            initial_pairing_url,
            initial_token,
            initial_server_id,
            initial_endpoints,
            Vec::new(),
            has_auto_reconnect_creds,
            StatusState::Offline,
        )
    };
    #[cfg(feature = "lite")]
    let (
        initial_url,
        initial_pairing_url,
        initial_token,
        initial_server_id,
        initial_endpoints,
        initial_server_advertised_endpoints,
        has_auto_reconnect_creds,
        initial_status_state,
    ) = (
        String::new(),
        String::new(),
        String::new(),
        None,
        Vec::new(),
        Vec::new(),
        false,
        StatusState::Offline,
    );
    #[cfg(feature = "lite")]
    let lite_data_dir = lite_library::lite_data_dir();
    #[cfg(feature = "lite")]
    let art_cache_dir = lite_library::art_cache_dir(&lite_data_dir);
    #[cfg(not(feature = "lite"))]
    let art_cache_dir = if is_verify_mode {
        std::env::temp_dir().join("harmonia_verify_artwork")
    } else {
        std::env::temp_dir().join("harmonia_artwork")
    };
    let audio_cache_dir = if is_verify_mode {
        std::env::temp_dir().join(format!("harmonia_verify_audio_{}", std::process::id()))
    } else {
        std::env::temp_dir().join(format!("harmonia_audio_{}", std::process::id()))
    };

    let art_file_cache = BoundedFileCache::new(
        art_cache_dir.clone(),
        MAX_ARTWORK_CACHE_ENTRIES,
        MAX_ARTWORK_CACHE_BYTES,
    );
    #[cfg(feature = "lite")]
    let artwork_paths: HashMap<String, PathBuf> = HashMap::new();
    #[cfg(not(feature = "lite"))]
    let artwork_paths: HashMap<String, PathBuf> = art_file_cache
        .tracked_files()
        .into_iter()
        .filter(|(k, _)| !k.starts_with("track_") && !k.starts_with("album_"))
        .collect();

    let state = Arc::new(Mutex::new(SharedState {
        runtime,
        http_client,
        server_url: initial_url.clone(),
        pairing_server_url: initial_pairing_url.clone(),
        server_id: initial_server_id,
        server_name: String::new(),
        endpoint_urls: initial_endpoints,
        server_advertised_endpoints: initial_server_advertised_endpoints,
        server_magic_dns: None,
        tailscale_status: tailscale::LocalTailscaleStatus::default(),
        discovered_servers: Vec::new(),
        explicit_connect_target: None,
        devices_poll_ticks: 0,
        token: initial_token.clone(),
        connected: false,
        albums: Vec::new(),
        artists: Vec::new(),
        tracks: Vec::new(),
        search_tracks: Vec::new(),
        search_offline_fallback: false,
        album_tracks: Vec::new(),
        artist_albums: Vec::new(),
        artist_tracks: Vec::new(),
        recent_track_ids: initial_recent_track_ids,
        selected_album_id: None,
        selected_artist_id: None,
        artist_names: HashMap::new(),
        album_titles: HashMap::new(),
        artwork_paths,
        artwork_versions: HashMap::new(),
        art_file_cache,
        audio_file_cache: BoundedFileCache::new(
            audio_cache_dir,
            MAX_AUDIO_CACHE_ENTRIES,
            MAX_AUDIO_CACHE_BYTES,
        ),
        queue: Vec::new(),
        queue_index: None,
        shuffle: initial_shuffle,
        repeat_mode: initial_repeat_mode,
        repeat_album_id: None,
        shuffle_remaining: Vec::new(),
        shuffle_cycle: 0,
        current_track: None,
        current_duration_ms: 0,
        player: None,
        audio_sink: Arc::new(Mutex::new(None)),
        playing: false,
        paused: false,
        can_seek: false,
        is_seeking_drag: false,
        volume: 0.85,
        pre_mute_volume: 0.85,
        muted: false,
        devices: Vec::new(),
        pending_requests: Vec::new(),
        library_summary: String::new(),
        library_counts: None,
        last_search_query: String::new(),
        locale: initial_locale,
        prefs_path,
        status_state: initial_status_state,
        pairing_state: PairingState::None,
        approval_handoff: ApprovalHandoffController::default(),
        active_qr_uri: None,
        rendered_qr_scale: 1.0,
        ws_sync: WsSyncHandle::default(),
        revision_tracker: RevisionTracker::new(),
        playback_gen: 0,
        seek_gen: 0,
        pending_seek_until: None,
        seek_serial: Arc::new(tokio::sync::Mutex::new(())),
        active_stream_cancel: None,
        no_keyring,
        verify_mode: is_verify_mode,
        art_cache_dir: art_cache_dir.clone(),
        lib_ui: LibraryUiState {
            library_selected_dir: initial_library_folder,
            ..Default::default()
        },
        theme_ui: ThemeUiState {
            editor: initial_theme_editor,
            error: String::new(),
            os_prefers_dark,
            os_reduced_motion,
            blur_forced_off,
            os_poll_ticks: 0,
        },
        playlist_ui: PlaylistUiState::default(),
        #[cfg(feature = "lite")]
        lite_data_dir: lite_data_dir.clone(),
        #[cfg(feature = "lite")]
        lite_playlists: lite_library::LitePlaylistStore::default(),
    }));

    let app = App::new()?;
    app.set_is_lite(cfg!(feature = "lite"));
    let unexpected_opengl = renderer::attach_renderer_verifier(&app, &renderer_policy)?;
    if blur_forced_off {
        app.global::<HarmoniaTheme>().set_blur_enabled(false);
    }
    app.set_server_url(initial_url.into());
    app.set_pairing_server_url(initial_pairing_url.into());
    app.set_api_token(initial_token.into());
    app.set_volume(0.85);
    app.set_shuffle_enabled(initial_shuffle);
    app.set_repeat_mode(repeat_mode_label(initial_repeat_mode).into());
    {
        #[cfg(feature = "lite")]
        {
            let mut s = state.lock().unwrap();
            let data_dir = s.lite_data_dir.clone();
            let catalog = lite_library::load_catalog(&data_dir);
            let playlists = lite_library::load_playlists(&data_dir);
            let recents = lite_library::load_recently_played(&data_dir);
            if !recents.is_empty() {
                s.recent_track_ids = recents.into_iter().map(|id| id.to_string()).collect();
            }
            s.lite_playlists = playlists;
            apply_lite_catalog_to_state(&mut s, catalog, &data_dir);
            sync_all_models(&app, state.clone(), &s);
            sync_subtitles(&app, &s);
            sync_summary(&mut s);
            app.set_library_summary(s.library_summary.clone().into());
        }
        let s = state.lock().unwrap();
        sync_languages_ui(&app);
        apply_localization(&app, &s);
        sync_theme_ui(&app, &s, true, true);
        sync_tailscale_ui(&app, &s);
        sync_pairing_warning_ui(&app, &s);
        sync_approval_handoff_ui(&app, &s);
        sync_library_folder_ui(&app, &s);
    }

    #[cfg(not(feature = "lite"))]
    {
        let (rt, weak_ts, state_ts) = (
            state.lock().unwrap().runtime.clone(),
            app.as_weak(),
            state.clone(),
        );
        rt.spawn(async move {
            let status = tokio::task::spawn_blocking(tailscale::probe_local_status)
                .await
                .unwrap_or_default();
            let _ = weak_ts.upgrade_in_event_loop(move |app| {
                let mut s = state_ts.lock().unwrap();
                s.tailscale_status = status;
                sync_tailscale_ui(&app, &s);
                sync_pairing_warning_ui(&app, &s);
            });
        });
    }

    if args.iter().any(|a| a == "--poc") {
        app.set_active_tab(8);
    } else if let Ok(raw_tab) = std::env::var("HARMONIA_START_TAB") {
        if let Ok(tab) = raw_tab.trim().parse::<i32>() {
            app.set_active_tab(tab);
        }
    }
    if args.iter().any(|a| a == "--poc-animate")
        || std::env::var("HARMONIA_POC_ANIMATE").as_deref() == Ok("1")
    {
        app.set_poc_animate(true);
    }
    if args.iter().any(|a| a == "--poc-modal")
        || std::env::var("HARMONIA_POC_MODAL").as_deref() == Ok("1")
    {
        app.set_poc_modal_open(true);
    }
    if args.iter().any(|a| a == "--poc-noblur")
        || std::env::var("HARMONIA_POC_BLUR").as_deref() == Ok("0")
    {
        app.set_poc_blur_enabled(false);
    }

    let weak = app.as_weak();

    // ---- Language Switch ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_set_locale(move |code| {
            let Some(next_locale) = Locale::from_code(code.as_str()) else {
                return;
            };
            let prefs_to_save = {
                let mut s = state.lock().unwrap();
                s.locale = next_locale;
                s.theme_ui.error.clear();
                sync_summary(&mut s);
                s.prefs_path.clone()
            };
            if let Some(ref path) = prefs_to_save {
                if let Err(e) = i18n::save_persisted_locale(path, next_locale) {
                    eprintln!("Failed to persist locale preference: {}", e);
                }
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                apply_localization(&app_now, &s);
                sync_theme_ui(&app_now, &s, false, false);
                sync_all_models(&app_now, state.clone(), &s);
            }
        });
    }

    // ---- Edition Badge & Custom Title Bar Controls ----
    app.set_use_custom_title_bar(cfg!(target_os = "windows"));
    app.set_edition_badge(
        if cfg!(feature = "lite") {
            "Lite"
        } else if cfg!(feature = "embedded-server") {
            "Server"
        } else {
            ""
        }
        .into(),
    );
    app.on_window_minimize(|| {
        window_chrome::minimize();
    });
    app.on_window_maximize(|| {
        window_chrome::toggle_maximize();
    });
    app.on_window_close(|| {
        window_chrome::close();
    });

    // ---- Theme & Palette Studio ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_set_appearance_mode(move |raw_mode| {
            let mode = AppearanceMode::from_str_lossy(raw_mode.as_str());
            let (prefs, path, rt) = {
                let mut s = state.lock().unwrap();
                s.theme_ui.error.clear();
                let os_dark = s.theme_ui.os_prefers_dark;
                (
                    s.theme_ui.editor.set_appearance_mode(mode, os_dark),
                    s.prefs_path.clone(),
                    s.runtime.clone(),
                )
            };
            if let Some(p) = path {
                spawn_persist_theme_prefs(rt, p, prefs);
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_set_reduced_motion_mode(move |raw_mode| {
            let override_opt = match raw_mode.trim().to_ascii_lowercase().as_str() {
                "on" | "true" => Some(true),
                "off" | "false" => Some(false),
                _ => None,
            };
            let (prefs, path, rt) = {
                let mut s = state.lock().unwrap();
                (
                    s.theme_ui.editor.set_reduced_motion_override(override_opt),
                    s.prefs_path.clone(),
                    s.runtime.clone(),
                )
            };
            if let Some(p) = path {
                spawn_persist_theme_prefs(rt, p, prefs);
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, false, false);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_target_selected(move |raw_target| {
            let target = ThemeColorTarget::from_str_lossy(raw_target.as_str());
            {
                let mut s = state.lock().unwrap();
                s.theme_ui.editor.target = target;
                let slot = match target {
                    ThemeColorTarget::Accent => ThemeColorSlot::AccentPrimary,
                    ThemeColorTarget::Background => ThemeColorSlot::BgMain,
                };
                s.theme_ui.editor.select_slot(slot);
                s.theme_ui.error.clear();
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_slot_selected(move |raw_slot| {
            let slot = ThemeColorSlot::from_str_lossy(raw_slot.as_str());
            {
                let mut s = state.lock().unwrap();
                s.theme_ui.editor.select_slot(slot);
                s.theme_ui.error.clear();
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_hsv_changed(move |h, sv_s, v| {
            {
                let mut s = state.lock().unwrap();
                let _report = s.theme_ui.editor.apply_slot_hsv(h, sv_s, v);
                s.theme_ui.error.clear();
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_hex_submitted(move |hex| {
            let applied = {
                let mut s = state.lock().unwrap();
                let loc = s.locale;
                match s.theme_ui.editor.apply_slot_hex(hex.as_str()) {
                    Ok(_report) => {
                        s.theme_ui.error.clear();
                        true
                    }
                    Err(e) => {
                        s.theme_ui.error = i18n::format_theme_validation_error(loc, &e).to_string();
                        false
                    }
                }
            };
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, false, applied);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_rgb_submitted(move |r, g, b| {
            let applied = {
                let mut s = state.lock().unwrap();
                let loc = s.locale;
                match s
                    .theme_ui
                    .editor
                    .apply_slot_rgb(r.as_str(), g.as_str(), b.as_str())
                {
                    Ok(_report) => {
                        s.theme_ui.error.clear();
                        true
                    }
                    Err(e) => {
                        s.theme_ui.error = i18n::format_theme_validation_error(loc, &e).to_string();
                        false
                    }
                }
            };
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, applied, false);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_hsl_submitted(move |h, sat, l| {
            let applied = {
                let mut s = state.lock().unwrap();
                let loc = s.locale;
                match parse_hsl_channels(h.as_str(), sat.as_str(), l.as_str()) {
                    Ok(rgb) => {
                        let _report = s.theme_ui.editor.apply_slot_color(rgb);
                        s.theme_ui.error.clear();
                        true
                    }
                    Err(e) => {
                        s.theme_ui.error = i18n::format_theme_validation_error(loc, &e).to_string();
                        false
                    }
                }
            };
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, applied, applied);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_reset_slot(move || {
            {
                let mut s = state.lock().unwrap();
                s.theme_ui.editor.reset_active_slot();
                s.theme_ui.error.clear();
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_preview_contrast(move |raw_slot| {
            let slot = ThemeColorSlot::from_str_lossy(raw_slot.as_str());
            {
                let mut s = state.lock().unwrap();
                s.theme_ui.editor.preview_contrast_suggestion(slot);
                s.theme_ui.error.clear();
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_apply_contrast(move |raw_slot| {
            let slot = ThemeColorSlot::from_str_lossy(raw_slot.as_str());
            {
                let mut s = state.lock().unwrap();
                s.theme_ui.editor.apply_contrast_suggestion(slot);
                s.theme_ui.error.clear();
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_keep_colors(move || {
            {
                let mut s = state.lock().unwrap();
                s.theme_ui.editor.acknowledge_low_contrast();
                s.theme_ui.error.clear();
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, false, false);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_save(move || {
            let save_res = {
                let mut s = state.lock().unwrap();
                let loc = s.locale;
                match s.theme_ui.editor.commit_preview() {
                    Ok(prefs) => {
                        s.theme_ui.error.clear();
                        Ok((prefs, s.prefs_path.clone(), s.runtime.clone()))
                    }
                    Err(e) => {
                        s.theme_ui.error = i18n::format_theme_validation_error(loc, &e).to_string();
                        Err(())
                    }
                }
            };
            if let Ok((prefs, Some(path), rt)) = save_res {
                spawn_persist_theme_prefs(rt, path, prefs);
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_cancel_preview(move || {
            {
                let mut s = state.lock().unwrap();
                s.theme_ui.editor.cancel_preview();
                s.theme_ui.error.clear();
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_reset_default(move || {
            let (prefs, path, rt) = {
                let mut s = state.lock().unwrap();
                s.theme_ui.error.clear();
                (
                    s.theme_ui.editor.reset_default(),
                    s.prefs_path.clone(),
                    s.runtime.clone(),
                )
            };
            if let Some(p) = path {
                spawn_persist_theme_prefs(rt, p, prefs);
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_select_palette(move |id| {
            let (saved, path, rt) = {
                let mut s = state.lock().unwrap();
                s.theme_ui.error.clear();
                (
                    s.theme_ui.editor.select_palette(id.as_str()),
                    s.prefs_path.clone(),
                    s.runtime.clone(),
                )
            };
            if let (Some(prefs), Some(p)) = (saved, path) {
                spawn_persist_theme_prefs(rt, p, prefs);
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_save_palette(move |name| {
            let save_res = {
                let mut s = state.lock().unwrap();
                let loc = s.locale;
                match s.theme_ui.editor.save_custom_palette(name.as_str()) {
                    Ok(prefs) => {
                        s.theme_ui.error.clear();
                        Ok((prefs, s.prefs_path.clone(), s.runtime.clone()))
                    }
                    Err(e) => {
                        s.theme_ui.error = i18n::format_theme_validation_error(loc, &e).to_string();
                        Err(())
                    }
                }
            };
            let saved_ok = save_res.is_ok();
            if let Ok((prefs, Some(path), rt)) = save_res {
                spawn_persist_theme_prefs(rt, path, prefs);
            }
            if let Some(app_now) = weak.upgrade() {
                if saved_ok {
                    app_now.set_theme_palette_name("".into());
                }
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_rename_palette(move |id, new_name| {
            let save_res = {
                let mut s = state.lock().unwrap();
                let trimmed = new_name.trim();
                if trimmed.is_empty() {
                    Err(())
                } else {
                    s.theme_ui.error.clear();
                    Ok((
                        s.theme_ui
                            .editor
                            .rename_custom_palette(id.as_str(), trimmed),
                        s.prefs_path.clone(),
                        s.runtime.clone(),
                    ))
                }
            };
            if let Ok((Some(prefs), Some(path), rt)) = save_res {
                spawn_persist_theme_prefs(rt, path, prefs);
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, false, false);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_duplicate_palette(move |id| {
            let (saved, path, rt) = {
                let mut s = state.lock().unwrap();
                s.theme_ui.error.clear();
                let copy_label = match s.locale {
                    Locale::Ru => " (копия)",
                    Locale::En => " (Copy)",
                };
                let base_name = s
                    .theme_ui
                    .editor
                    .all_palettes()
                    .into_iter()
                    .find(|(p, _)| p.id == id.as_str())
                    .map(|(p, _)| p.name)
                    .unwrap_or_else(|| "Custom".to_string());
                let new_name = format!("{}{}", base_name, copy_label);
                (
                    s.theme_ui.editor.duplicate_palette(id.as_str(), &new_name),
                    s.prefs_path.clone(),
                    s.runtime.clone(),
                )
            };
            if let (Some(prefs), Some(p)) = (saved, path) {
                spawn_persist_theme_prefs(rt, p, prefs);
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, true, true);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_theme_delete_palette(move |id| {
            let (prefs, path, rt) = {
                let mut s = state.lock().unwrap();
                s.theme_ui.error.clear();
                (
                    s.theme_ui.editor.delete_custom_palette(id.as_str()),
                    s.prefs_path.clone(),
                    s.runtime.clone(),
                )
            };
            if let Some(p) = path {
                spawn_persist_theme_prefs(rt, p, prefs);
            }
            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_theme_ui(&app_now, &s, false, false);
            }
        });
    }

    // ---- Playlists & Cover Artwork Cropper ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_select_playlist(move |playlist_id| {
            let pid_str = playlist_id.to_string();
            #[cfg(feature = "lite")]
            {
                let mut s = state.lock().unwrap();
                s.playlist_ui.selected_playlist_id = Some(pid_str.clone());
                s.playlist_ui.notice_text.clear();
                if let Ok(pid) = harmonia_shared::Uuid::parse_str(pid_str.trim()) {
                    let cat = lite_catalog_snapshot(&s);
                    if let Some(detail) =
                        lite_library::resolve_playlist_detail(&s.lite_playlists, pid, &cat)
                    {
                        apply_playlist_detail_update(&mut s, detail);
                    }
                }
                if let Some(app_now) = weak.upgrade() {
                    sync_all_models(&app_now, state.clone(), &s);
                    sync_subtitles(&app_now, &s);
                }
                return;
            }
            #[cfg(not(feature = "lite"))]
            {
                let (client_opt, rt) = {
                    let mut s = state.lock().unwrap();
                    s.playlist_ui.selected_playlist_id = Some(pid_str.clone());
                    s.playlist_ui.notice_text.clear();
                    (s.api_client(), s.runtime.clone())
                };
                if let Some(app_now) = weak.upgrade() {
                    let s = state.lock().unwrap();
                    let arts = load_art_images(&s);
                    sync_playlists_models(&app_now, &s, &arts);
                }
                let (Some(client), Ok(pid)) =
                    (client_opt, harmonia_shared::Uuid::parse_str(pid_str.trim()))
                else {
                    return;
                };
                let state_bg = state.clone();
                let weak_bg = weak.clone();
                rt.spawn(async move {
                    if let Ok(detail) = client.playlist_detail(pid).await {
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            let mut s = state_bg.lock().unwrap();
                            apply_playlist_detail_update(&mut s, detail);
                            sync_all_models(&app, state_bg.clone(), &s);
                            sync_subtitles(&app, &s);
                        });
                    }
                });
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_back_to_playlists(move || {
            let mut s = state.lock().unwrap();
            s.playlist_ui.selected_playlist_id = None;
            s.playlist_ui.selected_detail = None;
            s.playlist_ui.notice_text.clear();
            if let Some(app_now) = weak.upgrade() {
                let arts = load_art_images(&s);
                sync_playlists_models(&app_now, &s, &arts);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_open_create_playlist(move || {
            {
                let mut s = state.lock().unwrap();
                s.playlist_ui.editing_playlist_id = None;
            }
            if let Some(app_now) = weak.upgrade() {
                app_now.set_playlist_edit_is_rename(false);
                app_now.set_playlist_edit_name("".into());
                app_now.set_playlist_edit_desc("".into());
                app_now.set_playlist_edit_error("".into());
                app_now.set_playlist_edit_busy(false);
                app_now.set_playlist_edit_dialog_open(true);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_open_rename_playlist(move |playlist_id| {
            let pid_str = playlist_id.to_string();
            let (name, desc) = {
                let mut s = state.lock().unwrap();
                s.playlist_ui.editing_playlist_id = Some(pid_str.clone());
                s.playlist_ui
                    .playlists
                    .iter()
                    .find(|p| p.id.to_string() == pid_str)
                    .map(|p| (p.name.clone(), p.description.clone().unwrap_or_default()))
                    .unwrap_or_default()
            };
            if let Some(app_now) = weak.upgrade() {
                app_now.set_playlist_edit_is_rename(true);
                app_now.set_playlist_edit_name(name.into());
                app_now.set_playlist_edit_desc(desc.into());
                app_now.set_playlist_edit_error("".into());
                app_now.set_playlist_edit_busy(false);
                app_now.set_playlist_edit_dialog_open(true);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_submit_playlist_edit(move || {
            let Some(app_now) = weak.upgrade() else {
                return;
            };
            let name = app_now.get_playlist_edit_name().trim().to_string();
            let desc_raw = app_now.get_playlist_edit_desc().trim().to_string();
            if name.is_empty() {
                return;
            }
            let desc = if desc_raw.is_empty() {
                None
            } else {
                Some(desc_raw)
            };

            #[cfg(feature = "lite")]
            {
                let mut s = state.lock().unwrap();
                let editing_id = s.playlist_ui.editing_playlist_id.clone();
                let data_dir = s.lite_data_dir.clone();
                let cat = lite_catalog_snapshot(&s);
                let res = if let Some(pid_str) = editing_id {
                    harmonia_shared::Uuid::parse_str(pid_str.trim())
                        .map_err(|e| e.to_string())
                        .and_then(|pid| {
                            lite_library::rename_playlist(&mut s.lite_playlists, pid, &name, desc)
                        })
                        .map(|pl| (pl, false))
                } else {
                    Ok((
                        lite_library::create_playlist(&mut s.lite_playlists, &name, desc),
                        true,
                    ))
                };
                match res {
                    Ok((pl, is_new)) => {
                        let _ = lite_library::save_playlists(&data_dir, &s.lite_playlists);
                        let pid = pl.id;
                        if is_new {
                            s.playlist_ui.selected_playlist_id = Some(pid.to_string());
                        }
                        s.playlist_ui.playlists =
                            lite_library::list_playlists(&s.lite_playlists, &cat);
                        if let Some(detail) =
                            lite_library::resolve_playlist_detail(&s.lite_playlists, pid, &cat)
                        {
                            apply_playlist_detail_update(&mut s, detail);
                        }
                        s.playlist_ui.editing_playlist_id = None;
                        app_now.set_playlist_edit_busy(false);
                        app_now.set_playlist_edit_dialog_open(false);
                        sync_all_models(&app_now, state.clone(), &s);
                        sync_subtitles(&app_now, &s);
                    }
                    Err(err) => {
                        app_now.set_playlist_edit_busy(false);
                        app_now.set_playlist_edit_error(err.into());
                    }
                }
                return;
            }

            let (client_opt, rt, editing_id, exp_rev, locale) = {
                let s = state.lock().unwrap();
                let eid = s.playlist_ui.editing_playlist_id.clone();
                let rev = eid
                    .as_deref()
                    .and_then(|id| playlist_expected_revision(&s, id));
                (s.api_client(), s.runtime.clone(), eid, rev, s.locale)
            };
            let Some(client) = client_opt else {
                let msg = match locale {
                    i18n::Locale::Ru => "Нет подключения к серверу",
                    i18n::Locale::En => "Not connected to server",
                };
                app_now.set_playlist_edit_error(msg.into());
                return;
            };
            app_now.set_playlist_edit_busy(true);
            app_now.set_playlist_edit_error("".into());

            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                if let Some(pid_str) = editing_id {
                    let Ok(pid) = harmonia_shared::Uuid::parse_str(pid_str.trim()) else {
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
                            let _ = weak_bg.upgrade_in_event_loop(move |app| {
                                let mut s = state_bg.lock().unwrap();
                                upsert_playlist_summary(&mut s, updated);
                                if let Some(d) = detail {
                                    apply_playlist_detail_update(&mut s, d);
                                }
                                s.playlist_ui.editing_playlist_id = None;
                                app.set_playlist_edit_busy(false);
                                app.set_playlist_edit_dialog_open(false);
                                sync_all_models(&app, state_bg.clone(), &s);
                                sync_subtitles(&app, &s);
                            });
                        }
                        Err(SharedError::Conflict { .. }) => {
                            let msg = apply_conflict_refresh(&client, &state_bg, Some(pid)).await;
                            let _ = weak_bg.upgrade_in_event_loop(move |app| {
                                let s = state_bg.lock().unwrap();
                                app.set_playlist_edit_busy(false);
                                app.set_playlist_edit_error(msg.into());
                                sync_all_models(&app, state_bg.clone(), &s);
                                sync_subtitles(&app, &s);
                            });
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            let _ = weak_bg.upgrade_in_event_loop(move |app| {
                                app.set_playlist_edit_busy(false);
                                app.set_playlist_edit_error(msg.into());
                            });
                        }
                    }
                } else {
                    match client.create_playlist(&name, desc.as_deref()).await {
                        Ok(created) => {
                            let created_id = created.id.to_string();
                            let detail = client.playlist_detail(created.id).await.ok();
                            let _ = weak_bg.upgrade_in_event_loop(move |app| {
                                let mut s = state_bg.lock().unwrap();
                                upsert_playlist_summary(&mut s, created);
                                s.playlist_ui.selected_playlist_id = Some(created_id);
                                if let Some(d) = detail {
                                    apply_playlist_detail_update(&mut s, d);
                                }
                                app.set_playlist_edit_busy(false);
                                app.set_playlist_edit_dialog_open(false);
                                sync_all_models(&app, state_bg.clone(), &s);
                                sync_subtitles(&app, &s);
                            });
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            let _ = weak_bg.upgrade_in_event_loop(move |app| {
                                app.set_playlist_edit_busy(false);
                                app.set_playlist_edit_error(msg.into());
                            });
                        }
                    }
                }
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_open_delete_playlist(move |playlist_id| {
            let pid_str = playlist_id.to_string();
            let target_item = {
                let mut s = state.lock().unwrap();
                s.playlist_ui.deleting_playlist_id = Some(pid_str.clone());
                let arts = load_art_images(&s);
                s.playlist_ui
                    .playlists
                    .iter()
                    .find(|p| p.id.to_string() == pid_str)
                    .map(|pl| build_playlist_item(pl, s.locale, &arts))
            };
            if let Some(app_now) = weak.upgrade() {
                if let Some(item) = target_item {
                    app_now.set_selected_playlist(item);
                }
                app_now.set_playlist_delete_busy(false);
                app_now.set_playlist_delete_dialog_open(true);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_confirm_delete_playlist(move || {
            #[cfg(feature = "lite")]
            {
                let mut s = state.lock().unwrap();
                let del_id = s
                    .playlist_ui
                    .deleting_playlist_id
                    .clone()
                    .or_else(|| s.playlist_ui.selected_playlist_id.clone());
                if let Some(pid_str) = del_id {
                    if let Ok(pid) = harmonia_shared::Uuid::parse_str(pid_str.trim()) {
                        let data_dir = s.lite_data_dir.clone();
                        if lite_library::delete_playlist(&mut s.lite_playlists, &data_dir, pid)
                            .is_ok()
                        {
                            let _ = lite_library::save_playlists(&data_dir, &s.lite_playlists);
                            let cat = lite_catalog_snapshot(&s);
                            s.playlist_ui.playlists =
                                lite_library::list_playlists(&s.lite_playlists, &cat);
                            remove_playlist_artwork_cache(&mut s, &pid_str);
                            if s.playlist_ui.selected_playlist_id.as_deref()
                                == Some(pid_str.as_str())
                            {
                                s.playlist_ui.selected_playlist_id = None;
                                s.playlist_ui.selected_detail = None;
                            }
                        }
                    }
                }
                s.playlist_ui.deleting_playlist_id = None;
                if let Some(app_now) = weak.upgrade() {
                    app_now.set_playlist_delete_busy(false);
                    app_now.set_playlist_delete_dialog_open(false);
                    sync_all_models(&app_now, state.clone(), &s);
                    sync_subtitles(&app_now, &s);
                }
                return;
            }
            let (client_opt, rt, del_id) = {
                let s = state.lock().unwrap();
                (
                    s.api_client(),
                    s.runtime.clone(),
                    s.playlist_ui
                        .deleting_playlist_id
                        .clone()
                        .or_else(|| s.playlist_ui.selected_playlist_id.clone()),
                )
            };
            let (Some(client), Some(pid_str)) = (client_opt, del_id) else {
                return;
            };
            let Ok(pid) = harmonia_shared::Uuid::parse_str(pid_str.trim()) else {
                return;
            };
            if let Some(app_now) = weak.upgrade() {
                app_now.set_playlist_delete_busy(true);
            }
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                let res = client.delete_playlist(pid).await;
                let _ = weak_bg.upgrade_in_event_loop(move |app| {
                    let mut s = state_bg.lock().unwrap();
                    app.set_playlist_delete_busy(false);
                    if res.is_ok() {
                        s.playlist_ui.playlists.retain(|p| p.id != pid);
                        remove_playlist_artwork_cache(&mut s, &pid_str);
                        if s.playlist_ui.selected_playlist_id.as_deref() == Some(pid_str.as_str()) {
                            s.playlist_ui.selected_playlist_id = None;
                            s.playlist_ui.selected_detail = None;
                        }
                        s.playlist_ui.deleting_playlist_id = None;
                        app.set_playlist_delete_dialog_open(false);
                        sync_all_models(&app, state_bg.clone(), &s);
                        sync_subtitles(&app, &s);
                    }
                });
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_play_playlist(move |playlist_id| {
            play_or_queue_playlist(state.clone(), weak.clone(), playlist_id.to_string(), true);
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_queue_playlist(move |playlist_id| {
            play_or_queue_playlist(state.clone(), weak.clone(), playlist_id.to_string(), false);
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_move_playlist_track(move |entry_id, delta| {
            let entry_str = entry_id.to_string();
            let (client_opt, rt, pid, ordered_ids, exp_rev) = {
                let s = state.lock().unwrap();
                let Some(ref detail) = s.playlist_ui.selected_detail else {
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
                let mut ids: Vec<harmonia_shared::Uuid> =
                    detail.tracks.iter().map(|t| t.id).collect();
                ids.swap(pos, target as usize);
                #[cfg(feature = "lite")]
                {
                    let pid = detail.playlist.id;
                    drop(s);
                    let mut s = state.lock().unwrap();
                    let data_dir = s.lite_data_dir.clone();
                    if lite_library::reorder_tracks(&mut s.lite_playlists, pid, &ids).is_ok() {
                        let _ = lite_library::save_playlists(&data_dir, &s.lite_playlists);
                        let cat = lite_catalog_snapshot(&s);
                        if let Some(updated) =
                            lite_library::resolve_playlist_detail(&s.lite_playlists, pid, &cat)
                        {
                            apply_playlist_detail_update(&mut s, updated);
                        }
                        if let Some(app_now) = weak.upgrade() {
                            sync_all_models(&app_now, state.clone(), &s);
                        }
                    }
                    return;
                }
                (
                    s.api_client(),
                    s.runtime.clone(),
                    detail.playlist.id,
                    ids,
                    Some(detail.playlist.revision),
                )
            };
            let Some(client) = client_opt else {
                return;
            };
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                let req = ReorderPlaylistTracksRequest {
                    entry_ids: ordered_ids,
                    expected_revision: exp_rev,
                };
                match client.reorder_playlist_tracks(pid, &req).await {
                    Ok(detail) => {
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            let mut s = state_bg.lock().unwrap();
                            apply_playlist_detail_update(&mut s, detail);
                            sync_all_models(&app, state_bg.clone(), &s);
                        });
                    }
                    Err(SharedError::Conflict { .. }) => {
                        let _ = apply_conflict_refresh(&client, &state_bg, Some(pid)).await;
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            let s = state_bg.lock().unwrap();
                            sync_all_models(&app, state_bg.clone(), &s);
                            sync_subtitles(&app, &s);
                        });
                    }
                    Err(_) => {}
                }
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_remove_playlist_track(move |entry_id| {
            let entry_str = entry_id.to_string();
            let (client_opt, rt, pid, eid, exp_rev) = {
                let s = state.lock().unwrap();
                let Some(ref detail) = s.playlist_ui.selected_detail else {
                    return;
                };
                let Ok(eid) = harmonia_shared::Uuid::parse_str(entry_str.trim()) else {
                    return;
                };
                #[cfg(feature = "lite")]
                {
                    let pid = detail.playlist.id;
                    drop(s);
                    let mut s = state.lock().unwrap();
                    let data_dir = s.lite_data_dir.clone();
                    if lite_library::remove_track(&mut s.lite_playlists, pid, eid).is_ok() {
                        let _ = lite_library::save_playlists(&data_dir, &s.lite_playlists);
                        let cat = lite_catalog_snapshot(&s);
                        s.playlist_ui.playlists =
                            lite_library::list_playlists(&s.lite_playlists, &cat);
                        if let Some(updated) =
                            lite_library::resolve_playlist_detail(&s.lite_playlists, pid, &cat)
                        {
                            apply_playlist_detail_update(&mut s, updated);
                        }
                        if let Some(app_now) = weak.upgrade() {
                            sync_all_models(&app_now, state.clone(), &s);
                            sync_subtitles(&app_now, &s);
                        }
                    }
                    return;
                }
                (
                    s.api_client(),
                    s.runtime.clone(),
                    detail.playlist.id,
                    eid,
                    Some(detail.playlist.revision),
                )
            };
            let Some(client) = client_opt else {
                return;
            };
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                match client.remove_playlist_track(pid, eid, exp_rev).await {
                    Ok(detail) => {
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            let mut s = state_bg.lock().unwrap();
                            apply_playlist_detail_update(&mut s, detail);
                            sync_all_models(&app, state_bg.clone(), &s);
                            sync_subtitles(&app, &s);
                        });
                    }
                    Err(SharedError::Conflict { .. }) => {
                        let _ = apply_conflict_refresh(&client, &state_bg, Some(pid)).await;
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            let s = state_bg.lock().unwrap();
                            sync_all_models(&app, state_bg.clone(), &s);
                            sync_subtitles(&app, &s);
                        });
                    }
                    Err(_) => {}
                }
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_open_add_to_playlist(move |track_id| {
            let tid_str = track_id.to_string();
            let (title, artist, empty_playlists) = {
                let mut s = state.lock().unwrap();
                let Some(t) = find_track_by_id(&s, &tid_str) else {
                    return;
                };
                s.playlist_ui.add_target_track_id = Some(tid_str);
                (
                    t.title.clone(),
                    s.resolve_artist_name(&t),
                    s.playlist_ui.playlists.is_empty(),
                )
            };
            if let Some(app_now) = weak.upgrade() {
                app_now.set_playlist_add_track_title(title.into());
                app_now.set_playlist_add_track_artist(artist.into());
                app_now.set_playlist_add_quick_name("".into());
                app_now.set_playlist_add_feedback("".into());
                app_now.set_playlist_add_feedback_error(false);
                app_now.set_playlist_add_busy(false);
                app_now.set_playlist_add_dialog_open(true);
            }
            if empty_playlists {
                refresh_playlists_async(state.clone(), weak.clone());
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_add_track_to_selected_playlist(move |playlist_id| {
            add_track_to_playlist_async(
                state.clone(),
                weak.clone(),
                playlist_id.to_string(),
                false,
            );
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_create_playlist_and_add(move |raw_name| {
            let name = raw_name.trim().to_string();
            if name.is_empty() {
                return;
            }
            #[cfg(feature = "lite")]
            {
                let pid_str = {
                    let mut s = state.lock().unwrap();
                    if s.playlist_ui.add_target_track_id.is_none() {
                        return;
                    }
                    let created = lite_library::create_playlist(&mut s.lite_playlists, &name, None);
                    let data_dir = s.lite_data_dir.clone();
                    let _ = lite_library::save_playlists(&data_dir, &s.lite_playlists);
                    let pid_str = created.id.to_string();
                    upsert_playlist_summary(&mut s, created);
                    pid_str
                };
                add_track_to_playlist_async(state.clone(), weak.clone(), pid_str, true);
                return;
            }
            let (client_opt, rt, has_target, locale) = {
                let s = state.lock().unwrap();
                (
                    s.api_client(),
                    s.runtime.clone(),
                    s.playlist_ui.add_target_track_id.is_some(),
                    s.locale,
                )
            };
            let Some(client) = client_opt else {
                if let Some(app_now) = weak.upgrade() {
                    let msg = match locale {
                        i18n::Locale::Ru => "Нет подключения к серверу",
                        i18n::Locale::En => "Not connected to server",
                    };
                    app_now.set_playlist_add_feedback(msg.into());
                    app_now.set_playlist_add_feedback_error(true);
                }
                return;
            };
            if !has_target {
                return;
            }
            if let Some(app_now) = weak.upgrade() {
                app_now.set_playlist_add_busy(true);
                app_now.set_playlist_add_feedback("".into());
                app_now.set_playlist_add_feedback_error(false);
            }
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                match client.create_playlist(&name, None).await {
                    Ok(created) => {
                        let pid_str = created.id.to_string();
                        {
                            let mut s = state_bg.lock().unwrap();
                            upsert_playlist_summary(&mut s, created);
                        }
                        add_track_to_playlist_async(state_bg, weak_bg, pid_str, true);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            app.set_playlist_add_busy(false);
                            app.set_playlist_add_feedback(msg.into());
                            app.set_playlist_add_feedback_error(true);
                        });
                    }
                }
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_open_playlist_cover_cropper(move |playlist_id| {
            {
                let mut s = state.lock().unwrap();
                s.playlist_ui.crop_playlist_id = Some(playlist_id.to_string());
                s.playlist_ui.crop_source_rgba.clear();
                s.playlist_ui.crop_source_w = 0;
                s.playlist_ui.crop_source_h = 0;
                s.playlist_ui.crop_x = 0.5;
                s.playlist_ui.crop_y = 0.5;
                s.playlist_ui.crop_scale = 1.0;
            }
            if let Some(app_now) = weak.upgrade() {
                app_now.set_playlist_crop_has_image(false);
                app_now.set_playlist_crop_error("".into());
                app_now.set_playlist_crop_busy(false);
                app_now.set_playlist_crop_x(0.5);
                app_now.set_playlist_crop_y(0.5);
                app_now.set_playlist_crop_scale(1.0);
                app_now.set_playlist_crop_source_image(slint::Image::default());
                app_now.set_playlist_crop_preview_image(slint::Image::default());
                app_now.set_playlist_crop_dialog_open(true);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_pick_playlist_cover_image(move || {
            let (rt, title, locale) = {
                let s = state.lock().unwrap();
                (
                    s.runtime.clone(),
                    i18n::ui_copy(s.locale)
                        .playlist_choose_image_btn
                        .to_string(),
                    s.locale,
                )
            };
            if let Some(app_now) = weak.upgrade() {
                app_now.set_playlist_crop_busy(true);
                app_now.set_playlist_crop_error("".into());
            }
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                enum PickOutcome {
                    Cancelled,
                    Error(String),
                    Loaded(
                        slint::SharedPixelBuffer<slint::Rgba8Pixel>,
                        u32,
                        u32,
                        Vec<u8>,
                    ),
                }

                let outcome = tokio::task::spawn_blocking(move || {
                    let path = match folder_picker::pick_image_file_native(&title, None) {
                        Ok(Some(p)) => p,
                        Ok(None) => return PickOutcome::Cancelled,
                        Err(e) => return PickOutcome::Error(e),
                    };
                    let Ok(meta) = std::fs::metadata(&path) else {
                        return PickOutcome::Error(i18n::format_artwork_error(
                            locale,
                            &harmonia_shared::artwork::ArtworkValidationError::Empty,
                        ));
                    };
                    if meta.len() as usize > MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES {
                        return PickOutcome::Error(i18n::format_artwork_error(
                            locale,
                            &harmonia_shared::artwork::ArtworkValidationError::FileTooLarge {
                                size_bytes: meta.len() as usize,
                                max_bytes: MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES,
                            },
                        ));
                    }
                    let Ok(bytes) = std::fs::read(&path) else {
                        return PickOutcome::Error(i18n::format_artwork_error(
                            locale,
                            &harmonia_shared::artwork::ArtworkValidationError::Empty,
                        ));
                    };
                    if let Err(err) = inspect_image_bytes(&bytes) {
                        return PickOutcome::Error(i18n::format_artwork_error(locale, &err));
                    }
                    let Ok(decoded) = slint::Image::load_from_data(&bytes, None) else {
                        return PickOutcome::Error(i18n::format_artwork_error(
                            locale,
                            &harmonia_shared::artwork::ArtworkValidationError::CorruptImage(
                                "decode failed",
                            ),
                        ));
                    };
                    let Some(rgba_buf) = decoded.to_rgba8() else {
                        return PickOutcome::Error(i18n::format_artwork_error(
                            locale,
                            &harmonia_shared::artwork::ArtworkValidationError::CorruptImage(
                                "rgba conversion failed",
                            ),
                        ));
                    };
                    let w = rgba_buf.width();
                    let h = rgba_buf.height();
                    let rgba_vec = rgba_buf.as_bytes().to_vec();
                    PickOutcome::Loaded(rgba_buf, w, h, rgba_vec)
                })
                .await
                .unwrap_or_else(|e| PickOutcome::Error(e.to_string()));

                let _ = weak_bg.upgrade_in_event_loop(move |app| {
                    app.set_playlist_crop_busy(false);
                    match outcome {
                        PickOutcome::Cancelled => {}
                        PickOutcome::Error(err) => {
                            app.set_playlist_crop_error(err.into());
                        }
                        PickOutcome::Loaded(buf, w, h, rgba_vec) => {
                            let mut s = state_bg.lock().unwrap();
                            s.playlist_ui.crop_source_rgba = rgba_vec;
                            s.playlist_ui.crop_source_w = w;
                            s.playlist_ui.crop_source_h = h;
                            s.playlist_ui.crop_x = 0.5;
                            s.playlist_ui.crop_y = 0.5;
                            s.playlist_ui.crop_scale = 1.0;
                            app.set_playlist_crop_source_image(slint::Image::from_rgba8(buf));
                            app.set_playlist_crop_has_image(true);
                            app.set_playlist_crop_error("".into());
                            sync_cropper_preview_ui(&app, &s);
                        }
                    }
                });
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_playlist_crop_changed(move |cx, cy, cs| {
            let mut s = state.lock().unwrap();
            s.playlist_ui.crop_x = cx.clamp(0.0, 1.0);
            s.playlist_ui.crop_y = cy.clamp(0.0, 1.0);
            s.playlist_ui.crop_scale = cs.clamp(0.15, 1.0);
            if let Some(app_now) = weak.upgrade() {
                sync_cropper_preview_ui(&app_now, &s);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_upload_playlist_cover(move || {
            let (client_opt, rt, pid_str, rgba, w, h, cx, cy, cs, exp_rev, art_dir, locale) = {
                let s = state.lock().unwrap();
                let Some(pid_str) = s.playlist_ui.crop_playlist_id.clone() else {
                    return;
                };
                if s.playlist_ui.crop_source_rgba.is_empty()
                    || s.playlist_ui.crop_source_w == 0
                    || s.playlist_ui.crop_source_h == 0
                {
                    return;
                }
                (
                    s.api_client(),
                    s.runtime.clone(),
                    pid_str.clone(),
                    s.playlist_ui.crop_source_rgba.clone(),
                    s.playlist_ui.crop_source_w,
                    s.playlist_ui.crop_source_h,
                    s.playlist_ui.crop_x,
                    s.playlist_ui.crop_y,
                    s.playlist_ui.crop_scale,
                    playlist_expected_revision(&s, &pid_str),
                    s.art_cache_dir.clone(),
                    s.locale,
                )
            };
            #[cfg(feature = "lite")]
            let Ok(pid) = harmonia_shared::Uuid::parse_str(pid_str.trim()) else {
                return;
            };
            #[cfg(not(feature = "lite"))]
            let (Some(client), Ok(pid)) =
                (client_opt, harmonia_shared::Uuid::parse_str(pid_str.trim()))
            else {
                return;
            };
            #[cfg(feature = "lite")]
            let _ = (client_opt, exp_rev, art_dir);
            if let Some(app_now) = weak.upgrade() {
                app_now.set_playlist_crop_busy(true);
                app_now.set_playlist_crop_error("".into());
            }
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                let encode_res = tokio::task::spawn_blocking(move || {
                    let crop = normalized_square_crop(w, h, cx, cy, cs)?;
                    crop_resize_encode_png(&rgba, w, h, crop, DEFAULT_PLAYLIST_ARTWORK_SIZE)
                })
                .await;

                let png_bytes = match encode_res {
                    Ok(Ok(bytes)) => bytes,
                    Ok(Err(err)) => {
                        let msg = i18n::format_artwork_error(locale, &err);
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            app.set_playlist_crop_busy(false);
                            app.set_playlist_crop_error(msg.into());
                        });
                        return;
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            app.set_playlist_crop_busy(false);
                            app.set_playlist_crop_error(msg.into());
                        });
                        return;
                    }
                };

                #[cfg(feature = "lite")]
                {
                    let res = {
                        let mut s = state_bg.lock().unwrap();
                        let data_dir = s.lite_data_dir.clone();
                        lite_library::set_artwork(
                            &mut s.lite_playlists,
                            &data_dir,
                            pid,
                            &png_bytes,
                            "image/png",
                        )
                        .map(|updated| {
                            let _ = lite_library::save_playlists(&data_dir, &s.lite_playlists);
                            let local_path = lite_library::playlist_art_dir(&data_dir)
                                .join(format!("{}.png", pid_str));
                            let stamp = updated
                                .artwork_updated_at
                                .clone()
                                .unwrap_or_else(|| updated.revision.to_string());
                            let len = png_bytes.len() as u64;
                            record_playlist_artwork_file(
                                &mut s,
                                pid_str.clone(),
                                stamp,
                                local_path,
                                len,
                            );
                            upsert_playlist_summary(&mut s, updated);
                            s.playlist_ui.crop_source_rgba.clear();
                        })
                    };
                    let _ = weak_bg.upgrade_in_event_loop(move |app| {
                        let s = state_bg.lock().unwrap();
                        app.set_playlist_crop_busy(false);
                        match res {
                            Ok(()) => {
                                app.set_playlist_crop_dialog_open(false);
                                sync_all_models(&app, state_bg.clone(), &s);
                                sync_subtitles(&app, &s);
                            }
                            Err(msg) => {
                                app.set_playlist_crop_error(msg.into());
                            }
                        }
                    });
                    return;
                }

                #[cfg(not(feature = "lite"))]
                match client
                    .upload_playlist_artwork(pid, "cover.png", "image/png", &png_bytes, exp_rev)
                    .await
                {
                    Ok(updated) => {
                        let _ = tokio::fs::create_dir_all(&art_dir).await;
                        let local_path = art_dir.join(format!("playlist_{}.png", pid_str));
                        let _ = tokio::fs::write(&local_path, &png_bytes).await;
                        let stamp = updated
                            .artwork_updated_at
                            .clone()
                            .unwrap_or_else(|| updated.revision.to_string());
                        let len = png_bytes.len() as u64;
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            let mut s = state_bg.lock().unwrap();
                            record_playlist_artwork_file(&mut s, pid_str, stamp, local_path, len);
                            upsert_playlist_summary(&mut s, updated);
                            s.playlist_ui.crop_source_rgba.clear();
                            app.set_playlist_crop_busy(false);
                            app.set_playlist_crop_dialog_open(false);
                            sync_all_models(&app, state_bg.clone(), &s);
                            sync_subtitles(&app, &s);
                        });
                    }
                    Err(SharedError::Conflict { .. }) => {
                        let msg = apply_conflict_refresh(&client, &state_bg, Some(pid)).await;
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            let s = state_bg.lock().unwrap();
                            app.set_playlist_crop_busy(false);
                            app.set_playlist_crop_error(msg.into());
                            sync_all_models(&app, state_bg.clone(), &s);
                            sync_subtitles(&app, &s);
                        });
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            app.set_playlist_crop_busy(false);
                            app.set_playlist_crop_error(msg.into());
                        });
                    }
                }
            });
        });
    }

    // ---- Connect ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_connect(move || {
            let Some(app_now) = weak.upgrade() else {
                return;
            };
            let url = app_now.get_server_url().trim().to_string();
            let token_input = app_now.get_api_token().trim().to_string();
            let candidate_url = {
                let s = state.lock().unwrap();
                if url.is_empty() {
                    s.server_url.clone()
                } else {
                    url.clone()
                }
            };
            let locale = state.lock().unwrap().locale;
            match pairing::validate_http_server_url(&candidate_url, locale) {
                Ok(validated_url) => {
                    app_now.set_server_url(validated_url.clone().into());
                    let mut s = state.lock().unwrap();
                    let url_changed = !s.server_url.is_empty() && s.server_url != validated_url;
                    s.ws_sync.stop();
                    s.revision_tracker = RevisionTracker::new();
                    s.approval_handoff.clear();
                    s.explicit_connect_target = if url_changed {
                        Some(validated_url.clone())
                    } else {
                        None
                    };
                    s.server_url = validated_url.clone();
                    if let Some(ref prefs) = s.prefs_path {
                        if let Err(e) = i18n::save_server_url(prefs, &validated_url) {
                            eprintln!("Failed to persist server URL: {}", e);
                        }
                    }
                    sync_approval_handoff_ui(&app_now, &s);
                    sync_pairing_warning_ui(&app_now, &s);
                }
                Err(err) => {
                    let mut s = state.lock().unwrap();
                    s.ws_sync.stop();
                    s.connected = false;
                    s.approval_handoff.clear();
                    app_now.set_is_loading(false);
                    app_now.set_connection_state("error".into());
                    let status = if matches!(err, pairing::UrlValidationError::UnsupportedTls(_)) {
                        StatusState::UnsupportedTls
                    } else {
                        StatusState::AuthError(err.message().to_string())
                    };
                    set_status(&app_now, &mut s, status);
                    sync_approval_handoff_ui(&app_now, &s);
                    sync_subtitles(&app_now, &s);
                    return;
                }
            }
            app_now.set_connection_state("connecting".into());
            {
                let mut s = state.lock().unwrap();
                set_status(&app_now, &mut s, StatusState::Connecting);
            }
            app_now.set_is_loading(true);

            let state = state.clone();
            let weak = weak.clone();
            let rt = state.lock().unwrap().runtime.clone();
            rt.spawn(async move {
                let (
                    effective_url,
                    effective_token,
                    expected_server_id,
                    known_endpoints,
                    explicit_target,
                    user_entered_token,
                    art_dir,
                    verify_only,
                    http_client,
                ) = {
                    let mut s = state.lock().unwrap();
                    let user_entered = !token_input.is_empty();
                    if user_entered {
                        s.token = token_input.clone();
                        if !s.no_keyring {
                            save_token(&token_input);
                        }
                    } else if s.token.is_empty() && !s.no_keyring {
                        s.token = load_token().unwrap_or_default();
                    }
                    let explicit = s.explicit_connect_target.take();
                    (
                        s.server_url.clone(),
                        s.token.clone(),
                        if user_entered {
                            None
                        } else {
                            s.server_id.clone()
                        },
                        s.endpoint_urls.clone(),
                        explicit,
                        user_entered,
                        s.art_cache_dir.clone(),
                        s.verify_mode,
                        s.http_client.clone(),
                    )
                };

                if verify_only && !pairing::is_loopback_url(&effective_url) {
                    let state_ui = state.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let mut s = state_ui.lock().unwrap();
                        s.ws_sync.stop();
                        s.connected = false;
                        app.set_is_loading(false);
                        app.set_connection_state("error".into());
                        set_status(&app, &mut s, StatusState::BlockedNonLoopback);
                        sync_subtitles(&app, &s);
                    });
                    return;
                }

                let resolve_endpoints =
                    if explicit_target.is_some() && !known_endpoints.contains(&effective_url) {
                        Vec::new()
                    } else {
                        known_endpoints
                    };
                let try_lan_discovery = !verify_only && explicit_target.is_none();

                let (resolved_url, health, merged_endpoints) = match resolve_server_endpoint(
                    &http_client,
                    expected_server_id.as_deref(),
                    &effective_url,
                    &resolve_endpoints,
                    try_lan_discovery,
                    DISCOVERY_DEFAULT_PORT,
                )
                .await
                {
                    Ok(ok) => ok,
                    Err(EndpointResolutionError::ServerIdentityMismatch { .. }) => {
                        let state_ui = state.clone();
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            let mut s = state_ui.lock().unwrap();
                            s.ws_sync.stop();
                            s.connected = false;
                            app.set_is_loading(false);
                            app.set_connection_state("error".into());
                            set_status(&app, &mut s, StatusState::ServerIdentityMismatch);
                            sync_subtitles(&app, &s);
                        });
                        return;
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let state_ui = state.clone();
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            let mut s = state_ui.lock().unwrap();
                            s.ws_sync.stop();
                            s.connected = false;
                            app.set_is_loading(false);
                            app.set_connection_state("error".into());
                            set_status(&app, &mut s, StatusState::ConnectionFailed);
                            set_pairing(&app, &mut s, PairingState::ServerError(msg));
                            sync_subtitles(&app, &s);
                        });
                        return;
                    }
                };

                {
                    let mut s = state.lock().unwrap();
                    s.server_url = resolved_url.clone();
                    if !health.server_id.trim().is_empty() {
                        s.server_id = Some(health.server_id.clone());
                    }
                    if !health.server_name.trim().is_empty() {
                        s.server_name = health.server_name.clone();
                    }
                    s.endpoint_urls = merged_endpoints.clone();
                    if user_entered_token {
                        s.server_id =
                            (!health.server_id.trim().is_empty()).then(|| health.server_id.clone());
                    }
                    if let Some(ref prefs) = s.prefs_path {
                        let _ = i18n::save_server_url(prefs, &resolved_url);
                        if let Some(ref sid) = s.server_id {
                            let _ = i18n::save_server_id(prefs, sid);
                        }
                        let _ = i18n::save_endpoint_urls(prefs, &merged_endpoints);
                    }
                }

                let client = ApiClient::new(&resolved_url, &effective_token);
                if client.health().await.is_ok() {
                    let lib_res = client.library().await;
                    let folder_res = client.library_folder().await;
                    let initial_revision = lib_res.as_ref().ok().map(|info| info.revision);
                    let albums_res = client.albums().await;
                    let artists_res = client.artists().await;
                    let tracks_res = client.tracks().await;
                    let devices_res = client.devices().await;
                    let pending_res = client.pending_pairing_requests().await;
                    let net_eps_res = client.network_endpoints().await;

                    if let Err(err) = &albums_res {
                        let msg = err.to_string();
                        let state_ui = state.clone();
                        {
                            let mut s = state.lock().unwrap();
                            s.ws_sync.stop();
                            s.connected = false;
                        }
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            let mut s = state_ui.lock().unwrap();
                            s.connected = false;
                            app.set_is_loading(false);
                            app.set_connection_state("error".into());
                            set_status(&app, &mut s, StatusState::AuthError(msg));
                            sync_subtitles(&app, &s);
                        });
                        return;
                    }

                    let albums = albums_res.unwrap_or_default();
                    let artists = artists_res.unwrap_or_default();
                    let tracks = tracks_res.unwrap_or_default();
                    let devices = devices_res.unwrap_or_default();
                    let pending = pending_res.unwrap_or_default();
                    let counts = make_library_counts(
                        lib_res.ok().map(|info| {
                            (info.counts.albums, info.counts.tracks, info.counts.artists)
                        }),
                        albums.len(),
                        tracks.len(),
                        artists.len(),
                    );

                    {
                        let mut s = state.lock().unwrap();
                        s.connected = true;
                        s.artist_names = artists
                            .iter()
                            .map(|a| (a.id.to_string(), a.name.clone()))
                            .collect();
                        s.album_titles = albums
                            .iter()
                            .map(|a| (a.id.to_string(), a.title.clone()))
                            .collect();
                        s.albums = albums.clone();
                        s.artists = artists;
                        s.tracks = tracks;
                        s.clear_search();
                        s.devices = devices;
                        s.pending_requests = pending;
                        if let Ok(net_info) = net_eps_res {
                            let all_urls: Vec<String> =
                                net_info.endpoints.iter().map(|ep| ep.url.clone()).collect();
                            let merged =
                                merge_endpoints(&resolved_url, &s.endpoint_urls, &all_urls);
                            s.endpoint_urls = merged.clone();
                            s.server_advertised_endpoints = all_urls
                                .into_iter()
                                .filter(|u| !pairing::is_loopback_url(u))
                                .collect();
                            s.server_magic_dns = net_info.magic_dns.clone();
                            if let Some(ref prefs) = s.prefs_path {
                                let _ = i18n::save_endpoint_urls(prefs, &merged);
                            }
                        }
                        s.library_counts = Some(counts);
                        if let Some(rev) = initial_revision {
                            s.revision_tracker.set_revision(rev);
                        }
                        if let Ok(cfg) = folder_res {
                            s.lib_ui.apply_server_folder_config(&cfg);
                            if !s.lib_ui.library_folder_dirty {
                                if let Some(ref prefs) = s.prefs_path {
                                    let _ =
                                        i18n::save_library_folder_path(prefs, &cfg.selected_dir);
                                }
                            }
                        }
                        sync_summary(&mut s);
                    }

                    let resolved_url_ui = resolved_url.clone();
                    let identity_ui = if !health.server_name.trim().is_empty()
                        && !health.server_id.trim().is_empty()
                    {
                        let short_id: String = health.server_id.chars().take(8).collect();
                        format!("{} ({}...)", health.server_name, short_id)
                    } else {
                        String::new()
                    };

                    let state_ui = state.clone();
                    let weak_ui = weak.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let mut s = state_ui.lock().unwrap();
                        app.set_server_url(resolved_url_ui.into());
                        app.set_server_identity_label(identity_ui.into());
                        sync_all_models(&app, state_ui.clone(), &s);
                        sync_subtitles(&app, &s);
                        sync_pairing_warning_ui(&app, &s);
                        sync_library_folder_ui(&app, &s);
                        app.set_is_loading(false);
                        app.set_connection_state("connected".into());
                        set_status(&app, &mut s, StatusState::Connected);
                        drop(s);
                        start_desktop_ws_sync(state_ui, weak_ui);
                    });

                    fetch_missing_artworks(
                        state.clone(),
                        weak.clone(),
                        &http_client,
                        &resolved_url,
                        &effective_token,
                        albums,
                        art_dir,
                    )
                    .await;
                } else {
                    let state_ui = state.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let mut s = state_ui.lock().unwrap();
                        s.connected = false;
                        app.set_is_loading(false);
                        app.set_connection_state("error".into());
                        set_status(&app, &mut s, StatusState::ConnectionFailed);
                        sync_subtitles(&app, &s);
                    });
                }
            });
        });
    }

    // ---- Server Discovery & Disconnect ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_discover_servers(move || {
            let (rt, locale, current_url) = {
                let s = state.lock().unwrap();
                (s.runtime.clone(), s.locale, s.server_url.clone())
            };
            if let Some(app) = weak.upgrade() {
                app.set_discovering_servers(true);
                app.set_discovery_status(
                    match locale {
                        Locale::Ru => "Поиск серверов Harmonia в локальной сети...",
                        Locale::En => "Searching LAN for Harmonia servers...",
                    }
                    .into(),
                );
            }
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                let ts_status = tokio::task::spawn_blocking(tailscale::probe_local_status)
                    .await
                    .unwrap_or_default();
                let mut extra = if current_url.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![current_url]
                };
                for cand in tailscale::peer_candidate_urls(&ts_status, &[8083, 8085]) {
                    if !extra.contains(&cand) {
                        extra.push(cand);
                    }
                }
                let found = discover_lan_servers(
                    Duration::from_millis(950),
                    DISCOVERY_DEFAULT_PORT,
                    &extra,
                )
                .await;
                let _ = weak_bg.upgrade_in_event_loop(move |app| {
                    let items: Vec<DiscoveredServerItem> = found
                        .iter()
                        .map(|srv| {
                            let has_ts = srv
                                .endpoints
                                .iter()
                                .any(|u| harmonia_shared::is_tailscale_url(u));
                            let has_lan = srv.endpoints.iter().any(|u| {
                                matches!(
                                    harmonia_shared::classify_endpoint_kind(u),
                                    harmonia_shared::EndpointKind::Lan
                                )
                            });
                            let tag = match (has_lan, has_ts) {
                                (true, true) => "LAN · Tailscale",
                                (false, true) => "Tailscale",
                                (true, false) => "LAN",
                                (false, false) => "",
                            };
                            let label = if tag.is_empty() {
                                srv.endpoints.join(" · ")
                            } else if srv.endpoints.is_empty() {
                                tag.to_string()
                            } else {
                                format!("{} · {}", tag, srv.endpoints.join(" · "))
                            };
                            DiscoveredServerItem {
                                server_id: srv.server_id.clone().into(),
                                server_name: srv.server_name.clone().into(),
                                primary_url: srv.primary_url.clone().into(),
                                endpoints_label: label.into(),
                            }
                        })
                        .collect();
                    let locale = {
                        let mut s = state_bg.lock().unwrap();
                        s.tailscale_status = ts_status;
                        s.discovered_servers = found;
                        sync_tailscale_ui(&app, &s);
                        sync_pairing_warning_ui(&app, &s);
                        s.locale
                    };
                    let status = if items.is_empty() {
                        match locale {
                            Locale::Ru => {
                                "Серверы в LAN / Tailscale не найдены. Укажите адрес вручную."
                            }
                            Locale::En => {
                                "No LAN / Tailscale servers found. Enter server address manually."
                            }
                        }
                        .to_string()
                    } else {
                        match locale {
                            Locale::Ru => format!("Найдено серверов: {}", items.len()),
                            Locale::En => format!("Servers found: {}", items.len()),
                        }
                    };
                    app.set_discovered_servers(ModelRc::new(VecModel::from(items)));
                    app.set_discovery_status(status.into());
                    app.set_discovering_servers(false);
                });
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_select_discovered_server(move |url| {
            let url_str = url.to_string();
            let should_auto_connect = {
                let mut s = state.lock().unwrap();
                s.explicit_connect_target = Some(url_str.clone());
                let has_bound_identity = !s.token.is_empty() && s.server_id.is_some();
                if !has_bound_identity {
                    if let Some(found) = s
                        .discovered_servers
                        .iter()
                        .find(|d| d.primary_url == url_str || d.endpoints.contains(&url_str))
                        .cloned()
                    {
                        s.endpoint_urls = merge_endpoints(&url_str, &found.endpoints, &[]);
                        if !found.server_id.trim().is_empty() && s.server_id.is_none() {
                            s.server_id = Some(found.server_id);
                        }
                        if let Some(ref prefs) = s.prefs_path {
                            let _ = i18n::save_server_url(prefs, &url_str);
                            let _ = i18n::save_endpoint_urls(prefs, &s.endpoint_urls);
                        }
                    }
                }
                !s.token.is_empty()
            };
            if let Some(app) = weak.upgrade() {
                app.set_server_url(url_str.into());
                if should_auto_connect {
                    app.set_connect_dialog_open(false);
                    app.invoke_connect();
                }
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_disconnect_server(move || {
            {
                let mut s = state.lock().unwrap();
                s.ws_sync.stop();
                s.connected = false;
                s.token.clear();
                s.server_id = None;
                s.server_name.clear();
                s.endpoint_urls.clear();
                s.devices.clear();
                s.pending_requests.clear();
                s.approval_handoff.clear();
                s.active_qr_uri = None;
                if !s.no_keyring {
                    delete_token();
                }
                if let Some(ref prefs) = s.prefs_path {
                    let _ = i18n::save_server_id(prefs, "");
                    let _ = i18n::save_endpoint_urls(prefs, &[]);
                }
            }
            if let Some(app) = weak.upgrade() {
                let mut s = state.lock().unwrap();
                app.set_api_token("".into());
                app.set_server_identity_label("".into());
                app.set_show_qr(false);
                app.set_connection_state("disconnected".into());
                set_status(&app, &mut s, StatusState::Offline);
                sync_devices_models(&app, &s);
                sync_approval_handoff_ui(&app, &s);
                sync_subtitles(&app, &s);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_refresh_tailscale(move || {
            let (rt, weak_bg, state_bg) = (
                state.lock().unwrap().runtime.clone(),
                weak.clone(),
                state.clone(),
            );
            rt.spawn(async move {
                let status = tokio::task::spawn_blocking(tailscale::probe_local_status)
                    .await
                    .unwrap_or_default();
                let _ = weak_bg.upgrade_in_event_loop(move |app| {
                    let mut s = state_bg.lock().unwrap();
                    s.tailscale_status = status;
                    sync_tailscale_ui(&app, &s);
                    sync_pairing_warning_ui(&app, &s);
                });
            });
        });
    }

    {
        let state = state.clone();
        app.on_tailscale_action(move || {
            let (rt, installed) = {
                let s = state.lock().unwrap();
                (s.runtime.clone(), s.tailscale_status.installed)
            };
            rt.spawn(async move {
                let _ =
                    tokio::task::spawn_blocking(move || tailscale::launch_or_connect(installed))
                        .await;
            });
        });
    }

    {
        let state = state.clone();
        app.on_copy_tailscale_address(move || {
            let addr = {
                let s = state.lock().unwrap();
                s.tailscale_status
                    .preferred_address()
                    .or(s.server_magic_dns.as_deref())
                    .map(ToString::to_string)
            };
            if let Some(addr) = addr {
                if let Ok(mut clipboard) = arboard::Clipboard::new() {
                    let _ = clipboard.set_text(addr);
                }
            }
        });
    }

    // ---- Refresh Library ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_refresh_library(move || {
            refresh_library_async(state.clone(), weak.clone(), false);
        });
    }

    // ---- Scan Library & Cooperative Cancel (Task 7) ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_scan_library(move || {
            start_background_scan_async(state.clone(), weak.clone());
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_cancel_scan(move || {
            let (client_opt, rt) = {
                let mut s = state.lock().unwrap();
                if !s.lib_ui.scan_status.active {
                    return;
                }
                s.lib_ui.scan_status.cancel_requested = true;
                if let Some(app_now) = weak.upgrade() {
                    sync_scan_progress_ui(&app_now, &s);
                }
                (s.api_client(), s.runtime.clone())
            };
            let Some(client) = client_opt else {
                return;
            };
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                if let Ok(st) = client.scan_cancel().await {
                    let _ = weak_bg.upgrade_in_event_loop(move |app| {
                        let mut s = state_bg.lock().unwrap();
                        s.lib_ui.scan_status = st;
                        sync_scan_progress_ui(&app, &s);
                    });
                }
            });
        });
    }

    // ---- Music Library Folder Selection (Task 5) ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_browse_library_folder(move || {
            let (picker_title, initial_dir, blocked_dirs, rt, already_picking) = {
                let mut s = state.lock().unwrap();
                if s.lib_ui.library_folder_picking {
                    return;
                }
                s.lib_ui.library_folder_picking = true;
                let title = i18n::ui_copy(s.locale)
                    .settings_folder_picker_title
                    .to_string();
                let init = if !s.lib_ui.library_selected_dir.trim().is_empty() {
                    Some(PathBuf::from(&s.lib_ui.library_selected_dir))
                } else if !s.lib_ui.library_indexed_dir.trim().is_empty() {
                    Some(PathBuf::from(&s.lib_ui.library_indexed_dir))
                } else {
                    None
                };
                (
                    title,
                    init,
                    vec![s.art_cache_dir.clone()],
                    s.runtime.clone(),
                    false,
                )
            };
            let _ = already_picking;
            if let Some(app_now) = weak.upgrade() {
                app_now.set_library_folder_picking(true);
            }
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                let pick_res = tokio::task::spawn_blocking(move || {
                    folder_picker::pick_music_folder_native(&picker_title, initial_dir.as_deref())
                })
                .await
                .unwrap_or_else(|e| Err(format!("Folder dialog failed: {e}")));

                let _ = weak_bg.upgrade_in_event_loop(move |app| {
                    let mut s = state_bg.lock().unwrap();
                    s.lib_ui.library_folder_picking = false;
                    match pick_res {
                        Ok(Some(picked_path)) => {
                            let blocked_refs: Vec<&std::path::Path> =
                                blocked_dirs.iter().map(PathBuf::as_path).collect();
                            let raw = picked_path.to_string_lossy().to_string();
                            match folder_picker::validate_music_folder_local(&raw, &blocked_refs) {
                                Ok(valid_path) => {
                                    let valid_str = valid_path.to_string_lossy().to_string();
                                    s.lib_ui.apply_local_selection(valid_str.clone());
                                    if let Some(ref prefs) = s.prefs_path {
                                        let _ = i18n::save_library_folder_path(prefs, &valid_str);
                                    }
                                }
                                Err(verr) => {
                                    s.lib_ui.library_folder_error =
                                        i18n::format_folder_validation_error(s.locale, &verr);
                                }
                            }
                        }
                        Ok(None) => {
                            // User cancelled OS dialog — preserve existing selection and catalog.
                        }
                        Err(err) => {
                            s.lib_ui.library_folder_error = err;
                        }
                    }
                    sync_library_folder_ui(&app, &s);
                });
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_save_library_folder_only(move || {
            submit_library_folder_change(state.clone(), weak.clone(), false);
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_apply_folder_and_scan(move || {
            submit_library_folder_change(state.clone(), weak.clone(), true);
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_revert_library_folder(move || {
            let mut s = state.lock().unwrap();
            s.lib_ui.revert_to_indexed();
            let reverted = s.lib_ui.library_selected_dir.clone();
            if let Some(ref prefs) = s.prefs_path {
                let _ = i18n::save_library_folder_path(prefs, &reverted);
            }
            if let Some(app_now) = weak.upgrade() {
                sync_library_folder_ui(&app_now, &s);
            }
        });
    }

    // ---- Search (local-first, 160ms debounced remote, generation-guarded) ----
    {
        let state = state.clone();
        let weak = weak.clone();
        let search_generation = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let search_debounce_timer = std::rc::Rc::new(slint::Timer::default());
        app.on_search(move || {
            let Some(app_now) = weak.upgrade() else {
                return;
            };
            let query = app_now.get_search_query().trim().to_string();
            let gen = search_generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            search_debounce_timer.stop();

            if query.is_empty() {
                app_now.set_is_loading(false);
                let mut s = state.lock().unwrap();
                s.clear_search();
                sync_search_models(&app_now, &s);
                sync_subtitles(&app_now, &s);
                return;
            }

            // Immediate local-first catalog filter so typing feels instantaneous.
            let has_client = {
                let mut s = state.lock().unwrap();
                let resp = search_catalog(&s.artists, &s.albums, &s.tracks, &query);
                let has_c = s.api_client().is_some();
                s.apply_search_response(query.clone(), resp, !has_c);
                sync_search_models(&app_now, &s);
                sync_subtitles(&app_now, &s);
                has_c
            };

            if !has_client {
                app_now.set_is_loading(false);
                return;
            }

            let state_deb = state.clone();
            let weak_deb = weak.clone();
            let gen_ref = search_generation.clone();
            search_debounce_timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(160),
                move || {
                    if gen_ref.load(std::sync::atomic::Ordering::SeqCst) != gen {
                        return;
                    }
                    if let Some(app_deb) = weak_deb.upgrade() {
                        app_deb.set_is_loading(true);
                    }
                    let Some(client) = state_deb.lock().unwrap().api_client() else {
                        if let Some(app_deb) = weak_deb.upgrade() {
                            app_deb.set_is_loading(false);
                        }
                        return;
                    };
                    let rt = state_deb.lock().unwrap().runtime.clone();
                    let query = query.clone();
                    let state_bg = state_deb.clone();
                    let weak_bg = weak_deb.clone();
                    let gen_bg = gen_ref.clone();
                    rt.spawn(async move {
                        let res = client.search_catalog(&query).await;
                        if gen_bg.load(std::sync::atomic::Ordering::SeqCst) != gen {
                            return;
                        }
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            if gen_bg.load(std::sync::atomic::Ordering::SeqCst) != gen {
                                return;
                            }
                            app.set_is_loading(false);
                            match res {
                                Ok(found) => {
                                    let mut s = state_bg.lock().unwrap();
                                    s.apply_search_response(query, found, false);
                                    sync_search_models(&app, &s);
                                    sync_subtitles(&app, &s);
                                }
                                Err(e) => {
                                    let mut s = state_bg.lock().unwrap();
                                    let local =
                                        search_catalog(&s.artists, &s.albums, &s.tracks, &query);
                                    let has_local = local.best.is_some()
                                        || !local.tracks.is_empty()
                                        || !local.albums.is_empty()
                                        || !local.artists.is_empty();
                                    if has_local || s.last_search_query != query {
                                        s.apply_search_response(query, local, true);
                                    } else {
                                        s.last_search_query = query;
                                        s.search_offline_fallback = true;
                                    }
                                    sync_search_models(&app, &s);
                                    sync_subtitles(&app, &s);
                                    set_status(
                                        &app,
                                        &mut s,
                                        StatusState::SearchOfflineFallback(e.to_string()),
                                    );
                                }
                            }
                        });
                    });
                },
            );
        });
    }

    // ---- Select Album / Back to Albums ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_select_album(move |album_id| {
            let id_str = album_id.to_string();
            let (client_opt, album_uuid) = {
                let mut s = state.lock().unwrap();
                s.selected_album_id = Some(id_str.clone());
                s.album_tracks = s
                    .tracks
                    .iter()
                    .filter(|t| t.album_id.to_string() == id_str)
                    .cloned()
                    .collect();
                let found = s
                    .albums
                    .iter()
                    .find(|a| a.id.to_string() == id_str)
                    .map(|a| a.id);
                (s.api_client(), found)
            };

            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_selected_album(&app_now, &s);
            }

            if let (Some(client), Some(uuid)) = (client_opt, album_uuid) {
                if let Some(app_now) = weak.upgrade() {
                    app_now.set_is_loading(true);
                }
                let state = state.clone();
                let weak = weak.clone();
                let rt = state.lock().unwrap().runtime.clone();
                rt.spawn(async move {
                    let res = client.album_tracks(uuid).await;
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        app.set_is_loading(false);
                        let mut s = state.lock().unwrap();
                        if let Ok(tracks) = res {
                            s.album_tracks = tracks;
                        }
                        sync_selected_album(&app, &s);
                    });
                });
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_back_to_albums(move || {
            let mut s = state.lock().unwrap();
            s.selected_album_id = None;
            s.album_tracks.clear();
            if let Some(app) = weak.upgrade() {
                app.set_selected_album_id("".into());
            }
        });
    }

    // ---- Albums Sorting & Grouping ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_set_album_sort_mode(move |raw_mode| {
            let mut s = state.lock().unwrap();
            let mode = AlbumSortMode::from_i32(raw_mode);
            s.lib_ui.album_sort_mode = mode;
            if mode == AlbumSortMode::YearGroupedByArtist {
                s.lib_ui.album_grouped_mode = true;
            }
            if let Some(app_now) = weak.upgrade() {
                sync_albums_controls(&app_now, &s);
                let arts = load_art_images(&s);
                sync_albums_model_with_arts(&app_now, &s, &arts);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_toggle_album_sort_direction(move || {
            let mut s = state.lock().unwrap();
            s.lib_ui.album_sort_dir = s.lib_ui.album_sort_dir.flip();
            if let Some(app_now) = weak.upgrade() {
                sync_albums_controls(&app_now, &s);
                let arts = load_art_images(&s);
                sync_albums_model_with_arts(&app_now, &s, &arts);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_toggle_album_grouped_mode(move || {
            let mut s = state.lock().unwrap();
            s.lib_ui.album_grouped_mode = !s.lib_ui.album_grouped_mode;
            if let Some(app_now) = weak.upgrade() {
                sync_albums_controls(&app_now, &s);
                let arts = load_art_images(&s);
                sync_albums_model_with_arts(&app_now, &s, &arts);
            }
        });
    }

    // ---- Select Artist / Back to Artists / Play or Queue Artist ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_select_artist(move |artist_id| {
            let id_str = artist_id.to_string();
            let (client_opt, artist_uuid) = {
                let mut s = state.lock().unwrap();
                s.selected_artist_id = Some(id_str.clone());
                populate_artist_detail_local(&mut s, &id_str);
                let uuid = s
                    .artists
                    .iter()
                    .find(|a| a.id.to_string() == id_str)
                    .map(|a| a.id);
                (s.api_client(), uuid)
            };

            if let Some(app_now) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_selected_artist(&app_now, &s);
            }

            if let (Some(client), Some(uuid)) = (client_opt, artist_uuid) {
                let state = state.clone();
                let weak = weak.clone();
                let rt = state.lock().unwrap().runtime.clone();
                rt.spawn(async move {
                    let res = client.artist_albums(uuid).await;
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let mut s = state.lock().unwrap();
                        if let Ok(albums) = res {
                            let owned_album_ids: Vec<_> = albums
                                .iter()
                                .filter(|a| a.album_artist_id == Some(uuid))
                                .map(|a| a.id)
                                .collect();
                            s.artist_albums = albums;
                            s.artist_tracks = s
                                .tracks
                                .iter()
                                .filter(|t| {
                                    t.artist_ids.contains(&uuid)
                                        || owned_album_ids.contains(&t.album_id)
                                })
                                .cloned()
                                .collect();
                        }
                        sync_selected_artist(&app, &s);
                    });
                });
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_back_to_artists(move || {
            let mut s = state.lock().unwrap();
            s.selected_artist_id = None;
            s.artist_albums.clear();
            s.artist_tracks.clear();
            if let Some(app) = weak.upgrade() {
                app.set_selected_artist_id("".into());
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_play_artist(move |artist_id| {
            play_or_queue_artist(state.clone(), weak.clone(), artist_id.to_string(), true);
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_queue_artist(move |artist_id| {
            play_or_queue_artist(state.clone(), weak.clone(), artist_id.to_string(), false);
        });
    }

    // ---- Play / Queue Album ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_play_album(move |album_id| {
            play_or_queue_album(state.clone(), weak.clone(), album_id.to_string(), true);
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_queue_album(move |album_id| {
            play_or_queue_album(state.clone(), weak.clone(), album_id.to_string(), false);
        });
    }

    // ---- Play / Queue Track ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_play_track(move |track_id| {
            let id_str = track_id.to_string();
            let track_opt = {
                let mut s = state.lock().unwrap();
                let found = find_track_by_id(&s, &id_str);
                if let Some(ref t) = found {
                    if let Some(pos) = s.queue.iter().position(|q| q.id == t.id) {
                        s.queue_index = Some(pos);
                    } else {
                        s.queue.push(t.clone());
                        s.queue_index = Some(s.queue.len() - 1);
                    }
                    // Never replay the manually selected track right away.
                    if let Some(cur) = s.queue_index {
                        s.shuffle_remaining.retain(|&i| i != cur);
                    }
                }
                found
            };
            if let Some(track) = track_opt {
                if let Some(app) = weak.upgrade() {
                    let s = state.lock().unwrap();
                    sync_queue_model(&app, &s);
                }
                start_playback_track(state.clone(), weak.clone(), track);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_queue_track(move |track_id| {
            let id_str = track_id.to_string();
            let mut s = state.lock().unwrap();
            if let Some(t) = find_track_by_id(&s, &id_str) {
                s.queue.push(t);
                if let Some(app) = weak.upgrade() {
                    sync_queue_model(&app, &s);
                }
            }
        });
    }

    // ---- Transport Controls ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_toggle_play_pause(move || {
            let mut s = state.lock().unwrap();
            if let Some(ref player) = s.player {
                if s.paused {
                    player.play();
                    s.paused = false;
                    s.playing = true;
                } else {
                    player.pause();
                    s.paused = true;
                }
                let playing = s.playing;
                let paused = s.paused;
                drop(s);
                if let Some(app) = weak.upgrade() {
                    app.set_playing(playing);
                    app.set_paused(paused);
                }
            } else if let Some(track) = s.current_track.clone() {
                drop(s);
                start_playback_track(state.clone(), weak.clone(), track);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_stop_playback(move || {
            let (old_player, old_cancel, rt) = {
                let mut s = state.lock().unwrap();
                s.playback_gen = s.playback_gen.wrapping_add(1);
                s.seek_gen = s.seek_gen.wrapping_add(1);
                s.pending_seek_until = None;
                let old_cancel = s.active_stream_cancel.take();
                let old_player = s.player.take();
                s.playing = false;
                s.paused = false;
                s.can_seek = false;
                s.is_seeking_drag = false;
                s.current_duration_ms = 0;
                (old_player, old_cancel, s.runtime.clone())
            };
            if let Some(cancel) = old_cancel {
                cancel.cancel();
            }
            if let Some(p) = old_player {
                // Keep the persistent WASAPI sink alive and drop/stop the Player off the UI lock.
                rt.spawn_blocking(move || {
                    p.stop();
                    drop(p);
                });
            }
            if let Some(app) = weak.upgrade() {
                app.set_is_loading(false);
                app.set_playing(false);
                app.set_paused(false);
                app.set_progress(0.0);
                app.set_position_label("0:00".into());
                app.set_can_seek(false);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_prev_track(move || {
            let track_opt = {
                let mut s = state.lock().unwrap();
                prev_playback_index(&mut s).and_then(|idx| s.queue.get(idx).cloned())
            };
            if let Some(t) = track_opt {
                if let Some(app) = weak.upgrade() {
                    let s = state.lock().unwrap();
                    sync_queue_model(&app, &s);
                }
                start_playback_track(state.clone(), weak.clone(), t);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_next_track(move || {
            advance_queue(state.clone(), weak.clone());
        });
    }

    // ---- Shuffle / Repeat ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_shuffle_toggled(move || {
            let (shuffle, repeat_mode, prefs_path, rt) = {
                let mut s = state.lock().unwrap();
                s.shuffle = !s.shuffle;
                s.shuffle_remaining.clear();
                (
                    s.shuffle,
                    s.repeat_mode,
                    s.prefs_path.clone(),
                    s.runtime.clone(),
                )
            };
            if let Some(path) = prefs_path {
                spawn_persist_playback_prefs(rt, path, shuffle, repeat_mode);
            }
            if let Some(app_now) = weak.upgrade() {
                app_now.set_shuffle_enabled(shuffle);
            }
        });
    }
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_repeat_toggled(move || {
            let (repeat_mode, shuffle, prefs_path, rt) = {
                let mut s = state.lock().unwrap();
                s.repeat_mode = match s.repeat_mode {
                    RepeatMode::Off => RepeatMode::Track,
                    RepeatMode::Track => RepeatMode::Album,
                    RepeatMode::Album => RepeatMode::Off,
                };
                s.repeat_album_id = None;
                s.shuffle_remaining.clear();
                (
                    s.repeat_mode,
                    s.shuffle,
                    s.prefs_path.clone(),
                    s.runtime.clone(),
                )
            };
            if let Some(path) = prefs_path {
                spawn_persist_playback_prefs(rt, path, shuffle, repeat_mode);
            }
            if let Some(app_now) = weak.upgrade() {
                app_now.set_repeat_mode(repeat_mode_label(repeat_mode).into());
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_seek_preview(move |ratio| {
            let mut s = state.lock().unwrap();
            let duration_ms = s.effective_duration_ms();
            if s.can_seek && duration_ms > 0 {
                s.is_seeking_drag = true;
                let preview_ms = compute_seek_target_ms(ratio, duration_ms);
                drop(s);
                if let Some(app) = weak.upgrade() {
                    app.set_position_label(format_duration(preview_ms as i64).into());
                }
            }
        });
    }

    {
        let state = state.clone();
        app.on_seek_canceled(move || {
            let mut s = state.lock().unwrap();
            s.is_seeking_drag = false;
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_seek_to(move |ratio| {
            let clamped = ratio.clamp(0.0, 1.0);
            if let Some(target_ms) = dispatch_async_seek(state.clone(), weak.clone(), clamped) {
                if let Some(app) = weak.upgrade() {
                    app.set_progress(clamped);
                    app.set_position_label(format_duration(target_ms as i64).into());
                }
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_set_volume(move |val| {
            let mut s = state.lock().unwrap();
            let clamped = val.clamp(0.0, 1.0);
            s.volume = clamped;
            if clamped > 0.01 {
                s.muted = false;
                s.pre_mute_volume = clamped;
            } else {
                s.muted = true;
            }
            if let Some(ref player) = s.player {
                player.set_volume(clamped);
            }
            if let Some(app_now) = weak.upgrade() {
                app_now.set_muted(s.muted);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_toggle_mute(move || {
            let mut s = state.lock().unwrap();
            if s.muted || s.volume <= 0.01 {
                let restore = if s.pre_mute_volume > 0.05 {
                    s.pre_mute_volume
                } else {
                    0.85
                };
                s.muted = false;
                s.volume = restore;
            } else {
                s.pre_mute_volume = s.volume;
                s.muted = true;
                s.volume = 0.0;
            }
            let vol = s.volume;
            let muted = s.muted;
            if let Some(ref player) = s.player {
                player.set_volume(vol);
            }
            if let Some(app_now) = weak.upgrade() {
                app_now.set_volume(vol);
                app_now.set_muted(muted);
            }
        });
    }

    // ---- Prepare Context Menu Targets ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_prepare_context(move |kind, id| {
            let id_str = id.to_string();
            let s = state.lock().unwrap();
            let (album_id, artist_id) = if kind == "album" {
                let art_id = s
                    .albums
                    .iter()
                    .find(|a| a.id.to_string() == id_str)
                    .and_then(|a| a.album_artist_id)
                    .map(|u| u.to_string())
                    .unwrap_or_default();
                (id_str, art_id)
            } else if let Some(track) = find_track_by_id(&s, &id_str) {
                (track.album_id.to_string(), s.resolve_artist_id(&track))
            } else {
                (String::new(), String::new())
            };
            drop(s);
            if let Some(app_now) = weak.upgrade() {
                app_now.set_context_target_album_id(album_id.into());
                app_now.set_context_target_artist_id(artist_id.into());
            }
        });
    }

    // ---- Track Metadata Editor Dialog (Task 8) ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_edit_track_metadata(move |id| {
            let id_str = id.trim().to_string();
            let (client_opt, rt, initial_baseline, track_uuid) = {
                let mut s = state.lock().unwrap();
                let Some(track) = find_track_by_id(&s, &id_str) else {
                    return;
                };
                let album = s.albums.iter().find(|a| a.id == track.album_id);
                let album_title = album.map(|a| a.title.clone()).unwrap_or_default();
                let year_str = album
                    .and_then(|a| a.year)
                    .map(|y| y.to_string())
                    .unwrap_or_default();
                let artists_csv = s.resolve_artist_name(&track);
                let baseline = MetadataEditBaseline {
                    track_id: id_str.clone(),
                    title: track.title.clone(),
                    artists_csv,
                    album: album_title,
                    year: year_str,
                    genre: String::new(),
                };
                s.lib_ui.meta_baseline = Some(baseline.clone());
                (s.api_client(), s.runtime.clone(), baseline, track.id)
            };

            if let Some(app_now) = weak.upgrade() {
                app_now.set_meta_track_id(initial_baseline.track_id.clone().into());
                app_now.set_meta_title(initial_baseline.title.clone().into());
                app_now.set_meta_artists(initial_baseline.artists_csv.clone().into());
                app_now.set_meta_album(initial_baseline.album.clone().into());
                app_now.set_meta_year(initial_baseline.year.clone().into());
                app_now.set_meta_genre(initial_baseline.genre.clone().into());
                app_now.set_meta_confirm_write_step(false);
                app_now.set_meta_saving(false);
                app_now.set_meta_error("".into());
                app_now.set_meta_diff_summary("".into());
                app_now.set_meta_dialog_open(true);
            }

            if let Some(client) = client_opt {
                let state_bg = state.clone();
                let weak_bg = weak.clone();
                rt.spawn(async move {
                    if let Ok(detail) = client.track(track_uuid).await {
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            if !app.get_meta_dialog_open()
                                || app.get_meta_track_id().as_str() != id_str
                            {
                                return;
                            }
                            let mut s = state_bg.lock().unwrap();
                            let artists_csv = if !detail.artists.is_empty() {
                                detail
                                    .artists
                                    .iter()
                                    .map(|a| a.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            } else {
                                s.resolve_artist_name(&detail.track)
                            };
                            let album = s.albums.iter().find(|a| a.id == detail.track.album_id);
                            let album_title = album.map(|a| a.title.clone()).unwrap_or_default();
                            let year_str = album
                                .and_then(|a| a.year)
                                .map(|y| y.to_string())
                                .unwrap_or_default();
                            let genre_str = detail.genres.first().cloned().unwrap_or_default();
                            let updated = MetadataEditBaseline {
                                track_id: id_str,
                                title: detail.track.title,
                                artists_csv,
                                album: album_title,
                                year: year_str,
                                genre: genre_str,
                            };
                            app.set_meta_title(updated.title.clone().into());
                            app.set_meta_artists(updated.artists_csv.clone().into());
                            app.set_meta_album(updated.album.clone().into());
                            app.set_meta_year(updated.year.clone().into());
                            app.set_meta_genre(updated.genre.clone().into());
                            app.set_meta_diff_summary("".into());
                            s.lib_ui.meta_baseline = Some(updated);
                        });
                    }
                });
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_refresh_meta_diff(move || {
            let Some(app_now) = weak.upgrade() else {
                return;
            };
            let s = state.lock().unwrap();
            let title = app_now.get_meta_title().to_string();
            let artists = app_now.get_meta_artists().to_string();
            let album = app_now.get_meta_album().to_string();
            let year = app_now.get_meta_year().to_string();
            let genre = app_now.get_meta_genre().to_string();
            let diff = if let Some(ref base) = s.lib_ui.meta_baseline {
                format_metadata_diff_summary(
                    s.locale, base, &title, &artists, &album, &year, &genre,
                )
            } else {
                String::new()
            };
            app_now.set_meta_diff_summary(diff.into());
            app_now.set_meta_error("".into());
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_save_track_metadata(move |write_source_file| {
            let Some(app_now) = weak.upgrade() else {
                return;
            };
            let id_str = app_now.get_meta_track_id().to_string();
            let Ok(uuid) = id_str.trim().parse() else {
                return;
            };
            let title = app_now.get_meta_title().to_string();
            let artists_raw = app_now.get_meta_artists().to_string();
            let album = app_now.get_meta_album().to_string();
            let year_raw = app_now.get_meta_year().to_string();
            let genre_raw = app_now.get_meta_genre().to_string();

            let (client_opt, rt, locale) = {
                let s = state.lock().unwrap();
                (s.api_client(), s.runtime.clone(), s.locale)
            };
            let req = match parse_metadata_edit_inputs(
                locale,
                &title,
                &artists_raw,
                &album,
                &year_raw,
                &genre_raw,
                write_source_file,
            ) {
                Ok(r) => r,
                Err(msg) => {
                    app_now.set_meta_error(msg.into());
                    return;
                }
            };
            let Some(client) = client_opt else {
                return;
            };
            app_now.set_meta_saving(true);
            app_now.set_meta_error("".into());

            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                let res = client.update_track_metadata(uuid, &req).await;
                let weak_ui = weak_bg.clone();
                let _ = weak_bg.upgrade_in_event_loop(move |app| {
                    app.set_meta_saving(false);
                    match res {
                        Ok(updated) => {
                            app.set_meta_confirm_write_step(false);
                            app.set_meta_dialog_open(false);
                            app.set_meta_error("".into());

                            let new_artist_label = if !updated.track.artists.is_empty() {
                                updated
                                    .track
                                    .artists
                                    .iter()
                                    .map(|a| a.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            } else {
                                let s = state_bg.lock().unwrap();
                                s.resolve_artist_name(&updated.track.track)
                            };

                            {
                                let mut s = state_bg.lock().unwrap();
                                for a in &updated.track.artists {
                                    s.artist_names.insert(a.id.to_string(), a.name.clone());
                                }
                                if let Some(ref cur) = s.current_track {
                                    if cur.id == updated.track.track.id {
                                        s.current_track = Some(updated.track.track.clone());
                                        app.set_current_track(
                                            updated.track.track.title.clone().into(),
                                        );
                                        app.set_current_artist(new_artist_label.clone().into());
                                        sync_current_player_nav(&app, &s);
                                    }
                                }
                                for qt in &mut s.queue {
                                    if qt.id == updated.track.track.id {
                                        *qt = updated.track.track.clone();
                                    }
                                }
                                sync_queue_model(&app, &s);
                            }
                            refresh_library_async(state_bg, weak_ui, false);
                        }
                        Err(err) => {
                            app.set_meta_confirm_write_step(false);
                            app.set_meta_error(err.to_string().into());
                        }
                    }
                });
            });
        });
    }

    // ---- Queue Actions ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_play_queue_index(move |idx| {
            let track_opt = {
                let mut s = state.lock().unwrap();
                let u = idx.max(0) as usize;
                if u < s.queue.len() {
                    s.queue_index = Some(u);
                    s.shuffle_remaining.retain(|&i| i != u);
                    s.queue.get(u).cloned()
                } else {
                    None
                }
            };
            if let Some(t) = track_opt {
                if let Some(app) = weak.upgrade() {
                    let s = state.lock().unwrap();
                    sync_queue_model(&app, &s);
                }
                start_playback_track(state.clone(), weak.clone(), t);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_remove_queue_index(move |idx| {
            let mut s = state.lock().unwrap();
            let u = idx.max(0) as usize;
            if u < s.queue.len() {
                s.queue.remove(u);
                s.shuffle_remaining.clear();
                if let Some(cur) = s.queue_index {
                    if u < cur {
                        s.queue_index = Some(cur - 1);
                    } else if u == cur {
                        s.queue_index = None;
                        s.repeat_album_id = None;
                    }
                }
            }
            if let Some(app) = weak.upgrade() {
                sync_queue_model(&app, &s);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_clear_queue(move || {
            let mut s = state.lock().unwrap();
            s.queue.clear();
            s.queue_index = None;
            s.repeat_album_id = None;
            s.shuffle_remaining.clear();
            if let Some(app) = weak.upgrade() {
                sync_queue_model(&app, &s);
            }
        });
    }

    // ---- Pairing & Devices ----
    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_set_pairing_server_url(move |raw_url| {
            let mut s = state.lock().unwrap();
            s.pairing_server_url = raw_url.trim().to_string();
            let updated = s.pairing_server_url.clone();
            if let Some(ref prefs) = s.prefs_path {
                if let Err(e) = i18n::save_pairing_server_url(prefs, &updated) {
                    eprintln!("Failed to persist advertised pairing URL: {}", e);
                }
            }
            if let Some(app) = weak.upgrade() {
                sync_pairing_warning_ui(&app, &s);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_copy_delivery_capability(move || {
            let mut s = state.lock().unwrap();
            if let Err(err) = s.approval_handoff.copy_with(|cap| {
                let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
                cb.set_text(cap.to_string()).map_err(|e| e.to_string())
            }) {
                if let Some(app) = weak.upgrade() {
                    set_pairing(&app, &mut s, PairingState::PairingError(err));
                }
            } else if let Some(app) = weak.upgrade() {
                sync_approval_handoff_ui(&app, &s);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_dismiss_delivery_capability(move || {
            let mut s = state.lock().unwrap();
            s.approval_handoff.dismiss();
            if let Some(app) = weak.upgrade() {
                set_pairing(&app, &mut s, PairingState::None);
                sync_approval_handoff_ui(&app, &s);
            }
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_start_pairing(move || {
            let (client_opt, desktop_url, advertised_url, server_eps, local_ts, locale) = {
                let mut s = state.lock().unwrap();
                // New pairing operation clears any previous ephemeral approval secret.
                s.approval_handoff.clear();
                let http_port = url::Url::parse(&s.server_url)
                    .ok()
                    .and_then(|u| u.port())
                    .unwrap_or(8083);
                let ts_pair = if s.tailscale_status.connected {
                    s.tailscale_status
                        .preferred_address()
                        .map(|addr| (addr.to_string(), http_port))
                } else {
                    None
                };
                (
                    s.api_client(),
                    s.server_url.clone(),
                    weak.upgrade()
                        .map(|a| a.get_pairing_server_url().trim().to_string())
                        .unwrap_or_else(|| s.pairing_server_url.clone()),
                    s.server_advertised_endpoints.clone(),
                    ts_pair,
                    s.locale,
                )
            };
            if let Some(app) = weak.upgrade() {
                let mut s = state.lock().unwrap();
                s.pairing_server_url = advertised_url.clone();
                if let Some(ref prefs) = s.prefs_path {
                    let _ = i18n::save_pairing_server_url(prefs, &advertised_url);
                }
                sync_approval_handoff_ui(&app, &s);
                sync_pairing_warning_ui(&app, &s);
            }

            let Some(client) = client_opt else {
                if let Some(app) = weak.upgrade() {
                    let mut s = state.lock().unwrap();
                    s.active_qr_uri = None;
                    app.set_show_qr(false);
                    set_pairing(&app, &mut s, PairingState::NotConnected);
                }
                return;
            };

            let (qr_server_url, qr_endpoints) = match pairing::resolve_pairing_qr_endpoints(
                &advertised_url,
                &desktop_url,
                &server_eps,
                local_ts.as_ref().map(|(a, p)| (a.as_str(), *p)),
                locale,
            ) {
                Ok(pair) => pair,
                Err(url_err) => {
                    if let Some(app) = weak.upgrade() {
                        let mut s = state.lock().unwrap();
                        s.active_qr_uri = None;
                        app.set_show_qr(false);
                        let p_state = match url_err {
                            pairing::UrlValidationError::LoopbackNotReachable(_) => {
                                PairingState::LoopbackQrBlocked
                            }
                            pairing::UrlValidationError::UnsupportedTls(_) => {
                                PairingState::UnsupportedTls
                            }
                            other => PairingState::QrError(other.message().to_string()),
                        };
                        set_pairing(&app, &mut s, p_state);
                        sync_pairing_warning_ui(&app, &s);
                    }
                    return;
                }
            };

            let state = state.clone();
            let weak = weak.clone();
            let rt = state.lock().unwrap().runtime.clone();
            rt.spawn(async move {
                let res = client.create_pairing_session().await;
                let pending = client.pending_pairing_requests().await.unwrap_or_default();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut s = state.lock().unwrap();
                    match res {
                        Ok(session) => {
                            let payload = PairingPayload {
                                version: 2,
                                server_url: qr_server_url,
                                pairing_id: session.pairing_id.clone(),
                                pairing_code: session.pairing_code.clone(),
                                expires_at: session.expires_at.clone(),
                                endpoints: qr_endpoints,
                            };
                            let scale_factor = app.window().scale_factor();
                            let qr_res =
                                pairing::build_pairing_qr_uri(&payload).and_then(|qr_uri| {
                                    let rendered =
                                        render_qr_image_for_scale(&qr_uri, scale_factor)?;
                                    Ok((qr_uri, rendered))
                                });
                            match qr_res {
                                Ok((qr_uri, rendered)) => {
                                    s.active_qr_uri = Some(qr_uri);
                                    s.rendered_qr_scale = scale_factor;
                                    app.set_qr_image(rendered.image);
                                    app.set_qr_size(rendered.logical_size);
                                    app.set_show_qr(true);
                                    set_pairing(
                                        &app,
                                        &mut s,
                                        PairingState::Active {
                                            code: session.pairing_code,
                                            expires_at: session.expires_at,
                                        },
                                    );
                                }
                                Err(e) => {
                                    s.active_qr_uri = None;
                                    app.set_show_qr(false);
                                    set_pairing(&app, &mut s, PairingState::QrError(e));
                                }
                            }
                        }
                        Err(e) => {
                            s.active_qr_uri = None;
                            app.set_show_qr(false);
                            set_pairing(&app, &mut s, PairingState::PairingError(e.to_string()));
                        }
                    }
                    s.pending_requests = pending;
                    sync_devices_models(&app, &s);
                    sync_subtitles(&app, &s);
                });
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_list_devices(move || {
            refresh_devices_async(state.clone(), weak.clone());
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_approve_pairing(move |req_id| {
            let client_opt = {
                let mut s = state.lock().unwrap();
                s.approval_handoff.clear();
                s.api_client()
            };
            if let Some(app) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_approval_handoff_ui(&app, &s);
            }
            let Some(client) = client_opt else {
                return;
            };
            let id = req_id.to_string();
            let state = state.clone();
            let weak = weak.clone();
            let rt = state.lock().unwrap().runtime.clone();
            rt.spawn(async move {
                let res = client
                    .approve_pairing_request(&id)
                    .await
                    .map_err(|e| e.to_string());
                let state_ui = state.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut s = state_ui.lock().unwrap();
                    let locale = s.locale;
                    let p_state = s.approval_handoff.handle_result(res, locale, Utc::now());
                    set_pairing(&app, &mut s, p_state);
                    sync_approval_handoff_ui(&app, &s);
                });
                refresh_devices_async(state, weak);
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_reject_pairing(move |req_id| {
            let client_opt = {
                let mut s = state.lock().unwrap();
                s.approval_handoff.clear();
                s.api_client()
            };
            if let Some(app) = weak.upgrade() {
                let s = state.lock().unwrap();
                sync_approval_handoff_ui(&app, &s);
            }
            let Some(client) = client_opt else {
                return;
            };
            let id = req_id.to_string();
            let state = state.clone();
            let weak = weak.clone();
            let rt = state.lock().unwrap().runtime.clone();
            rt.spawn(async move {
                if let Err(err) = client.reject_pairing_request(&id).await {
                    let msg = err.to_string();
                    let state_ui = state.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let mut s = state_ui.lock().unwrap();
                        set_pairing(&app, &mut s, PairingState::PairingError(msg));
                    });
                }
                refresh_devices_async(state, weak);
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_revoke_device(move |dev_id| {
            let client_opt = state.lock().unwrap().api_client();
            let Some(client) = client_opt else {
                return;
            };
            let id = dev_id.to_string();
            let state = state.clone();
            let weak = weak.clone();
            let rt = state.lock().unwrap().runtime.clone();
            rt.spawn(async move {
                if let Err(err) = client.revoke_device(&id).await {
                    let msg = err.to_string();
                    let state_ui = state.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let mut s = state_ui.lock().unwrap();
                        set_pairing(&app, &mut s, PairingState::ServerError(msg));
                    });
                }
                refresh_devices_async(state, weak);
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_rename_device(move |dev_id, new_name| {
            let client_opt = state.lock().unwrap().api_client();
            let Some(client) = client_opt else {
                return;
            };
            let id = dev_id.to_string();
            let name = new_name.trim().to_string();
            if name.is_empty() {
                return;
            }
            let state = state.clone();
            let weak = weak.clone();
            let rt = state.lock().unwrap().runtime.clone();
            rt.spawn(async move {
                if let Err(err) = client.rename_device(&id, &name).await {
                    let msg = err.to_string();
                    let state_ui = state.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let mut s = state_ui.lock().unwrap();
                        set_pairing(&app, &mut s, PairingState::ServerError(msg));
                    });
                }
                refresh_devices_async(state, weak);
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_delete_revoked_device(move |dev_id| {
            let (client_opt, rt, is_revoked, locale) = {
                let s = state.lock().unwrap();
                let id_str = dev_id.to_string();
                let revoked = s
                    .devices
                    .iter()
                    .find(|d| d.id == id_str)
                    .map(|d| d.revoked_at.is_some())
                    .unwrap_or(false);
                (s.api_client(), s.runtime.clone(), revoked, s.locale)
            };
            if !is_revoked {
                if let Some(app_now) = weak.upgrade() {
                    let msg = match locale {
                        i18n::Locale::Ru => "Нельзя удалить активное устройство",
                        i18n::Locale::En => "Cannot delete an active device",
                    };
                    app_now.set_devices_error(msg.into());
                }
                return;
            }
            let Some(client) = client_opt else {
                return;
            };
            if let Some(app_now) = weak.upgrade() {
                app_now.set_devices_busy(true);
                app_now.set_devices_error("".into());
            }
            let id = dev_id.to_string();
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                match client.delete_revoked_device(&id).await {
                    Ok(_) => {
                        let _ = weak_bg.upgrade_in_event_loop(|app| {
                            app.set_devices_busy(false);
                            app.set_devices_error("".into());
                        });
                        refresh_devices_async(state_bg, weak_bg);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            app.set_devices_busy(false);
                            app.set_devices_error(msg.into());
                        });
                    }
                }
            });
        });
    }

    {
        let state = state.clone();
        let weak = weak.clone();
        app.on_delete_all_revoked_devices(move || {
            let (client_opt, rt, revoked_count) = {
                let s = state.lock().unwrap();
                let cnt = s.devices.iter().filter(|d| d.revoked_at.is_some()).count();
                (s.api_client(), s.runtime.clone(), cnt)
            };
            if revoked_count == 0 {
                return;
            }
            let Some(client) = client_opt else {
                return;
            };
            if let Some(app_now) = weak.upgrade() {
                app_now.set_devices_busy(true);
                app_now.set_devices_error("".into());
            }
            let state_bg = state.clone();
            let weak_bg = weak.clone();
            rt.spawn(async move {
                match client.delete_all_revoked_devices().await {
                    Ok(_) => {
                        let _ = weak_bg.upgrade_in_event_loop(|app| {
                            app.set_devices_busy(false);
                            app.set_devices_error("".into());
                        });
                        refresh_devices_async(state_bg, weak_bg);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let _ = weak_bg.upgrade_in_event_loop(move |app| {
                            app.set_devices_busy(false);
                            app.set_devices_error(msg.into());
                        });
                    }
                }
            });
        });
    }

    // ---- Lightweight Playback Progress Timer (only updates while playing) ----
    let progress_timer = slint::Timer::default();
    {
        let state = state.clone();
        let weak = weak.clone();
        progress_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(250),
            move || {
                let (player_opt, dur_ms) = {
                    let mut s = state.lock().unwrap();
                    if !s.playing || s.paused || s.is_seeking_drag {
                        return;
                    }
                    if s.pending_seek_until
                        .is_some_and(|until| Instant::now() < until)
                    {
                        return;
                    }
                    s.pending_seek_until = None;
                    (s.player.clone(), s.effective_duration_ms())
                };
                if let Some(player) = player_opt {
                    let pos_ms = player.get_pos().as_millis() as i64;
                    let finished = player.empty();
                    if finished {
                        advance_queue(state.clone(), weak.clone());
                    } else if let Some(app) = weak.upgrade() {
                        let ratio = if dur_ms > 0 {
                            (pos_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        app.set_progress(ratio);
                        app.set_position_label(format_duration(pos_ms).into());
                    }
                }
            },
        );
    }

    // ---- Ephemeral Pairing v2.1 Delivery Capability Countdown & Auto-Clear Timer ----
    let approval_timer = slint::Timer::default();
    {
        let state = state.clone();
        let weak = weak.clone();
        approval_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                let current_scale = app.window().scale_factor();
                let (changed, active_now, qr_resync, should_poll_devices, should_poll_os) = {
                    let mut s = state.lock().unwrap();
                    let qr_resync = if app.get_show_qr()
                        && (current_scale - s.rendered_qr_scale).abs() > 0.01
                    {
                        s.active_qr_uri.clone()
                    } else {
                        None
                    };
                    let poll_devices = if s.connected && app.get_active_tab() == 5 {
                        s.devices_poll_ticks = s.devices_poll_ticks.wrapping_add(1);
                        s.devices_poll_ticks % 3 == 0
                    } else {
                        s.devices_poll_ticks = 0;
                        false
                    };
                    s.theme_ui.os_poll_ticks = s.theme_ui.os_poll_ticks.wrapping_add(1);
                    let should_poll_os = !s.verify_mode
                        && s.theme_ui.os_poll_ticks % 2 == 0
                        && (s.theme_ui.editor.prefs.appearance_mode == AppearanceMode::System
                            || s.theme_ui.editor.prefs.reduced_motion_override.is_none());
                    let had_active = s.approval_handoff.active.is_some();
                    if !had_active && qr_resync.is_none() && !poll_devices && !should_poll_os {
                        return;
                    }
                    let transitioned_expired = if had_active {
                        s.approval_handoff.tick(Utc::now())
                    } else {
                        false
                    };
                    (
                        transitioned_expired,
                        s.approval_handoff.active.is_some(),
                        qr_resync,
                        poll_devices,
                        should_poll_os,
                    )
                };
                if should_poll_os {
                    let mut s = state.lock().unwrap();
                    let next_dark =
                        if s.theme_ui.editor.prefs.appearance_mode == AppearanceMode::System {
                            detect_os_prefers_dark()
                        } else {
                            s.theme_ui.os_prefers_dark
                        };
                    let next_rm = if s.theme_ui.editor.prefs.reduced_motion_override.is_none() {
                        detect_os_reduced_motion()
                    } else {
                        s.theme_ui.os_reduced_motion
                    };
                    if next_dark != s.theme_ui.os_prefers_dark
                        || next_rm != s.theme_ui.os_reduced_motion
                    {
                        s.theme_ui.os_prefers_dark = next_dark;
                        s.theme_ui.os_reduced_motion = next_rm;
                        if s.theme_ui.editor.prefs.appearance_mode == AppearanceMode::System
                            && !s.theme_ui.editor.dirty
                        {
                            let effective = s.theme_ui.editor.effective_theme(next_dark);
                            s.theme_ui.editor.prefs.active = effective.clone();
                            s.theme_ui.editor.preview = effective;
                        }
                        sync_theme_ui(&app, &s, true, true);
                    }
                }
                if should_poll_devices {
                    refresh_devices_async(state.clone(), weak.clone());
                }
                if let Some(uri) = qr_resync {
                    if let Ok(rendered) = render_qr_image_for_scale(&uri, current_scale) {
                        let mut s = state.lock().unwrap();
                        s.rendered_qr_scale = current_scale;
                        app.set_qr_image(rendered.image);
                        app.set_qr_size(rendered.logical_size);
                    }
                }
                if changed || active_now {
                    let mut s = state.lock().unwrap();
                    if changed {
                        set_pairing(&app, &mut s, PairingState::ApprovalExpired);
                    }
                    sync_approval_handoff_ui(&app, &s);
                }
            },
        );
    }

    // Optional automated visual verification mode:
    // Run with `--verify-screenshots <dir>` to capture real rendered UI snapshots at multiple resolutions.
    if let Some(pos) = args.iter().position(|a| a == "--verify-screenshots") {
        let out_dir = args
            .get(pos + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("docs/screenshots"));
        let auto_connect = args.iter().any(|a| a == "--auto-connect");
        let res = run_visual_verification(
            &app,
            state.clone(),
            out_dir,
            auto_connect,
            &renderer_policy,
            unexpected_opengl.clone(),
        );
        {
            let mut s = state.lock().unwrap();
            s.ws_sync.stop();
            s.audio_file_cache.clear_all();
            s.art_file_cache.clear_all();
            s.approval_handoff.clear();
        }
        let _ = std::fs::remove_dir_all(&art_cache_dir);
        res?;
        return Ok(());
    }

    let renderer_check_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let renderer_check_timer = slint::Timer::default();
    {
        let policy_chk = renderer_policy.clone();
        let unexpected_chk = unexpected_opengl.clone();
        let err_slot = renderer_check_error.clone();
        renderer_check_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(150),
            move || {
                if let Err(err) =
                    renderer::verify_post_show_graphics_backend(&policy_chk, &unexpected_chk)
                {
                    *err_slot.lock().unwrap() = Some(err);
                    let _ = slint::quit_event_loop();
                }
            },
        );
    }

    let chrome_install_timer = slint::Timer::default();
    {
        let weak_chrome = weak.clone();
        chrome_install_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(20),
            move || {
                if let Some(app_now) = weak_chrome.upgrade() {
                    let is_light = app_now.global::<HarmoniaTheme>().get_is_light();
                    window_chrome::install(&app_now, is_light);
                }
            },
        );
    }

    let startup_connect_timer = slint::Timer::default();
    if !cfg!(feature = "lite") && has_auto_reconnect_creds {
        let weak_start = weak.clone();
        startup_connect_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(25),
            move || {
                if let Some(app) = weak_start.upgrade() {
                    app.invoke_connect();
                }
            },
        );
    }

    let run_res = app.run();
    {
        let mut s = state.lock().unwrap();
        s.ws_sync.stop();
        if let Some(cancel) = s.active_stream_cancel.take() {
            cancel.cancel();
        }
        if let Some(p) = s.player.take() {
            p.stop();
        }
        if let Ok(mut guard) = s.audio_sink.lock() {
            *guard = None;
        }
        s.audio_file_cache.clear_all();
        s.approval_handoff.clear();
    }
    #[cfg(feature = "embedded-server")]
    if let Ok(Some(srv)) = embedded_server {
        let rt = state.lock().unwrap().runtime.clone();
        srv.shutdown(&rt);
    }
    run_res?;
    if let Some(err) = renderer_check_error.lock().unwrap().take() {
        return Err(err.into());
    }
    Ok(())
}

fn run_visual_verification(
    app: &App,
    state: Arc<Mutex<SharedState>>,
    out_dir: PathBuf,
    auto_connect: bool,
    renderer_policy: &renderer::RendererPolicy,
    unexpected_opengl: Arc<std::sync::atomic::AtomicBool>,
) -> Result<(), Box<dyn std::error::Error>> {
    app.show()?;
    window_chrome::install(app, app.global::<HarmoniaTheme>().get_is_light());

    let _ = std::fs::create_dir_all(&out_dir);
    let weak = app.as_weak();
    let out_clone = out_dir.clone();
    let state_clone = state.clone();
    let test_live_switch = std::env::var("HARMONIA_VERIFY_LIVE_SWITCH").as_deref() == Ok("1");
    let verify_poc = std::env::var("HARMONIA_VERIFY_POC").as_deref() == Ok("1");
    let verify_highres = std::env::var("HARMONIA_VERIFY_HIGHRES").as_deref() == Ok("1");
    let saved_verify_token: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let prefix = std::env::var("HARMONIA_VERIFY_PREFIX").unwrap_or_else(|_| "v4".to_string());
    let policy_verify = renderer_policy.clone();
    let renderer_verify_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let err_slot_v = renderer_verify_err.clone();

    let capture_step = Arc::new(Mutex::new(0usize));
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(450),
        move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let mut step = capture_step.lock().unwrap();
            let current = *step;
            *step += 1;

            match current {
                0 => {
                    if let Err(err) =
                        renderer::verify_post_show_graphics_backend(&policy_verify, &unexpected_opengl)
                    {
                        *err_slot_v.lock().unwrap() = Some(err);
                        let _ = slint::quit_event_loop();
                        return;
                    }
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(1366.0, 768.0)));
                    if auto_connect {
                        app.invoke_connect();
                    }
                }
                1 | 2 | 3 => {
                    // Allow async connection, library scan fetch, and artwork download to settle
                }
                4 => {
                    // 1. Home page (1366x768)
                    app.set_active_tab(0);
                    app.set_hover_album_index(-1);
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_01_home_1366x768.png")),
                    );
                    app.set_active_tab(2);
                    app.set_hover_album_index(0);
                }
                5 => {
                    // 2. Albums grid with hover state (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_02_albums_grid_1366x768.png")),
                    );
                    app.set_hover_album_index(-1);
                    let first_album = state_clone
                        .lock()
                        .unwrap()
                        .albums
                        .first()
                        .map(|a| a.id.to_string());
                    if let Some(aid) = first_album {
                        app.invoke_select_album(aid.into());
                    }
                }
                6 => {
                    // Wait 1 tick for album tracks fetch
                }
                7 => {
                    // 3. Album Detail view (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_03_album_detail_1366x768.png")),
                    );
                    app.invoke_back_to_albums();
                    app.set_active_tab(3);
                }
                8 => {
                    // 4. Artists grid (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_04_artists_grid_1366x768.png")),
                    );
                    let first_artist = state_clone
                        .lock()
                        .unwrap()
                        .artists
                        .first()
                        .map(|a| a.id.to_string());
                    if let Some(aid) = first_artist {
                        app.invoke_select_artist(aid.into());
                    }
                }
                9 => {
                    // Wait 1 tick for artist detail albums/tracks
                }
                10 => {
                    // 5. Artist Detail view (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_05_artist_detail_1366x768.png")),
                    );
                    app.invoke_back_to_artists();
                    app.set_active_tab(4);
                    let first_track = state_clone
                        .lock()
                        .unwrap()
                        .tracks
                        .first()
                        .map(|t| t.id.to_string());
                    if let Some(tid) = first_track {
                        app.invoke_play_track(tid.into());
                    }
                }
                11 | 12 => {
                    // Allow audio download & playback progress to advance
                }
                13 => {
                    // 6. Tracks Table + Active Playback Bottom Bar (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_06_tracks_playback_1366x768.png")),
                    );
                    // Open Context Menu over first track
                    let tid = state_clone
                        .lock()
                        .unwrap()
                        .tracks
                        .first()
                        .map(|t| t.id.to_string())
                        .unwrap_or_default();
                    if !tid.is_empty() {
                        app.set_context_target_kind("track".into());
                        app.set_context_target_id(tid.clone().into());
                        app.invoke_prepare_context("track".into(), tid.into());
                        app.set_context_menu_x(820.0);
                        app.set_context_menu_y(310.0);
                        app.set_context_menu_open(true);
                    }
                }
                14 => {
                    // 7. Context Menu Overlay (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_07_context_menu_1366x768.png")),
                    );
                    app.set_context_menu_open(false);
                    app.set_queue_open(true);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(1600.0, 900.0)));
                }
                15 => {
                    // 8. Spacious Layout + Docked Queue Drawer (1600x900)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_08_queue_1600x900.png")),
                    );
                    app.set_queue_open(false);
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(1366.0, 768.0)));
                    let query = state_clone
                        .lock()
                        .unwrap()
                        .tracks
                        .first()
                        .map(|t| t.title.chars().take(6).collect::<String>())
                        .unwrap_or_else(|| "Noctur".to_string());
                    app.set_search_query(query.into());
                    app.set_active_tab(1);
                    app.invoke_search();
                }
                16 => {
                    // Wait 1 tick for search API response
                }
                17 => {
                    // 9. Search Results Hierarchy (Top Result + Songs + Albums + Artists)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_09_search_results_1366x768.png")),
                    );
                    app.set_search_query("__harmonia_empty_probe__".into());
                    app.invoke_search();
                }
                18 => {
                    // Wait 1 tick for empty search result
                }
                19 => {
                    // 10. Search Empty State (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_10_search_empty_1366x768.png")),
                    );
                    app.set_search_query("".into());
                    app.invoke_search();
                    app.set_active_tab(5);
                    if state_clone.lock().unwrap().connected {
                        app.invoke_list_devices();
                        app.invoke_start_pairing();
                    }
                }
                20 => {
                    // Wait 1 tick for pairing session & QR SVG
                    if std::env::var("HARMONIA_VERIFY_PAIRING_DEMO").as_deref() == Ok("1") {
                        let mut s = state_clone.lock().unwrap();
                        s.server_url = "http://127.0.0.1:8083".into();
                        s.pairing_server_url = String::new();
                        let demo_approval = harmonia_shared::PairingApproval {
                            device_id: "pixel-9-pro-android".into(),
                            status: "approved".into(),
                            delivery_capability:
                                "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90"
                                    .into(),
                            delivery_expires_at: (Utc::now() + chrono::Duration::seconds(95))
                                .to_rfc3339(),
                        };
                        let loc = s.locale;
                        let p_state =
                            s.approval_handoff
                                .handle_result(Ok(demo_approval), loc, Utc::now());
                        set_pairing(&app, &mut s, p_state);
                        sync_pairing_warning_ui(&app, &s);
                        sync_approval_handoff_ui(&app, &s);
                    }
                }
                21 => {
                    // 11. Devices & Pairing QR (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_11_devices_qr_1366x768.png")),
                    );
                    app.set_active_tab(6);
                }
                22 => {
                    // 12. Settings (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_12_settings_1366x768.png")),
                    );
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(1280.0, 720.0)));
                }
                23 => {
                    // 13. Settings Compact (1280x720)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_13_settings_compact_1280x720.png")),
                    );
                    app.set_active_tab(4);
                    app.set_queue_open(true);
                }
                24 => {
                    // 14. Tracks + Open Queue Compact (1280x720)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_14_tracks_queue_1280x720.png")),
                    );
                    app.set_queue_open(false);
                    app.set_active_tab(0);
                }
                25 => {
                    // 15. Home + Recently Played Populated Compact (1280x720)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_15_home_compact_1280x720.png")),
                    );
                    app.invoke_stop_playback();
                    app.window()
                        .set_size(WindowSize::Logical(LogicalSize::new(1366.0, 768.0)));
                    app.set_active_tab(6);
                    if auto_connect {
                        *saved_verify_token.lock().unwrap() =
                            Some(app.get_api_token().to_string());
                        app.set_api_token("__invalid_verify_token__".into());
                        app.invoke_connect();
                    }
                }
                26 | 27 => {
                    // Allow auth error against isolated server to settle
                }
                28 => {
                    // 16. Connection / Auth Error State in Settings (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_16_error_state_1366x768.png")),
                    );
                    app.set_connect_dialog_open(true);
                }
                29 => {
                    // 17. Modal GlassDialog Overlay (1366x768)
                    save_window_snapshot(
                        &app,
                        &out_clone.join(format!("{prefix}_17_connect_dialog_1366x768.png")),
                    );
                    app.set_connect_dialog_open(false);
                    if std::env::var("HARMONIA_VERIFY_SHUFFLE_REPEAT").as_deref() == Ok("1") {
                        app.set_active_tab(4);
                        if !app.get_shuffle_enabled() {
                            app.invoke_shuffle_toggled();
                        }
                        if app.get_repeat_mode() != "track" {
                            // Cycle from whatever initial state until "track"
                            for _ in 0..3 {
                                if app.get_repeat_mode() == "track" {
                                    break;
                                }
                                app.invoke_repeat_toggled();
                            }
                        }
                        let first_album = state_clone
                            .lock()
                            .unwrap()
                            .albums
                            .first()
                            .map(|a| a.id.to_string());
                        if let Some(aid) = first_album {
                            app.invoke_play_album(aid.into());
                        }
                    } else if test_live_switch {
                        app.invoke_set_locale("en".into());
                        if std::env::var("HARMONIA_VERIFY_PAIRING_DEMO").as_deref() == Ok("1") {
                            app.set_active_tab(5);
                        }
                    } else if verify_poc {
                        app.set_active_tab(8);
                        app.set_poc_modal_open(false);
                        app.set_poc_blur_enabled(true);
                    } else if verify_highres {
                        if let Some(tok) = saved_verify_token.lock().unwrap().take() {
                            app.set_api_token(tok.into());
                            if auto_connect {
                                app.invoke_connect();
                            }
                        }
                        app.set_active_tab(2);
                        app.window()
                            .set_size(WindowSize::Logical(LogicalSize::new(1920.0, 1080.0)));
                    } else {
                        let _ = slint::quit_event_loop();
                    }
                }
                30 => {
                    if std::env::var("HARMONIA_VERIFY_SHUFFLE_REPEAT").as_deref() == Ok("1") {
                        // Allow album tracks load & WAV playback to settle
                    } else if verify_poc {
                        save_window_snapshot(
                            &app,
                            &out_clone.join(format!("{prefix}_poc_01_stage_1366x768.png")),
                        );
                        app.set_poc_modal_open(true);
                    } else if verify_highres {
                        save_window_snapshot(
                            &app,
                            &out_clone.join(format!("{prefix}_22_albums_1920x1080.png")),
                        );
                        app.set_active_tab(0);
                        app.window()
                            .set_size(WindowSize::Logical(LogicalSize::new(2560.0, 1440.0)));
                    } else if std::env::var("HARMONIA_VERIFY_PAIRING_DEMO").as_deref() != Ok("1") {
                        save_window_snapshot(
                            &app,
                            &out_clone.join(format!("{prefix}_18_live_switch_en_1366x768.png")),
                        );
                        let _ = slint::quit_event_loop();
                    }
                }
                31 => {
                    if std::env::var("HARMONIA_VERIFY_SHUFFLE_REPEAT").as_deref() == Ok("1") {
                        save_window_snapshot(
                            &app,
                            &out_clone
                                .join(format!("{prefix}_20_shuffle_repeat_track_1366x768.png")),
                        );
                        let track_before = app.get_current_track_id().to_string();
                        app.invoke_next_track();
                        let track_after_repeat_one = app.get_current_track_id().to_string();
                        // Cycle Track -> Album and trigger shuffled Next
                        app.invoke_repeat_toggled();
                        app.invoke_next_track();
                        let track_after_shuffle_album = app.get_current_track_id().to_string();
                        println!(
                            "VERIFY_SHUFFLE_REPEAT step31 shuffle={} repeat_now={} track_before={} after_repeat_track={} after_shuffle_album={}",
                            app.get_shuffle_enabled(),
                            app.get_repeat_mode(),
                            track_before,
                            track_after_repeat_one,
                            track_after_shuffle_album
                        );
                    } else if verify_poc {
                        save_window_snapshot(
                            &app,
                            &out_clone.join(format!("{prefix}_poc_02_modal_1366x768.png")),
                        );
                        app.set_poc_modal_open(false);
                        app.set_poc_blur_enabled(false);
                    } else if verify_highres {
                        save_window_snapshot(
                            &app,
                            &out_clone.join(format!("{prefix}_23_home_2560x1440.png")),
                        );
                        app.set_active_tab(2);
                        app.window()
                            .set_size(WindowSize::Logical(LogicalSize::new(3840.0, 2160.0)));
                    } else {
                        // 19. Instant Runtime Switch to English on Devices & Pairing (settled fade-in)
                        save_window_snapshot(
                            &app,
                            &out_clone.join(format!("{prefix}_19_devices_en_1366x768.png")),
                        );
                        let _ = slint::quit_event_loop();
                    }
                }
                32 => {
                    if std::env::var("HARMONIA_VERIFY_SHUFFLE_REPEAT").as_deref() == Ok("1") {
                        // Allow next shuffled track audio buffer to settle
                    } else if verify_poc {
                        save_window_snapshot(
                            &app,
                            &out_clone.join(format!("{prefix}_poc_03_noblur_1366x768.png")),
                        );
                        let _ = slint::quit_event_loop();
                    } else if verify_highres {
                        save_window_snapshot(
                            &app,
                            &out_clone.join(format!("{prefix}_24_albums_3840x2160.png")),
                        );
                        app.window()
                            .set_size(WindowSize::Logical(LogicalSize::new(1366.0, 768.0)));
                        app.set_active_tab(7);
                    } else {
                        let _ = slint::quit_event_loop();
                    }
                }
                33 => {
                    if std::env::var("HARMONIA_VERIFY_SHUFFLE_REPEAT").as_deref() == Ok("1") {
                        save_window_snapshot(
                            &app,
                            &out_clone
                                .join(format!("{prefix}_21_shuffle_repeat_album_1366x768.png")),
                        );
                        let (playing, qlen, shuffle_flag, rep_mode, cur_idx) = {
                            let s = state_clone.lock().unwrap();
                            (
                                s.playing,
                                s.queue.len(),
                                s.shuffle,
                                repeat_mode_label(s.repeat_mode),
                                s.queue_index,
                            )
                        };
                        println!(
                            "VERIFY_SHUFFLE_REPEAT_DONE playing={playing} queue_len={qlen} shuffle={shuffle_flag} repeat={rep_mode} queue_index={cur_idx:?}"
                        );
                    } else if verify_highres {
                        save_window_snapshot(
                            &app,
                            &out_clone.join(format!("{prefix}_25_playlists_1366x768.png")),
                        );
                    }
                    let _ = slint::quit_event_loop();
                }
                _ => {
                    let _ = slint::quit_event_loop();
                }
            }
        },
    );

    slint::run_event_loop()?;
    if let Some(err) = renderer_verify_err.lock().unwrap().take() {
        return Err(err.into());
    }
    Ok(())
}

fn save_window_snapshot(app: &App, path: &PathBuf) {
    if let Ok(buf) = app.window().take_snapshot() {
        let w = buf.width();
        let h = buf.height();
        let bytes = buf.as_bytes();
        if let Err(e) = snapshot::write_rgba_png(path, w, h, bytes) {
            eprintln!("Failed to write snapshot {}: {}", path.display(), e);
        } else {
            println!("Saved snapshot {} ({}x{})", path.display(), w, h);
        }
    } else {
        eprintln!("take_snapshot failed for {}", path.display());
    }
}

#[cfg(feature = "lite")]
fn apply_lite_catalog_to_state(
    s: &mut SharedState,
    catalog: lite_library::LiteCatalog,
    data_dir: &std::path::Path,
) {
    s.playlist_ui.playlists = lite_library::list_playlists(&s.lite_playlists, &catalog);
    if let Some(pid_str) = s.playlist_ui.selected_playlist_id.as_deref() {
        if let Ok(pid) = harmonia_shared::Uuid::parse_str(pid_str.trim()) {
            s.playlist_ui.selected_detail =
                lite_library::resolve_playlist_detail(&s.lite_playlists, pid, &catalog);
        }
    }

    s.artist_names = catalog
        .artists
        .iter()
        .map(|a| (a.id.to_string(), a.name.clone()))
        .collect();
    s.album_titles = catalog
        .albums
        .iter()
        .map(|a| (a.id.to_string(), a.title.clone()))
        .collect();

    for album in &catalog.albums {
        let key = album.id.to_string();
        let art_path = album
            .cover_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| lite_library::find_cached_artwork(data_dir, "album", album.id));
        if let Some(path) = art_path {
            let next_ver = s
                .artwork_versions
                .get(&key)
                .copied()
                .unwrap_or(0)
                .wrapping_add(1);
            s.artwork_versions.insert(key.clone(), next_ver);
            s.artwork_paths.insert(key, path);
        }
    }

    for rec in &s.lite_playlists.playlists {
        if let Some(ref raw_path) = rec.playlist.artwork_path {
            let path = PathBuf::from(raw_path);
            if path.is_file() {
                let id_str = rec.playlist.id.to_string();
                let key = playlist_art_cache_key(&id_str);
                let next_ver = s
                    .artwork_versions
                    .get(&key)
                    .copied()
                    .unwrap_or(0)
                    .wrapping_add(1);
                s.artwork_versions.insert(key.clone(), next_ver);
                s.artwork_paths.insert(key, path);
            }
        }
    }

    if let Some(dir) = catalog
        .music_dir
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        s.lib_ui.library_indexed_dir = dir.to_string();
        if s.lib_ui.library_selected_dir.trim().is_empty() {
            s.lib_ui.library_selected_dir = dir.to_string();
        }
        s.lib_ui.library_folder_pending_scan = false;
        s.lib_ui.library_folder_dirty = false;
        s.lib_ui.library_folder_error.clear();
    }

    s.albums = catalog.albums;
    s.artists = catalog.artists;
    s.tracks = catalog.tracks;
    s.library_counts = if !s.tracks.is_empty() || !s.albums.is_empty() {
        Some(make_library_counts(
            None,
            s.albums.len(),
            s.tracks.len(),
            s.artists.len(),
        ))
    } else {
        None
    };
    sync_summary(s);
}

#[cfg(feature = "lite")]
fn run_lite_scan_async(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    folder_override: Option<PathBuf>,
) {
    let (folder, data_dir, prev_tracks, rt) = {
        let mut s = state.lock().unwrap();
        if s.lib_ui.scan_status.active {
            return;
        }
        let raw_dir = folder_override
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| {
                if !s.lib_ui.library_selected_dir.trim().is_empty() {
                    s.lib_ui.library_selected_dir.clone()
                } else {
                    s.lib_ui.library_indexed_dir.clone()
                }
            });
        let trimmed = raw_dir.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        s.lib_ui.scan_status.active = true;
        s.lib_ui.scan_status.stage = "scanning".to_string();
        s.lib_ui.scan_status.cancel_requested = false;
        s.lib_ui.scan_status.message = None;
        if let Some(app_now) = weak.upgrade() {
            app_now.set_is_loading(true);
            sync_scan_progress_ui(&app_now, &s);
        }
        (
            PathBuf::from(trimmed),
            s.lite_data_dir.clone(),
            s.tracks.clone(),
            s.runtime.clone(),
        )
    };

    rt.spawn(async move {
        let folder_bg = folder.clone();
        let data_dir_bg = data_dir.clone();
        let scan_res = tokio::task::spawn_blocking(move || {
            let res = lite_library::scan_music_folder(&folder_bg, &data_dir_bg, &prev_tracks);
            let catalog = res.into_catalog(&folder_bg);
            let save_err = lite_library::save_catalog(&data_dir_bg, &catalog).err();
            (catalog, save_err)
        })
        .await;

        let _ = weak.upgrade_in_event_loop(move |app| {
            let mut s = state.lock().unwrap();
            s.lib_ui.scan_status.active = false;
            s.lib_ui.scan_poll_active = false;
            match scan_res {
                Ok((catalog, save_err)) => {
                    apply_lite_catalog_to_state(&mut s, catalog, &data_dir);
                    if let Some(err) = save_err {
                        s.lib_ui.scan_status.stage = "error".to_string();
                        s.lib_ui.scan_status.message = Some(err);
                    } else {
                        s.lib_ui.scan_status.stage = "idle".to_string();
                    }
                }
                Err(e) => {
                    s.lib_ui.scan_status.stage = "error".to_string();
                    s.lib_ui.scan_status.message = Some(e.to_string());
                }
            }
            app.set_is_loading(false);
            app.set_library_summary(s.library_summary.clone().into());
            sync_all_models(&app, state.clone(), &s);
            sync_subtitles(&app, &s);
            sync_library_folder_ui(&app, &s);
            sync_scan_progress_ui(&app, &s);
        });
    });
}

fn refresh_library_async(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    trigger_scan: bool,
) {
    #[cfg(feature = "lite")]
    {
        let _ = trigger_scan;
        run_lite_scan_async(state, weak, None);
        return;
    }
    let client_opt = state.lock().unwrap().api_client();
    let Some(client) = client_opt else {
        return;
    };

    if let Some(app) = weak.upgrade() {
        app.set_is_loading(true);
    }

    let rt = state.lock().unwrap().runtime.clone();
    rt.spawn(async move {
        if trigger_scan {
            let _ = client.scan().await;
        }
        let lib_res = client.library().await;
        let folder_res = client.library_folder().await;
        let albums = client.albums().await.unwrap_or_default();
        let artists = client.artists().await.unwrap_or_default();
        let tracks = client.tracks().await.unwrap_or_default();
        let playlists = client.playlists().await.unwrap_or_default();
        let selected_playlist_uuid = {
            let s = state.lock().unwrap();
            s.playlist_ui
                .selected_playlist_id
                .as_deref()
                .and_then(|id| harmonia_shared::Uuid::parse_str(id).ok())
        };
        let selected_detail = if let Some(pid) = selected_playlist_uuid {
            client.playlist_detail(pid).await.ok()
        } else {
            None
        };
        let devices = client.devices().await.unwrap_or_default();
        let pending = client.pending_pairing_requests().await.unwrap_or_default();

        let counts = make_library_counts(
            lib_res
                .ok()
                .map(|info| (info.counts.albums, info.counts.tracks, info.counts.artists)),
            albums.len(),
            tracks.len(),
            artists.len(),
        );

        let (base_url, token, art_dir, http_client) = {
            let mut s = state.lock().unwrap();
            s.artist_names = artists
                .iter()
                .map(|a| (a.id.to_string(), a.name.clone()))
                .collect();
            s.album_titles = albums
                .iter()
                .map(|a| (a.id.to_string(), a.title.clone()))
                .collect();
            s.albums = albums.clone();
            s.artists = artists;
            s.tracks = tracks;
            s.playlist_ui.playlists = playlists.clone();
            invalidate_stale_playlist_artwork_cache(&mut s, &playlists);
            if let Some(detail) = selected_detail {
                apply_playlist_detail_update(&mut s, detail);
            } else if let Some(ref sel_id) = s.playlist_ui.selected_playlist_id {
                if !playlists.iter().any(|p| p.id.to_string() == *sel_id) {
                    s.playlist_ui.selected_playlist_id = None;
                    s.playlist_ui.selected_detail = None;
                }
            }
            if !s.last_search_query.trim().is_empty() {
                let q = s.last_search_query.clone();
                let offline = s.search_offline_fallback;
                let resp = search_catalog(&s.artists, &s.albums, &s.tracks, &q);
                s.apply_search_response(q, resp, offline);
            } else {
                s.clear_search();
            }
            s.devices = devices;
            s.pending_requests = pending;
            s.library_counts = Some(counts);
            if let Ok(cfg) = folder_res {
                s.lib_ui.apply_server_folder_config(&cfg);
                if !s.lib_ui.library_folder_dirty {
                    if let Some(ref prefs) = s.prefs_path {
                        let _ = i18n::save_library_folder_path(prefs, &cfg.selected_dir);
                    }
                }
            }
            sync_summary(&mut s);
            (
                s.server_url.clone(),
                s.token.clone(),
                s.art_cache_dir.clone(),
                s.http_client.clone(),
            )
        };

        let state_ui = state.clone();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let s = state_ui.lock().unwrap();
            sync_all_models(&app, state_ui.clone(), &s);
            sync_subtitles(&app, &s);
            sync_library_folder_ui(&app, &s);
            app.set_is_loading(false);
        });

        fetch_missing_artworks(
            state.clone(),
            weak.clone(),
            &http_client,
            &base_url,
            &token,
            albums,
            art_dir.clone(),
        )
        .await;
        fetch_missing_playlist_artworks(
            state,
            weak,
            &http_client,
            &base_url,
            &token,
            playlists,
            art_dir,
        )
        .await;
    });
}

fn refresh_devices_async(state: Arc<Mutex<SharedState>>, weak: slint::Weak<App>) {
    let client_opt = state.lock().unwrap().api_client();
    let Some(client) = client_opt else {
        return;
    };

    let rt = state.lock().unwrap().runtime.clone();
    rt.spawn(async move {
        let devices = client.devices().await;
        let pending = client.pending_pairing_requests().await.unwrap_or_default();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let mut s = state.lock().unwrap();
            if let Ok(devs) = devices {
                s.devices = devs;
            }
            s.pending_requests = pending;
            sync_devices_models(&app, &s);
            sync_subtitles(&app, &s);
        });
    });
}

async fn fetch_missing_artworks(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    http: &reqwest::Client,
    base_url: &str,
    token: &str,
    albums: Vec<Album>,
    art_dir: PathBuf,
) {
    if cfg!(feature = "lite") {
        return;
    }
    let _ = tokio::fs::create_dir_all(&art_dir).await;

    let pending: Vec<String> = {
        let mut s = state.lock().unwrap();
        albums
            .into_iter()
            .filter(|album| album.cover_path.is_some())
            .map(|album| album.id.to_string())
            .filter(|id_str| {
                !(s.artwork_paths.contains_key(id_str) && s.art_file_cache.get(id_str).is_some())
            })
            .collect()
    };
    if pending.is_empty() {
        return;
    }

    use futures_util::stream::{self, StreamExt};
    let base = base_url.trim_end_matches('/').to_string();
    let tok = token.to_string();
    let results = stream::iter(pending)
        .map(|id_str| {
            let http = http.clone();
            let base = base.clone();
            let tok = tok.clone();
            let art_dir = art_dir.clone();
            async move {
                let url = format!("{}/api/v1/artwork/{}", base, id_str);
                let mut req = http.get(&url);
                if !tok.is_empty() {
                    req = req.header("Authorization", format!("Bearer {}", tok));
                }
                let res = req.send().await.ok()?;
                if !res.status().is_success() {
                    return None;
                }
                let ext = res
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .map(|ct| if ct.contains("png") { "png" } else { "jpg" })
                    .unwrap_or("jpg");
                let bytes = res.bytes().await.ok()?;
                let path = art_dir.join(format!("{}.{}", id_str, ext));
                tokio::fs::write(&path, &bytes).await.ok()?;
                Some((id_str, path, bytes.len() as u64))
            }
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;

    let mut updated = false;
    {
        let mut s = state.lock().unwrap();
        for item in results.into_iter().flatten() {
            let (id_str, path, len) = item;
            let evicted = s
                .art_file_cache
                .record_file(id_str.clone(), path.clone(), len);
            for ev_key in evicted {
                s.artwork_paths.remove(&ev_key);
                s.artwork_versions.remove(&ev_key);
            }
            let next_ver = s
                .artwork_versions
                .get(&id_str)
                .copied()
                .unwrap_or(0)
                .wrapping_add(1);
            s.artwork_versions.insert(id_str.clone(), next_ver);
            s.artwork_paths.insert(id_str, path);
            updated = true;
        }
    }

    if updated {
        let _ = weak.upgrade_in_event_loop(move |app| {
            let s = state.lock().unwrap();
            sync_all_models(&app, state.clone(), &s);
        });
    }
}

fn find_track_by_id(s: &SharedState, id_str: &str) -> Option<Track> {
    s.search_tracks
        .iter()
        .chain(s.album_tracks.iter())
        .chain(s.artist_tracks.iter())
        .chain(s.tracks.iter())
        .find(|t| t.id.to_string() == id_str)
        .cloned()
}

fn populate_artist_detail_local(s: &mut SharedState, artist_id: &str) {
    let (albums, tracks) = collect_artist_library_items(s, artist_id);
    s.artist_albums = albums;
    s.artist_tracks = tracks;
}

fn enqueue_and_maybe_play_tracks(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    tracks: Vec<Track>,
    play_immediately: bool,
) {
    if tracks.is_empty() {
        return;
    }
    let first_track = {
        let mut s = state.lock().unwrap();
        s.shuffle_remaining.clear();
        if play_immediately {
            s.repeat_album_id = None;
            s.queue = tracks.clone();
            s.queue_index = Some(0);
            Some(tracks[0].clone())
        } else {
            s.queue.extend(tracks);
            None
        }
    };
    let state_ui = state.clone();
    let _ = weak.upgrade_in_event_loop(move |app| {
        let s = state_ui.lock().unwrap();
        sync_queue_model(&app, &s);
    });
    if let Some(t) = first_track {
        start_playback_track(state, weak, t);
    }
}

fn play_or_queue_album(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    album_id: String,
    play_immediately: bool,
) {
    let (client_opt, album_uuid, local_tracks) = {
        let s = state.lock().unwrap();
        let uuid = s
            .albums
            .iter()
            .find(|a| a.id.to_string() == album_id)
            .map(|a| a.id);
        let fallback: Vec<Track> = s
            .tracks
            .iter()
            .filter(|t| t.album_id.to_string() == album_id)
            .cloned()
            .collect();
        (s.api_client(), uuid, fallback)
    };

    let Some(client) = client_opt else {
        enqueue_and_maybe_play_tracks(state, weak, local_tracks, play_immediately);
        return;
    };
    let Some(uuid) = album_uuid else {
        enqueue_and_maybe_play_tracks(state, weak, local_tracks, play_immediately);
        return;
    };

    let rt = state.lock().unwrap().runtime.clone();
    rt.spawn(async move {
        let fetched = client.album_tracks(uuid).await.unwrap_or(local_tracks);
        enqueue_and_maybe_play_tracks(state, weak, fetched, play_immediately);
    });
}

fn play_or_queue_artist(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    artist_id: String,
    play_immediately: bool,
) {
    let tracks = {
        let s = state.lock().unwrap();
        let (_albums, tracks) = collect_artist_library_items(&s, &artist_id);
        tracks
    };
    enqueue_and_maybe_play_tracks(state, weak, tracks, play_immediately);
}

fn record_recent_track(s: &mut SharedState, track_id: &str) -> Option<(PathBuf, Vec<String>)> {
    s.recent_track_ids.retain(|id| id != track_id);
    s.recent_track_ids.insert(0, track_id.to_string());
    s.recent_track_ids.truncate(8);
    #[cfg(feature = "lite")]
    if let Ok(uuid) = harmonia_shared::Uuid::parse_str(track_id) {
        let _ = lite_library::record_recently_played(&s.lite_data_dir, uuid, 50);
    }
    s.prefs_path
        .as_ref()
        .map(|path| (path.clone(), s.recent_track_ids.clone()))
}

fn repeat_mode_label(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "off",
        RepeatMode::Track => "track",
        RepeatMode::Album => "album",
    }
}

/// Deterministic Fisher-Yates shuffle (splitmix64 seed), no extra dependency.
fn shuffle_in_place(items: &mut Vec<usize>, seed: u64) {
    let mut x = seed;
    let mut next = move || {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    for i in (1..items.len()).rev() {
        let j = (next() % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }
}

/// Chooses the previous queue index, respecting album repeat scope and
/// pruning the selected index from `shuffle_remaining`.
fn prev_playback_index(s: &mut SharedState) -> Option<usize> {
    let cur = s.queue_index?;
    if cur >= s.queue.len() {
        return None;
    }
    let next_idx = if s.repeat_mode == RepeatMode::Album {
        let cur_album = s.queue[cur].album_id.to_string();
        if s.repeat_album_id.as_deref() != Some(cur_album.as_str()) {
            s.repeat_album_id = Some(cur_album);
        }
        let in_scope = |i: usize| {
            s.repeat_album_id.as_deref() == Some(s.queue[i].album_id.to_string().as_str())
        };
        (0..cur)
            .rev()
            .find(|&i| in_scope(i))
            .or_else(|| (cur..s.queue.len()).rev().find(|&i| in_scope(i)))
            .unwrap_or(cur)
    } else if cur > 0 {
        cur - 1
    } else {
        0
    };
    s.queue_index = Some(next_idx);
    s.shuffle_remaining.retain(|&i| i != next_idx);
    Some(next_idx)
}

/// Chooses the next queue index to play (or None to stop), honoring shuffle
/// and repeat mode. Mutates `repeat_album_id` (scope anchoring),
/// `shuffle_remaining` (unplayed indices of the current shuffle cycle), and
/// `shuffle_cycle` (per-cycle entropy).
fn next_playback_index(s: &mut SharedState) -> Option<usize> {
    if s.queue.is_empty() {
        return None;
    }
    let mut cur = s.queue_index.unwrap_or(0);
    if cur >= s.queue.len() {
        cur = 0;
    }
    if s.repeat_mode == RepeatMode::Track {
        return Some(cur);
    }
    if s.repeat_mode == RepeatMode::Album {
        // Scope follows the current track: manual album or track selection
        // re-anchors it, so repeat-album always wraps within the album of
        // whatever the user last picked.
        let cur_album = s.queue[cur].album_id.to_string();
        if s.repeat_album_id.as_deref() != Some(cur_album.as_str()) {
            s.repeat_album_id = Some(cur_album);
        }
    }
    let in_scope = |i: usize| {
        s.repeat_mode != RepeatMode::Album
            || s.repeat_album_id.as_deref() == Some(s.queue[i].album_id.to_string().as_str())
    };
    if s.shuffle {
        if s.shuffle_remaining.is_empty() {
            let cur_id = s.queue[cur].id;
            let mut candidates: Vec<usize> = (0..s.queue.len())
                .filter(|&i| i != cur && s.queue[i].id != cur_id && in_scope(i))
                .collect();
            if candidates.is_empty() {
                candidates = (0..s.queue.len())
                    .filter(|&i| i != cur && in_scope(i))
                    .collect();
            }
            if candidates.is_empty() {
                // Only the current track qualifies (single-track queue or
                // single-track album): replay it instead of stopping.
                return Some(cur);
            }
            s.shuffle_cycle = s.shuffle_cycle.wrapping_add(1);
            let mut seed: u64 = 0x9E37_79B9_u64
                ^ s.shuffle_cycle.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ s.playback_gen.wrapping_mul(0xBF58_476D_1CE4_E5B9)
                ^ (s.queue.len() as u64);
            for b in cur_id.as_bytes() {
                seed = seed.wrapping_mul(31).wrapping_add(*b as u64);
            }
            shuffle_in_place(&mut candidates, seed);
            s.shuffle_remaining = candidates;
        }
        s.shuffle_remaining.pop()
    } else if s.repeat_mode == RepeatMode::Album {
        let mut next = cur + 1;
        while next < s.queue.len() {
            if in_scope(next) {
                return Some(next);
            }
            next += 1;
        }
        // End of queue reached: wrap to the start of the album scope.
        for i in 0..=cur {
            if in_scope(i) {
                return Some(i);
            }
        }
        Some(cur)
    } else {
        let next = cur + 1;
        if next < s.queue.len() {
            Some(next)
        } else {
            None
        }
    }
}

fn advance_queue(state: Arc<Mutex<SharedState>>, weak: slint::Weak<App>) {
    let next_track = {
        let mut s = state.lock().unwrap();
        match next_playback_index(&mut s) {
            Some(idx) => {
                s.queue_index = Some(idx);
                s.queue.get(idx).cloned()
            }
            None => {
                s.playing = false;
                s.paused = false;
                None
            }
        }
    };

    if let Some(track) = next_track {
        if let Some(app) = weak.upgrade() {
            let s = state.lock().unwrap();
            sync_queue_model(&app, &s);
        }
        start_playback_track(state, weak, track);
    } else if let Some(app) = weak.upgrade() {
        app.set_playing(false);
        app.set_paused(false);
        app.set_progress(0.0);
        app.set_position_label("0:00".into());
    }
}

fn start_playback_track(state: Arc<Mutex<SharedState>>, weak: slint::Weak<App>, track: Track) {
    if !streaming::is_desktop_codec_supported(&track.file_format) {
        let fmt = track.file_format.trim_start_matches('.').to_uppercase();
        let state_ui = state.clone();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let (old_player, old_cancel, rt) = {
                let mut s = state_ui.lock().unwrap();
                s.playback_gen = s.playback_gen.wrapping_add(1);
                s.seek_gen = s.seek_gen.wrapping_add(1);
                s.pending_seek_until = None;
                let old_cancel = s.active_stream_cancel.take();
                let old_player = s.player.take();
                s.playing = false;
                s.paused = false;
                s.can_seek = false;
                app.set_is_loading(false);
                app.set_playing(false);
                app.set_paused(false);
                app.set_can_seek(false);
                set_status(&app, &mut s, StatusState::UnsupportedCodec(fmt));
                (old_player, old_cancel, s.runtime.clone())
            };
            if let Some(cancel) = old_cancel {
                cancel.cancel();
            }
            if let Some(p) = old_player {
                rt.spawn_blocking(move || {
                    p.stop();
                    drop(p);
                });
            }
        });
        return;
    }

    let track_id_str = track.id.to_string();
    let cancel = StreamCancellation::new();
    let (
        gen,
        old_player_pre,
        old_cancel_pre,
        url,
        token,
        cached_path,
        artist_name,
        credits,
        album_id_str,
        format_label,
        duration_label,
        http_client,
        cache_dir,
        audio_sink,
        recent_persist,
        rt,
    ) = {
        let mut s = state.lock().unwrap();
        s.playback_gen = s.playback_gen.wrapping_add(1);
        s.seek_gen = s.seek_gen.wrapping_add(1);
        s.pending_seek_until = None;
        let gen = s.playback_gen;
        let old_player_pre = s.player.take();
        let old_cancel_pre = s.active_stream_cancel.replace(cancel.clone());
        s.current_track = Some(track.clone());
        s.current_duration_ms = track.duration_ms.max(0);
        s.is_seeking_drag = false;
        s.can_seek = false;
        let persist = record_recent_track(&mut s, &track_id_str);
        let cached = s.audio_file_cache.get(&track_id_str);
        let credits = s.resolve_track_credits(&track);
        let artist = credits
            .iter()
            .map(|(_, n)| n.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let album_id_str = track.album_id.to_string();
        let fmt = track.file_format.trim_start_matches('.').to_uppercase();
        let dur = format_duration(track.duration_ms);
        (
            gen,
            old_player_pre,
            old_cancel_pre,
            s.server_url.clone(),
            s.token.clone(),
            cached,
            artist,
            credits,
            album_id_str,
            fmt,
            dur,
            s.http_client.clone(),
            s.audio_file_cache.dir().to_path_buf(),
            s.audio_sink.clone(),
            persist,
            s.runtime.clone(),
        )
    };

    if let Some(old_cancel) = old_cancel_pre {
        old_cancel.cancel();
    }

    if let Some(old) = old_player_pre {
        rt.spawn_blocking(move || {
            old.stop();
            drop(old);
        });
    }

    if let Some((prefs_path, ids)) = recent_persist {
        rt.spawn_blocking(move || {
            if let Err(e) = i18n::save_recent_track_ids(&prefs_path, &ids) {
                eprintln!("Failed to persist recent track history: {}", e);
            }
        });
    }

    let track_title = track.title.clone();
    let state_ui = state.clone();
    let _ = weak.upgrade_in_event_loop(move |app| {
        app.set_current_track_id(track_id_str.into());
        app.set_current_album_id(album_id_str.into());
        app.set_current_track(track_title.into());
        app.set_current_artist(artist_name.into());
        app.set_current_artists(ModelRc::new(VecModel::from(
            credits
                .into_iter()
                .map(|(id, name)| ArtistCreditItem {
                    id: id.into(),
                    name: name.into(),
                })
                .collect::<Vec<_>>(),
        )));
        app.set_current_format(format_label.into());
        app.set_duration_label(duration_label.into());
        app.set_position_label("0:00".into());
        app.set_progress(0.0);
        app.set_can_seek(false);
        app.set_is_loading(true);
        let s = state_ui.lock().unwrap();
        // Views already react to `current_track_id`; update only now-playing artwork, recent strip, and queue.
        sync_now_playing_artwork(&app, &s);
        sync_recent_tracks_only(&app, &s);
        sync_queue_model(&app, &s);
    });

    rt.spawn(async move {
        enum AcquiredMedia {
            File {
                path: PathBuf,
                written_bytes: u64,
                freshly_written: bool,
            },
            Range(HttpRangeSource),
        }

        enum AcquireFailure {
            Cancelled,
            UnsupportedCodec(String),
            Message(String),
        }

        enum OpenedDecoder {
            File {
                source: rodio::Decoder<std::io::BufReader<std::fs::File>>,
                supports_seek: bool,
                decoded_duration: Option<Duration>,
            },
            Range {
                source: rodio::Decoder<HttpRangeSource>,
                supports_seek: bool,
                decoded_duration: Option<Duration>,
            },
        }

        let rt_handle = tokio::runtime::Handle::current();
        let track_id_for_range = track.id.to_string();
        #[cfg(feature = "lite")]
        let acquired = {
            let local_path = PathBuf::from(&track.file_path);
            if local_path.is_file() {
                Ok(AcquiredMedia::File {
                    path: local_path,
                    written_bytes: 0,
                    freshly_written: false,
                })
            } else {
                Err(AcquireFailure::Message(format!(
                    "File not found: {}",
                    track.file_path
                )))
            }
        };
        #[cfg(not(feature = "lite"))]
        let acquired = if let Some(p) = cached_path.filter(|p| p.exists()) {
            Ok(AcquiredMedia::File {
                path: p,
                written_bytes: 0,
                freshly_written: false,
            })
        } else if track.file_size > streaming::MAX_AUDIO_CACHE_BYTES as i64 {
            HttpRangeSource::open(
                rt_handle.clone(),
                http_client.clone(),
                &url,
                &track_id_for_range,
                &token,
                cancel.clone(),
            )
            .await
            .map(AcquiredMedia::Range)
            .map_err(|e| match e {
                streaming::RangeStreamError::Cancelled => AcquireFailure::Cancelled,
                other => AcquireFailure::Message(other.to_string()),
            })
        } else {
            match streaming::stream_track_to_bounded_cache_cancellable(
                &http_client,
                &url,
                &token,
                &track,
                &cache_dir,
                &cancel,
            )
            .await
            {
                Ok((p, bytes)) => Ok(AcquiredMedia::File {
                    path: p,
                    written_bytes: bytes,
                    freshly_written: true,
                }),
                Err(CacheStreamError::ExceedsLimit(_)) => HttpRangeSource::open(
                    rt_handle.clone(),
                    http_client.clone(),
                    &url,
                    &track_id_for_range,
                    &token,
                    cancel.clone(),
                )
                .await
                .map(AcquiredMedia::Range)
                .map_err(|e| match e {
                    streaming::RangeStreamError::Cancelled => AcquireFailure::Cancelled,
                    other => AcquireFailure::Message(other.to_string()),
                }),
                Err(CacheStreamError::Cancelled) => Err(AcquireFailure::Cancelled),
                Err(CacheStreamError::UnsupportedCodec(fmt)) => {
                    Err(AcquireFailure::UnsupportedCodec(fmt))
                }
                Err(CacheStreamError::Other(msg)) => Err(AcquireFailure::Message(msg)),
            }
        };

        match acquired {
            Ok(media) => {
                let (vol_opt, cleanup_path) = match &media {
                    AcquiredMedia::File {
                        path,
                        written_bytes,
                        freshly_written,
                    } => {
                        let mut s = state.lock().unwrap();
                        if s.playback_gen != gen || cancel.is_cancelled() {
                            (None, (*freshly_written).then(|| path.clone()))
                        } else {
                            if *freshly_written {
                                let _ = s.audio_file_cache.record_file(
                                    track.id.to_string(),
                                    path.clone(),
                                    *written_bytes,
                                );
                            }
                            (Some(s.volume), None)
                        }
                    }
                    AcquiredMedia::Range(_) => {
                        let s = state.lock().unwrap();
                        if s.playback_gen != gen || cancel.is_cancelled() {
                            (None, None)
                        } else {
                            (Some(s.volume), None)
                        }
                    }
                };

                let Some(vol) = vol_opt else {
                    if let Some(path) = cleanup_path {
                        let _ = tokio::fs::remove_file(&path).await;
                    }
                    return;
                };

                let state_check = state.clone();
                let cancel_decode = cancel.clone();
                let format_hint = track.file_format.clone();
                let setup_res = tokio::task::spawn_blocking(move || {
                    let opened = match media {
                        AcquiredMedia::File { path, .. } => {
                            let (source, supports_seek, decoded_duration) =
                                open_seekable_decoder(&path, &format_hint)?;
                            OpenedDecoder::File {
                                source,
                                supports_seek,
                                decoded_duration,
                            }
                        }
                        AcquiredMedia::Range(range_source) => {
                            let (source, supports_seek, decoded_duration) =
                                open_seekable_decoder_from_range(range_source, &format_hint)?;
                            OpenedDecoder::Range {
                                source,
                                supports_seek,
                                decoded_duration,
                            }
                        }
                    };

                    if state_check.lock().unwrap().playback_gen != gen
                        || cancel_decode.is_cancelled()
                    {
                        return Ok(None);
                    }

                    let mut sink_guard = audio_sink.lock().unwrap();
                    if sink_guard.is_none() {
                        match rodio::DeviceSinkBuilder::open_default_sink() {
                            Ok(sink) => *sink_guard = Some(sink),
                            Err(e) => return Ok(Some(Err(StatusState::AudioError(e.to_string())))),
                        }
                    }
                    let sink_ref = sink_guard
                        .as_ref()
                        .expect("persistent audio sink initialized");
                    let player = Arc::new(rodio::Player::connect_new(&sink_ref.mixer()));
                    drop(sink_guard);

                    player.set_volume(vol);
                    let (supports_seek, decoded_duration) = match opened {
                        OpenedDecoder::File {
                            source,
                            supports_seek,
                            decoded_duration,
                        } => {
                            player.append(source);
                            (supports_seek, decoded_duration)
                        }
                        OpenedDecoder::Range {
                            source,
                            supports_seek,
                            decoded_duration,
                        } => {
                            player.append(source);
                            (supports_seek, decoded_duration)
                        }
                    };
                    Ok(Some(Ok((player, supports_seek, decoded_duration))))
                })
                .await;

                let setup_inner = match setup_res {
                    Ok(Ok(Some(res))) => res,
                    Ok(Ok(None)) => return,
                    Ok(Err(e)) => Err(e),
                    Err(e) => Err(StatusState::AudioError(e.to_string())),
                };

                match setup_inner {
                    Ok((player, supports_seek, decoded_duration)) => {
                        let decoded_duration_ms =
                            decoded_duration.map(|d| d.as_millis() as i64).unwrap_or(0);
                        let (old_player, effective_dur, is_stale) = {
                            let mut s = state.lock().unwrap();
                            if s.playback_gen != gen || cancel.is_cancelled() {
                                (Some(player), 0, true)
                            } else {
                                let old = s.player.take();
                                s.player = Some(player);
                                s.playing = true;
                                s.paused = false;
                                s.pending_seek_until = None;
                                s.can_seek = supports_seek;
                                if s.current_duration_ms <= 0 && decoded_duration_ms > 0 {
                                    s.current_duration_ms = decoded_duration_ms;
                                }
                                (old, s.effective_duration_ms(), false)
                            }
                        };

                        if let Some(old) = old_player {
                            let _ = tokio::task::spawn_blocking(move || {
                                old.stop();
                                drop(old);
                            });
                        }
                        if is_stale {
                            return;
                        }

                        let state_ui = state.clone();
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            let mut s = state_ui.lock().unwrap();
                            if s.playback_gen != gen {
                                return;
                            }
                            app.set_is_loading(false);
                            app.set_playing(true);
                            app.set_paused(false);
                            app.set_can_seek(supports_seek);
                            if effective_dur > 0 {
                                app.set_duration_label(format_duration(effective_dur).into());
                            }
                            set_status(&app, &mut s, StatusState::Connected);
                        });
                    }
                    Err(err_state) => {
                        if cancel.is_cancelled() {
                            return;
                        }
                        let state_ui = state.clone();
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            let mut s = state_ui.lock().unwrap();
                            if s.playback_gen != gen {
                                return;
                            }
                            app.set_is_loading(false);
                            set_status(&app, &mut s, err_state);
                        });
                    }
                }
            }
            Err(AcquireFailure::Cancelled) => {}
            Err(AcquireFailure::UnsupportedCodec(fmt)) => {
                let state_ui = state.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut s = state_ui.lock().unwrap();
                    if s.playback_gen != gen {
                        return;
                    }
                    app.set_is_loading(false);
                    set_status(
                        &app,
                        &mut s,
                        StatusState::UnsupportedCodec(fmt.trim_start_matches('.').to_uppercase()),
                    );
                });
            }
            Err(AcquireFailure::Message(e)) => {
                let state_ui = state.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut s = state_ui.lock().unwrap();
                    if s.playback_gen != gen {
                        return;
                    }
                    app.set_is_loading(false);
                    set_status(&app, &mut s, StatusState::StreamError(e));
                });
            }
        }
    });
}

fn apply_ui_copy(app: &App, locale: Locale) {
    let copy = i18n::ui_copy(locale);
    let strings = app.global::<HarmoniaStrings>();
    strings.set_app_title(copy.app_title.into());
    strings.set_nav_home(copy.nav_home.into());
    strings.set_nav_search(copy.nav_search.into());
    strings.set_sidebar_subtitle(copy.sidebar_subtitle.into());
    strings.set_sidebar_library_heading(copy.sidebar_library_heading.into());
    strings.set_sidebar_quick_picks(copy.sidebar_quick_picks.into());
    strings.set_nav_albums(copy.nav_albums.into());
    strings.set_nav_tracks(copy.nav_tracks.into());
    strings.set_nav_artists(copy.nav_artists.into());
    strings.set_nav_playlists(copy.nav_playlists.into());
    strings.set_nav_devices(copy.nav_devices.into());
    strings.set_nav_settings(copy.nav_settings.into());
    strings.set_nav_skia_poc(copy.nav_skia_poc.into());
    strings.set_sidebar_server_online(copy.sidebar_server_online.into());
    strings.set_sidebar_server_offline(copy.sidebar_server_offline.into());
    strings.set_sidebar_connect_prompt(copy.sidebar_connect_prompt.into());
    strings.set_top_page_albums(copy.top_page_albums.into());
    strings.set_top_page_tracks(copy.top_page_tracks.into());
    strings.set_top_page_search(copy.top_page_search.into());
    strings.set_top_page_artists(copy.top_page_artists.into());
    strings.set_top_page_playlists(copy.top_page_playlists.into());
    strings.set_top_page_devices(copy.top_page_devices.into());
    strings.set_top_page_settings(copy.top_page_settings.into());
    strings.set_top_back_to_albums(copy.top_back_to_albums.into());
    strings.set_top_search_placeholder(copy.top_search_placeholder.into());
    strings.set_top_refresh_library(copy.top_refresh_library.into());
    strings.set_top_connect(copy.top_connect.into());
    strings.set_home_title(copy.home_title.into());
    strings.set_home_recent_played(copy.home_recent_played.into());
    strings.set_home_quick_access(copy.home_quick_access.into());
    strings.set_home_recent_albums(copy.home_recent_albums.into());
    strings.set_home_artists_title(copy.home_artists_title.into());
    strings.set_home_open_albums(copy.home_open_albums.into());
    strings.set_home_open_tracks(copy.home_open_tracks.into());
    strings.set_home_empty_title(copy.home_empty_title.into());
    strings.set_home_empty_body(copy.home_empty_body.into());
    strings.set_search_title(copy.search_title.into());
    strings.set_search_subtitle_idle(copy.search_subtitle_idle.into());
    strings.set_search_top_result(copy.search_top_result.into());
    strings.set_search_type_artist(copy.search_type_artist.into());
    strings.set_search_type_album(copy.search_type_album.into());
    strings.set_search_type_track(copy.search_type_track.into());
    strings.set_search_songs_title(copy.search_songs_title.into());
    strings.set_search_albums_title(copy.search_albums_title.into());
    strings.set_search_artists_title(copy.search_artists_title.into());
    strings.set_search_browse_hint(copy.search_browse_hint.into());
    strings.set_input_default_placeholder(copy.input_default_placeholder.into());
    strings.set_unknown_artist(copy.unknown_artist.into());
    strings.set_connect_to_server_cta(copy.connect_to_server_cta.into());
    strings.set_albums_title(copy.albums_title.into());
    strings.set_albums_sort_label(copy.albums_sort_label.into());
    strings.set_albums_sort_year(copy.albums_sort_year.into());
    strings.set_albums_sort_artist(copy.albums_sort_artist.into());
    strings.set_albums_sort_title(copy.albums_sort_title.into());
    strings.set_albums_sort_year_by_artist(copy.albums_sort_year_by_artist.into());
    strings.set_albums_dir_asc(copy.albums_dir_asc.into());
    strings.set_albums_dir_desc(copy.albums_dir_desc.into());
    strings.set_albums_group_toggle(copy.albums_group_toggle.into());
    strings.set_albums_unknown_year(copy.albums_unknown_year.into());
    strings.set_albums_various_artists(copy.albums_various_artists.into());
    strings.set_albums_empty_connected_title(copy.albums_empty_connected_title.into());
    strings.set_albums_empty_disconnected_title(copy.albums_empty_disconnected_title.into());
    strings.set_albums_empty_connected_body(copy.albums_empty_connected_body.into());
    strings.set_albums_empty_disconnected_body(copy.albums_empty_disconnected_body.into());
    strings.set_albums_all_back(copy.albums_all_back.into());
    strings.set_album_kicker(copy.album_kicker.into());
    strings.set_album_play(copy.album_play.into());
    strings.set_album_play_short(copy.album_play_short.into());
    strings.set_album_add_queue(copy.album_add_queue.into());
    strings.set_track_queue_label(copy.track_queue_label.into());
    strings.set_track_add_playlist_label(copy.track_add_playlist_label.into());
    strings.set_track_actions_label(copy.track_actions_label.into());
    strings.set_tracks_title(copy.tracks_title.into());
    strings.set_tracks_search_title(copy.tracks_search_title.into());
    strings.set_tracks_empty_search_title(copy.tracks_empty_search_title.into());
    strings.set_tracks_empty_library_title(copy.tracks_empty_library_title.into());
    strings.set_tracks_empty_disconnected_title(copy.tracks_empty_disconnected_title.into());
    strings.set_tracks_empty_connected_body(copy.tracks_empty_connected_body.into());
    strings.set_tracks_empty_disconnected_body(copy.tracks_empty_disconnected_body.into());
    strings.set_tracks_col_index(copy.tracks_col_index.into());
    strings.set_tracks_col_title(copy.tracks_col_title.into());
    strings.set_tracks_col_album(copy.tracks_col_album.into());
    strings.set_tracks_col_format(copy.tracks_col_format.into());
    strings.set_tracks_col_time(copy.tracks_col_time.into());
    strings.set_tracks_empty_album_fallback(copy.tracks_empty_album_fallback.into());
    strings.set_artists_title(copy.artists_title.into());
    strings.set_artists_empty_connected_title(copy.artists_empty_connected_title.into());
    strings.set_artists_empty_disconnected_title(copy.artists_empty_disconnected_title.into());
    strings.set_artists_all_back(copy.artists_all_back.into());
    strings.set_artist_kicker(copy.artist_kicker.into());
    strings.set_artist_play_all(copy.artist_play_all.into());
    strings.set_artist_add_queue(copy.artist_add_queue.into());
    strings.set_artist_albums_section(copy.artist_albums_section.into());
    strings.set_artist_tracks_section(copy.artist_tracks_section.into());
    strings.set_artist_empty_tracks(copy.artist_empty_tracks.into());
    strings.set_devices_title(copy.devices_title.into());
    strings.set_devices_subtitle_desc(copy.devices_subtitle_desc.into());
    strings.set_devices_pair_title(copy.devices_pair_title.into());
    strings.set_devices_pair_desc(copy.devices_pair_desc.into());
    strings.set_devices_regenerate_qr(copy.devices_regenerate_qr.into());
    strings.set_devices_start_pairing(copy.devices_start_pairing.into());
    strings.set_devices_qr_connected_hint(copy.devices_qr_connected_hint.into());
    strings.set_devices_qr_disconnected_hint(copy.devices_qr_disconnected_hint.into());
    strings.set_devices_pending_title(copy.devices_pending_title.into());
    strings.set_devices_approve_label(copy.devices_approve_label.into());
    strings.set_devices_reject_label(copy.devices_reject_label.into());
    strings.set_devices_pairing_url_label(copy.devices_pairing_url_label.into());
    strings.set_devices_pairing_url_placeholder(copy.devices_pairing_url_placeholder.into());
    strings.set_devices_capability_title(copy.devices_capability_title.into());
    strings.set_devices_capability_hint(copy.devices_capability_hint.into());
    strings.set_devices_capability_copy(copy.devices_capability_copy.into());
    strings.set_devices_capability_copied(copy.devices_capability_copied.into());
    strings.set_devices_capability_dismiss(copy.devices_capability_dismiss.into());
    strings.set_devices_capability_device_prefix(copy.devices_capability_device_prefix.into());
    strings.set_devices_authorized_title(copy.devices_authorized_title.into());
    strings.set_devices_refresh(copy.devices_refresh.into());
    strings.set_devices_empty_title(copy.devices_empty_title.into());
    strings.set_devices_last_seen_prefix(copy.devices_last_seen_prefix.into());
    strings.set_devices_rename(copy.devices_rename.into());
    strings.set_devices_revoke_label(copy.devices_revoke_label.into());
    strings.set_devices_status_active(copy.devices_status_active.into());
    strings.set_devices_status_revoked(copy.devices_status_revoked.into());
    strings.set_devices_delete_revoked_label(copy.devices_delete_revoked_label.into());
    strings.set_devices_delete_all_revoked(copy.devices_delete_all_revoked.into());
    strings.set_devices_delete_confirm_title(copy.devices_delete_confirm_title.into());
    strings.set_devices_delete_confirm_body(copy.devices_delete_confirm_body.into());
    strings.set_devices_delete_all_confirm_title(copy.devices_delete_all_confirm_title.into());
    strings.set_devices_delete_all_confirm_body(copy.devices_delete_all_confirm_body.into());
    strings.set_devices_delete_btn(copy.devices_delete_btn.into());
    strings.set_settings_title(copy.settings_title.into());
    strings.set_settings_subtitle(copy.settings_subtitle.into());
    strings.set_settings_conn_title(copy.settings_conn_title.into());
    strings.set_settings_server_url_label(copy.settings_server_url_label.into());
    strings.set_settings_api_token_label(copy.settings_api_token_label.into());
    strings.set_settings_api_token_placeholder(copy.settings_api_token_placeholder.into());
    strings.set_settings_status_prefix(copy.settings_status_prefix.into());
    strings.set_settings_status_ready(copy.settings_status_ready.into());
    strings.set_settings_reconnect(copy.settings_reconnect.into());
    strings.set_settings_save_connect(copy.settings_save_connect.into());
    strings.set_settings_discover_btn(copy.settings_discover_btn.into());
    strings.set_settings_disconnect_btn(copy.settings_disconnect_btn.into());
    strings.set_settings_server_identity_prefix(copy.settings_server_identity_prefix.into());
    strings.set_settings_library_title(copy.settings_library_title.into());
    strings.set_settings_library_placeholder(copy.settings_library_placeholder.into());
    strings.set_settings_scan_library(copy.settings_scan_library.into());
    strings.set_settings_scan_running(copy.settings_scan_running.into());
    strings.set_settings_scan_cancel(copy.settings_scan_cancel.into());
    strings.set_settings_scan_cancelling(copy.settings_scan_cancelling.into());
    strings.set_settings_folder_title(copy.settings_folder_title.into());
    strings.set_settings_folder_indexed_label(copy.settings_folder_indexed_label.into());
    strings.set_settings_folder_selected_label(copy.settings_folder_selected_label.into());
    strings.set_settings_folder_not_indexed(copy.settings_folder_not_indexed.into());
    strings.set_settings_folder_not_selected(copy.settings_folder_not_selected.into());
    strings.set_settings_folder_browse_btn(copy.settings_folder_browse_btn.into());
    strings.set_settings_folder_apply_scan_btn(copy.settings_folder_apply_scan_btn.into());
    strings.set_settings_folder_save_only_btn(copy.settings_folder_save_only_btn.into());
    strings.set_settings_folder_revert_btn(copy.settings_folder_revert_btn.into());
    strings.set_settings_folder_pending_notice(copy.settings_folder_pending_notice.into());
    strings.set_settings_folder_synced_notice(copy.settings_folder_synced_notice.into());
    strings.set_settings_language_label(copy.settings_language_label.into());
    strings.set_settings_lang_ru(copy.settings_lang_ru.into());
    strings.set_settings_lang_en(copy.settings_lang_en.into());
    strings.set_settings_theme_label(copy.settings_theme_label.into());
    strings.set_settings_theme_value(copy.settings_theme_value.into());
    strings.set_settings_version_label(copy.settings_version_label.into());
    strings.set_theme_section_title(copy.theme_section_title.into());
    strings.set_appearance_mode_label(copy.appearance_mode_label.into());
    strings.set_appearance_mode_dark(copy.appearance_mode_dark.into());
    strings.set_appearance_mode_light(copy.appearance_mode_light.into());
    strings.set_appearance_mode_system(copy.appearance_mode_system.into());
    strings.set_appearance_reduced_motion_label(copy.appearance_reduced_motion_label.into());
    strings.set_appearance_motion_system(copy.appearance_motion_system.into());
    strings.set_appearance_motion_on(copy.appearance_motion_on.into());
    strings.set_appearance_motion_off(copy.appearance_motion_off.into());
    strings.set_appearance_presets_label(copy.appearance_presets_label.into());
    strings.set_appearance_custom_palettes_label(copy.appearance_custom_palettes_label.into());
    strings.set_theme_preset_default_name(copy.theme_preset_default_name.into());
    strings.set_theme_preset_default_desc(copy.theme_preset_default_desc.into());
    strings.set_theme_preset_soft_white_name(copy.theme_preset_soft_white_name.into());
    strings.set_theme_preset_soft_white_desc(copy.theme_preset_soft_white_desc.into());
    strings.set_theme_preset_pearl_name(copy.theme_preset_pearl_name.into());
    strings.set_theme_preset_pearl_desc(copy.theme_preset_pearl_desc.into());
    strings.set_theme_preset_pure_white_name(copy.theme_preset_pure_white_name.into());
    strings.set_theme_preset_pure_white_desc(copy.theme_preset_pure_white_desc.into());
    strings.set_theme_preset_soft_light_name(copy.theme_preset_soft_light_name.into());
    strings.set_theme_preset_soft_light_desc(copy.theme_preset_soft_light_desc.into());
    strings.set_theme_preset_light_glass_name(copy.theme_preset_light_glass_name.into());
    strings.set_theme_preset_light_glass_desc(copy.theme_preset_light_glass_desc.into());
    strings.set_theme_target_accent(copy.theme_target_accent.into());
    strings.set_theme_target_bg(copy.theme_target_bg.into());
    strings.set_theme_slots_label(copy.theme_slots_label.into());
    strings.set_theme_hex_label(copy.theme_hex_label.into());
    strings.set_theme_hsl_label(copy.theme_hsl_label.into());
    strings.set_theme_reset_slot_btn(copy.theme_reset_slot_btn.into());
    strings.set_theme_save_btn(copy.theme_save_btn.into());
    strings.set_theme_cancel_preview_btn(copy.theme_cancel_preview_btn.into());
    strings.set_theme_reset_btn(copy.theme_reset_btn.into());
    strings.set_theme_preview_notice(copy.theme_preview_notice.into());
    strings.set_theme_palettes_label(copy.theme_palettes_label.into());
    strings.set_theme_palette_name_placeholder(copy.theme_palette_name_placeholder.into());
    strings.set_theme_save_palette_btn(copy.theme_save_palette_btn.into());
    strings.set_theme_rename_palette_btn(copy.theme_rename_palette_btn.into());
    strings.set_theme_duplicate_palette_btn(copy.theme_duplicate_palette_btn.into());
    strings.set_theme_contrast_label(copy.theme_contrast_label.into());
    strings.set_theme_contrast_preview_btn(copy.theme_contrast_preview_btn.into());
    strings.set_theme_contrast_apply_btn(copy.theme_contrast_apply_btn.into());
    strings.set_theme_contrast_keep_btn(copy.theme_contrast_keep_btn.into());
    strings.set_theme_contrast_ok(copy.theme_contrast_ok.into());
    strings.set_window_minimize(copy.window_minimize.into());
    strings.set_window_maximize(copy.window_maximize.into());
    strings.set_window_restore(copy.window_restore.into());
    strings.set_window_close(copy.window_close.into());
    strings.set_queue_title(copy.queue_title.into());
    strings.set_queue_now_playing(copy.queue_now_playing.into());
    strings.set_queue_next_up(copy.queue_next_up.into());
    strings.set_queue_clear(copy.queue_clear.into());
    strings.set_queue_close_label(copy.queue_close_label.into());
    strings.set_queue_remove_label(copy.queue_remove_label.into());
    strings.set_queue_empty_title(copy.queue_empty_title.into());
    strings.set_queue_empty_hint(copy.queue_empty_hint.into());
    strings.set_player_nothing_playing(copy.player_nothing_playing.into());
    strings.set_player_select_hint(copy.player_select_hint.into());
    strings.set_player_library_fallback(copy.player_library_fallback.into());
    strings.set_player_prev_label(copy.player_prev_label.into());
    strings.set_player_play_label(copy.player_play_label.into());
    strings.set_player_pause_label(copy.player_pause_label.into());
    strings.set_player_next_label(copy.player_next_label.into());
    strings.set_player_shuffle_label(copy.player_shuffle_label.into());
    strings.set_player_repeat_off_label(copy.player_repeat_off_label.into());
    strings.set_player_repeat_track_label(copy.player_repeat_track_label.into());
    strings.set_player_repeat_album_label(copy.player_repeat_album_label.into());
    strings.set_player_stop_label(copy.player_stop_label.into());
    strings.set_player_queue_label(copy.player_queue_label.into());
    strings.set_player_mute_label(copy.player_mute_label.into());
    strings.set_player_unmute_label(copy.player_unmute_label.into());
    strings.set_ctx_play_now(copy.ctx_play_now.into());
    strings.set_ctx_add_queue(copy.ctx_add_queue.into());
    strings.set_ctx_add_playlist(copy.ctx_add_playlist.into());
    strings.set_ctx_view_album(copy.ctx_view_album.into());
    strings.set_ctx_view_artist(copy.ctx_view_artist.into());
    strings.set_ctx_edit_metadata(copy.ctx_edit_metadata.into());
    strings.set_playlists_title(copy.playlists_title.into());
    strings.set_playlists_new_btn(copy.playlists_new_btn.into());
    strings.set_playlists_empty_title(copy.playlists_empty_title.into());
    strings.set_playlists_empty_body(copy.playlists_empty_body.into());
    strings.set_playlists_all_back(copy.playlists_all_back.into());
    strings.set_playlist_kicker(copy.playlist_kicker.into());
    strings.set_playlist_play(copy.playlist_play.into());
    strings.set_playlist_add_queue(copy.playlist_add_queue.into());
    strings.set_playlist_rename_btn(copy.playlist_rename_btn.into());
    strings.set_playlist_cover_btn(copy.playlist_cover_btn.into());
    strings.set_playlist_delete_btn(copy.playlist_delete_btn.into());
    strings.set_playlist_empty_tracks_title(copy.playlist_empty_tracks_title.into());
    strings.set_playlist_empty_tracks_hint(copy.playlist_empty_tracks_hint.into());
    strings.set_playlist_unavailable_badge(copy.playlist_unavailable_badge.into());
    strings.set_playlist_move_up(copy.playlist_move_up.into());
    strings.set_playlist_move_down(copy.playlist_move_down.into());
    strings.set_playlist_remove_track(copy.playlist_remove_track.into());
    strings.set_playlist_create_title(copy.playlist_create_title.into());
    strings.set_playlist_rename_title(copy.playlist_rename_title.into());
    strings.set_playlist_name_placeholder(copy.playlist_name_placeholder.into());
    strings.set_playlist_desc_placeholder(copy.playlist_desc_placeholder.into());
    strings.set_playlist_delete_title(copy.playlist_delete_title.into());
    strings.set_playlist_delete_confirm(copy.playlist_delete_confirm.into());
    strings.set_playlist_add_popup_title(copy.playlist_add_popup_title.into());
    strings.set_playlist_quick_create_placeholder(copy.playlist_quick_create_placeholder.into());
    strings.set_playlist_quick_create_btn(copy.playlist_quick_create_btn.into());
    strings.set_playlist_cover_crop_title(copy.playlist_cover_crop_title.into());
    strings.set_playlist_choose_image_btn(copy.playlist_choose_image_btn.into());
    strings.set_playlist_crop_pos_x(copy.playlist_crop_pos_x.into());
    strings.set_playlist_crop_pos_y(copy.playlist_crop_pos_y.into());
    strings.set_playlist_crop_zoom(copy.playlist_crop_zoom.into());
    strings.set_playlist_crop_upload_btn(copy.playlist_crop_upload_btn.into());
    strings.set_dialog_close_label(copy.dialog_close_label.into());
    strings.set_dialog_connect_title(copy.dialog_connect_title.into());
    strings.set_dialog_connect_desc(copy.dialog_connect_desc.into());
    strings.set_dialog_connect_server_url(copy.dialog_connect_server_url.into());
    strings.set_dialog_connect_api_token(copy.dialog_connect_api_token.into());
    strings.set_dialog_connect_token_placeholder(copy.dialog_connect_token_placeholder.into());
    strings.set_dialog_cancel(copy.dialog_cancel.into());
    strings.set_dialog_connect_btn(copy.dialog_connect_btn.into());
    strings.set_dialog_rename_title(copy.dialog_rename_title.into());
    strings.set_dialog_rename_placeholder(copy.dialog_rename_placeholder.into());
    strings.set_dialog_save(copy.dialog_save.into());
    strings.set_dialog_meta_title(copy.dialog_meta_title.into());
    strings.set_dialog_meta_track_title(copy.dialog_meta_track_title.into());
    strings.set_dialog_meta_artists(copy.dialog_meta_artists.into());
    strings.set_dialog_meta_artists_placeholder(copy.dialog_meta_artists_placeholder.into());
    strings.set_dialog_meta_album(copy.dialog_meta_album.into());
    strings.set_dialog_meta_year(copy.dialog_meta_year.into());
    strings.set_dialog_meta_genre(copy.dialog_meta_genre.into());
    strings.set_dialog_meta_save_db(copy.dialog_meta_save_db.into());
    strings.set_dialog_meta_write_file_step(copy.dialog_meta_write_file_step.into());
    strings.set_dialog_meta_confirm_prompt(copy.dialog_meta_confirm_prompt.into());
    strings.set_dialog_meta_confirm_write_btn(copy.dialog_meta_confirm_write_btn.into());
    strings.set_dialog_meta_saving(copy.dialog_meta_saving.into());
    strings.set_dialog_meta_back(copy.dialog_meta_back.into());
    strings.set_lite_empty_library_title(copy.lite_empty_library_title.into());
    strings.set_lite_empty_library_body(copy.lite_empty_library_body.into());
    strings.set_lite_select_folder_cta(copy.lite_select_folder_cta.into());
    strings.set_lite_library_subtitle(copy.lite_library_subtitle.into());
    strings.set_tailscale_title(copy.tailscale_title.into());
    strings.set_tailscale_refresh(copy.tailscale_refresh.into());
    strings.set_tailscale_copy(copy.tailscale_copy.into());
    strings.set_tailscale_connected_label(copy.tailscale_connected_label.into());
    strings.set_tailscale_disconnected_label(copy.tailscale_disconnected_label.into());
    strings.set_tailscale_not_installed_label(copy.tailscale_not_installed_label.into());
    strings.set_tailscale_needs_login_label(copy.tailscale_needs_login_label.into());
    strings.set_tailscale_action_connect(copy.tailscale_action_connect.into());
    strings.set_tailscale_action_install(copy.tailscale_action_install.into());
    strings.set_tailscale_hint_devices(copy.tailscale_hint_devices.into());
}

fn make_library_counts(
    server_counts: Option<(i64, i64, i64)>,
    albums_len: usize,
    tracks_len: usize,
    artists_len: usize,
) -> LibraryCounts {
    match server_counts {
        Some((albums, tracks, artists)) => LibraryCounts {
            albums: albums.max(0) as usize,
            tracks: tracks.max(0) as usize,
            artists: artists.max(0) as usize,
            include_artists: true,
        },
        None => LibraryCounts {
            albums: albums_len,
            tracks: tracks_len,
            artists: artists_len,
            include_artists: false,
        },
    }
}

fn sync_summary(s: &mut SharedState) {
    s.library_summary = s
        .library_counts
        .as_ref()
        .map(|counts| i18n::format_library_summary(s.locale, *counts))
        .unwrap_or_default();
}

fn sync_subtitles(app: &App, s: &SharedState) {
    app.set_albums_subtitle(
        i18n::format_albums_subtitle(s.locale, s.connected, s.albums.len()).into(),
    );
    app.set_tracks_subtitle(i18n::format_tracks_subtitle(s.locale, "", s.tracks.len()).into());
    app.set_artists_subtitle(i18n::format_artists_subtitle(s.locale, s.artists.len()).into());
    let alb_matches = s.lib_ui.search_albums.len();
    let art_matches = s.lib_ui.search_artists.len();
    app.set_search_subtitle(
        if s.search_offline_fallback && !s.last_search_query.trim().is_empty() {
            i18n::format_search_offline_subtitle(
                s.locale,
                &s.last_search_query,
                s.search_tracks.len(),
                alb_matches,
                art_matches,
            )
        } else {
            i18n::format_search_subtitle(
                s.locale,
                &s.last_search_query,
                s.search_tracks.len(),
                alb_matches,
                art_matches,
            )
        }
        .into(),
    );
    app.set_devices_subtitle(i18n::format_devices_count(s.locale, s.devices.len()).into());
    app.set_devices_revoked_count(
        s.devices.iter().filter(|d| d.revoked_at.is_some()).count() as i32
    );
    app.set_playlists_subtitle(
        i18n::format_playlists_subtitle(s.locale, s.connected, s.playlist_ui.playlists.len())
            .into(),
    );
}

fn sync_library_folder_ui(app: &App, s: &SharedState) {
    app.set_library_indexed_dir(s.lib_ui.library_indexed_dir.clone().into());
    app.set_library_selected_dir(s.lib_ui.library_selected_dir.clone().into());
    app.set_library_folder_pending_scan(s.lib_ui.library_folder_pending_scan);
    app.set_library_folder_dirty(s.lib_ui.library_folder_dirty);
    app.set_library_folder_picking(s.lib_ui.library_folder_picking);
    app.set_library_folder_error(s.lib_ui.library_folder_error.clone().into());
}

fn parse_artists_input(raw: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for part in raw.replace(';', ",").split(',') {
        let trimmed = part.split_whitespace().collect::<Vec<_>>().join(" ");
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

fn parse_metadata_edit_inputs(
    locale: Locale,
    title: &str,
    artists_raw: &str,
    album: &str,
    year_raw: &str,
    genre_raw: &str,
    write_source_file: bool,
) -> Result<harmonia_shared::TrackMetadataEditRequest, String> {
    let title_clean = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let album_clean = album.split_whitespace().collect::<Vec<_>>().join(" ");
    let artists = parse_artists_input(artists_raw);
    if title_clean.is_empty() {
        return Err(match locale {
            Locale::Ru => "Название трека не может быть пустым.".to_string(),
            Locale::En => "Track title cannot be empty.".to_string(),
        });
    }
    if artists.is_empty() {
        return Err(match locale {
            Locale::Ru => "Укажите хотя бы одного исполнителя.".to_string(),
            Locale::En => "At least one artist is required.".to_string(),
        });
    }
    if album_clean.is_empty() {
        return Err(match locale {
            Locale::Ru => "Название альбома не может быть пустым.".to_string(),
            Locale::En => "Album title cannot be empty.".to_string(),
        });
    }

    let y_trim = year_raw.trim();
    let year = if y_trim.is_empty() {
        None
    } else {
        let parsed = y_trim.parse::<i32>().map_err(|_| match locale {
            Locale::Ru => "Год релиза должен быть четырёхзначным числом (1800–2100).".to_string(),
            Locale::En => "Release year must be a valid 4-digit year (1800–2100).".to_string(),
        })?;
        if !(1800..=2100).contains(&parsed) {
            return Err(match locale {
                Locale::Ru => "Год релиза должен быть в диапазоне 1800–2100.".to_string(),
                Locale::En => "Release year must be between 1800 and 2100.".to_string(),
            });
        }
        Some(parsed)
    };

    let genre_clean = genre_raw.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(harmonia_shared::TrackMetadataEditRequest {
        title: title_clean,
        artists,
        album: album_clean,
        year,
        genre: (!genre_clean.is_empty()).then_some(genre_clean),
        write_source_file,
    })
}

fn format_metadata_diff_summary(
    locale: Locale,
    base: &MetadataEditBaseline,
    title: &str,
    artists_raw: &str,
    album: &str,
    year_raw: &str,
    genre_raw: &str,
) -> String {
    let mut changed = Vec::new();
    if title.trim() != base.title.trim() {
        changed.push(match locale {
            Locale::Ru => "Название",
            Locale::En => "Title",
        });
    }
    if parse_artists_input(artists_raw) != parse_artists_input(&base.artists_csv) {
        changed.push(match locale {
            Locale::Ru => "Исполнители",
            Locale::En => "Artists",
        });
    }
    if album.trim() != base.album.trim() {
        changed.push(match locale {
            Locale::Ru => "Альбом",
            Locale::En => "Album",
        });
    }
    if year_raw.trim() != base.year.trim() {
        changed.push(match locale {
            Locale::Ru => "Год",
            Locale::En => "Year",
        });
    }
    if genre_raw.trim() != base.genre.trim() {
        changed.push(match locale {
            Locale::Ru => "Жанр",
            Locale::En => "Genre",
        });
    }
    if changed.is_empty() {
        return String::new();
    }
    match locale {
        Locale::Ru => format!("Изменённые поля: {}", changed.join(", ")),
        Locale::En => format!("Changed fields: {}", changed.join(", ")),
    }
}

fn compute_scan_progress_bar(st: &harmonia_shared::ScanProgressStatus) -> (bool, f32) {
    if st.active && st.stage == "reading_metadata" && st.files_discovered > 0 {
        let ratio = (st.files_processed as f32 / st.files_discovered as f32).clamp(0.0, 1.0);
        (true, ratio)
    } else {
        (false, 0.0)
    }
}

fn sync_scan_progress_ui(app: &App, s: &SharedState) {
    let st = &s.lib_ui.scan_status;
    let (measurable, ratio) = compute_scan_progress_bar(st);
    app.set_scan_active(st.active);
    app.set_scan_cancel_requested(st.cancel_requested);
    app.set_scan_stage_label(i18n::format_scan_status_line(s.locale, st).into());
    app.set_scan_has_measurable_progress(measurable);
    app.set_scan_progress_ratio(ratio);
    app.set_scan_errors_text(i18n::format_scan_errors_summary(s.locale, &st.errors).into());
}

fn start_background_scan_async(state: Arc<Mutex<SharedState>>, weak: slint::Weak<App>) {
    #[cfg(feature = "lite")]
    {
        run_lite_scan_async(state, weak, None);
        return;
    }
    let (client_opt, rt, already_polling) = {
        let mut s = state.lock().unwrap();
        if s.lib_ui.scan_status.active {
            return;
        }
        let client_opt = s.api_client();
        if client_opt.is_none() {
            return;
        }
        let already = s.lib_ui.scan_poll_active;
        s.lib_ui.scan_poll_active = true;
        s.lib_ui.scan_status.active = true;
        s.lib_ui.scan_status.stage = "discovering".to_string();
        s.lib_ui.scan_status.cancel_requested = false;
        if let Some(app_now) = weak.upgrade() {
            sync_scan_progress_ui(&app_now, &s);
        }
        (client_opt, s.runtime.clone(), already)
    };
    let Some(client) = client_opt else {
        return;
    };
    if already_polling {
        return;
    }

    rt.spawn(async move {
        match client.scan_start().await {
            Ok(initial_st) => {
                let is_active = initial_st.active;
                let state_ui = state.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut s = state_ui.lock().unwrap();
                    s.lib_ui.scan_status = initial_st;
                    if !is_active {
                        s.lib_ui.scan_poll_active = false;
                    }
                    sync_scan_progress_ui(&app, &s);
                });
                if !is_active {
                    refresh_library_async(state, weak, false);
                    return;
                }
            }
            Err(err) => {
                let state_ui = state.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut s = state_ui.lock().unwrap();
                    s.lib_ui.scan_poll_active = false;
                    s.lib_ui.scan_status.active = false;
                    s.lib_ui.scan_status.stage = "error".to_string();
                    s.lib_ui.scan_status.message = Some(err.to_string());
                    sync_scan_progress_ui(&app, &s);
                });
                return;
            }
        }

        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            match client.scan_status().await {
                Ok(st) => {
                    let finished = !st.active;
                    let state_ui = state.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let mut s = state_ui.lock().unwrap();
                        s.lib_ui.scan_status = st;
                        if finished {
                            s.lib_ui.scan_poll_active = false;
                        }
                        sync_scan_progress_ui(&app, &s);
                    });
                    if finished {
                        refresh_library_async(state, weak, false);
                        break;
                    }
                }
                Err(err) => {
                    let state_ui = state.clone();
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let mut s = state_ui.lock().unwrap();
                        s.lib_ui.scan_poll_active = false;
                        s.lib_ui.scan_status.active = false;
                        s.lib_ui.scan_status.stage = "error".to_string();
                        s.lib_ui.scan_status.message = Some(err.to_string());
                        sync_scan_progress_ui(&app, &s);
                    });
                    break;
                }
            }
        }
    });
}

fn submit_library_folder_change(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    trigger_scan: bool,
) {
    #[cfg(feature = "lite")]
    {
        let (selected_dir, art_dir, data_dir, prefs_path) = {
            let s = state.lock().unwrap();
            (
                s.lib_ui.library_selected_dir.clone(),
                s.art_cache_dir.clone(),
                s.lite_data_dir.clone(),
                s.prefs_path.clone(),
            )
        };
        if selected_dir.trim().is_empty() {
            return;
        }
        match folder_picker::validate_music_folder_local(&selected_dir, &[art_dir.as_path()]) {
            Ok(valid_path) => {
                let valid_str = valid_path.to_string_lossy().to_string();
                if let Some(ref prefs) = prefs_path {
                    let _ = i18n::save_library_folder_path(prefs, &valid_str);
                }
                {
                    let mut s = state.lock().unwrap();
                    s.lib_ui.library_selected_dir = valid_str.clone();
                    s.lib_ui.library_folder_error.clear();
                    if !trigger_scan {
                        s.lib_ui.library_indexed_dir = valid_str.clone();
                        s.lib_ui.library_folder_dirty = false;
                        s.lib_ui.library_folder_pending_scan = false;
                        let mut catalog = lite_library::load_catalog(&data_dir);
                        catalog.music_dir = Some(valid_str);
                        let _ = lite_library::save_catalog(&data_dir, &catalog);
                    }
                    if let Some(app_now) = weak.upgrade() {
                        sync_library_folder_ui(&app_now, &s);
                    }
                }
                if trigger_scan {
                    run_lite_scan_async(state, weak, Some(valid_path));
                }
            }
            Err(verr) => {
                let mut s = state.lock().unwrap();
                s.lib_ui.library_folder_error =
                    i18n::format_folder_validation_error(s.locale, &verr);
                if let Some(app_now) = weak.upgrade() {
                    sync_library_folder_ui(&app_now, &s);
                }
            }
        }
        return;
    }
    let (client_opt, selected_dir, needs_put, rt) = {
        let s = state.lock().unwrap();
        let needs_put = s.lib_ui.library_folder_dirty;
        (
            s.api_client(),
            s.lib_ui.library_selected_dir.clone(),
            needs_put,
            s.runtime.clone(),
        )
    };
    let Some(client) = client_opt else {
        return;
    };
    if selected_dir.trim().is_empty() {
        return;
    }

    if let Some(app_now) = weak.upgrade() {
        app_now.set_is_loading(true);
    }

    rt.spawn(async move {
        let put_res = if needs_put {
            Some(client.set_library_folder(&selected_dir).await)
        } else {
            None
        };

        let mut scan_ok = true;
        let state_ui = state.clone();
        let weak_ui = weak.clone();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let mut s = state_ui.lock().unwrap();
            match put_res {
                Some(Ok(cfg)) => {
                    s.lib_ui.library_folder_dirty = false;
                    s.lib_ui.apply_server_folder_config(&cfg);
                    if let Some(ref prefs) = s.prefs_path {
                        let _ = i18n::save_library_folder_path(prefs, &cfg.selected_dir);
                    }
                }
                Some(Err(err)) => {
                    s.lib_ui.library_folder_error = err.to_string();
                    scan_ok = false;
                }
                None => {}
            }
            sync_library_folder_ui(&app, &s);
            if !(scan_ok && trigger_scan) {
                app.set_is_loading(false);
            }
            drop(s);
            if scan_ok && trigger_scan {
                start_background_scan_async(state_ui, weak_ui);
            }
        });
    });
}

fn sync_albums_controls(app: &App, s: &SharedState) {
    app.set_album_sort_mode(s.lib_ui.album_sort_mode as i32);
    app.set_album_sort_desc(s.lib_ui.album_sort_dir.is_desc());
    app.set_album_grouped_mode(s.lib_ui.album_grouped_mode);
}

fn to_slint_rgb(c: RgbColor) -> slint::Color {
    slint::Color::from_rgb_u8(c.r, c.g, c.b)
}

fn to_slint_argb(alpha: u8, c: RgbColor) -> slint::Color {
    slint::Color::from_argb_u8(alpha, c.r, c.g, c.b)
}

fn sync_languages_ui(app: &App) {
    let items: Vec<LanguageOption> = SUPPORTED_LANGUAGES
        .iter()
        .map(|spec| LanguageOption {
            code: spec.code.into(),
            label: spec.native_name.into(),
        })
        .collect();
    app.set_available_languages(ModelRc::new(VecModel::from(items)));
}

pub fn apply_theme_to_desktop_window(app: &App, cfg: &CustomThemeConfig) {
    let tokens = derive_theme_tokens(cfg);
    let white = RgbColor::new(0xFF, 0xFF, 0xFF);
    let accent_hi = mix_rgb(
        tokens.accent_bright,
        if tokens.is_light {
            tokens.text_primary
        } else {
            white
        },
        0.20,
    );
    let glass_strong = mix_rgb(tokens.surface_hover, tokens.accent_deep, 0.14);
    let ambient_secondary = mix_rgb(tokens.surface_hover, tokens.accent_deep, 0.35);
    let theme = app.global::<HarmoniaTheme>();

    let surf_alpha = tokens.glass_surface_alpha;
    let float_alpha = tokens.glass_floating_alpha;
    let modal_alpha = tokens.glass_modal_alpha;
    let stage_alpha = if tokens.is_light {
        surf_alpha
    } else {
        float_alpha.max(0xB8)
    };

    theme.set_is_light(tokens.is_light);
    theme.set_material_mode(tokens.material.as_str().into());
    theme.set_blur_enabled(tokens.enable_blur);

    theme.set_bg_main(to_slint_rgb(tokens.bg_main));
    theme.set_ambient_glow_primary(to_slint_argb(
        if tokens.is_light { 0x0C } else { 0x18 },
        tokens.accent_primary,
    ));
    theme.set_ambient_glow_secondary(to_slint_argb(
        if tokens.is_light { 0x08 } else { 0x14 },
        ambient_secondary,
    ));
    theme.set_bg_sidebar(to_slint_rgb(tokens.bg_sidebar));
    theme.set_bg_secondary(to_slint_rgb(tokens.bg_secondary));
    theme.set_bg_topbar(to_slint_rgb(tokens.bg_sidebar));
    theme.set_bg_stage(to_slint_argb(stage_alpha, tokens.bg_stage));
    theme.set_titlebar_bg(to_slint_rgb(tokens.bg_sidebar));
    theme.set_titlebar_fg(to_slint_rgb(tokens.text_primary));
    theme.set_nav_background(to_slint_rgb(tokens.nav_background));
    theme.set_card_background(to_slint_rgb(tokens.card_background));
    theme.set_button_bg(to_slint_rgb(tokens.button_bg));
    theme.set_button_fg(to_slint_rgb(tokens.button_fg));
    theme.set_surface_card(to_slint_rgb(tokens.surface_card));
    theme.set_surface_secondary(to_slint_rgb(tokens.surface_secondary));
    theme.set_surface_elevated(to_slint_rgb(tokens.surface_elevated));
    theme.set_surface_hover(to_slint_rgb(tokens.surface_hover));
    theme.set_player_background(to_slint_rgb(tokens.player_background));
    theme.set_player_controls(to_slint_rgb(tokens.player_controls));
    theme.set_selection_background(to_slint_rgb(tokens.selection_background));

    theme.set_glass_subtle(to_slint_argb(
        if tokens.is_light { 0x0A } else { 0x08 },
        tokens.border_base,
    ));
    theme.set_glass_standard(to_slint_argb(surf_alpha, tokens.bg_stage));
    theme.set_glass_elevated(to_slint_argb(float_alpha, tokens.surface_elevated));
    theme.set_glass_hover(to_slint_argb(modal_alpha, tokens.surface_hover));
    theme.set_glass_strong(to_slint_argb(modal_alpha.max(0xD9), glass_strong));
    theme.set_glass_sidebar_bg(to_slint_argb(float_alpha, tokens.bg_sidebar));
    theme.set_glass_header_bg(to_slint_argb(float_alpha, tokens.bg_sidebar));
    theme.set_glass_floating_bg(to_slint_argb(float_alpha, tokens.surface_card));
    theme.set_glass_player_bg(to_slint_argb(float_alpha, tokens.player_background));
    theme.set_glass_modal_bg(to_slint_argb(modal_alpha, tokens.surface_card));
    theme.set_glass_popover_bg(to_slint_argb(modal_alpha, tokens.surface_card));
    theme.set_glass_card_bg(to_slint_argb(surf_alpha, tokens.surface_card));
    theme.set_glass_card_hover_bg(to_slint_argb(float_alpha, tokens.surface_hover));
    theme.set_glass_input_bg(to_slint_argb(
        if tokens.is_light { modal_alpha } else { 0xC4 },
        tokens.surface_secondary,
    ));
    theme.set_glass_input_focus_bg(to_slint_argb(modal_alpha.max(0xDC), tokens.surface_card));
    theme.set_glass_scrim(to_slint_argb(tokens.scrim_alpha, tokens.scrim_color));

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
    theme.set_divider(to_slint_argb(
        tokens.border_alpha_standard,
        tokens.border_base,
    ));

    theme.set_glass_rim_top(to_slint_argb(tokens.rim_alpha_top, tokens.rim_color));
    theme.set_glass_rim_modal(to_slint_argb(tokens.rim_alpha_modal, tokens.rim_color));
    theme.set_glass_rim_accent(to_slint_argb(
        tokens.accent_border_alpha,
        tokens.accent_primary,
    ));
    theme.set_glass_rim_tail(to_slint_argb(tokens.rim_alpha_tail, tokens.border_base));
    theme.set_glass_sheen_card(to_slint_argb(tokens.sheen_alpha_card, tokens.sheen_color));
    theme.set_glass_sheen_floating(to_slint_argb(
        tokens.sheen_alpha_floating,
        tokens.sheen_color,
    ));

    theme.set_inner_shadow_card(to_slint_argb(
        if tokens.is_light {
            tokens.rim_alpha_top.min(0x60)
        } else {
            0x16
        },
        tokens.rim_color,
    ));
    theme.set_inner_shadow_floating(to_slint_argb(
        if tokens.is_light {
            tokens.rim_alpha_modal.min(0x80)
        } else {
            0x24
        },
        tokens.rim_color,
    ));
    theme.set_inner_shadow_modal(to_slint_argb(
        if tokens.is_light {
            tokens.rim_alpha_modal.min(0x90)
        } else {
            0x2E
        },
        tokens.rim_color,
    ));
    theme.set_inner_shadow_recessed(to_slint_argb(
        if tokens.is_light { 0x18 } else { 0x48 },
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

    theme.set_text_primary(to_slint_rgb(tokens.text_primary));
    theme.set_text_secondary(to_slint_rgb(tokens.text_secondary));
    theme.set_text_muted(to_slint_rgb(tokens.text_muted));
    theme.set_text_disabled(to_slint_rgb(tokens.text_disabled));
    theme.set_text_on_accent(to_slint_rgb(tokens.text_on_accent));
    theme.set_icon_primary(to_slint_rgb(tokens.icon_primary));
    theme.set_icon_secondary(to_slint_rgb(tokens.icon_secondary));

    theme.set_accent_primary(to_slint_rgb(tokens.accent_primary));
    theme.set_accent_secondary(to_slint_rgb(tokens.accent_secondary));
    theme.set_accent_bright(to_slint_rgb(tokens.accent_bright));
    theme.set_accent_hover(to_slint_rgb(tokens.accent_bright));
    theme.set_accent_highlight(to_slint_rgb(accent_hi));
    theme.set_accent_deep(to_slint_rgb(tokens.accent_deep));
    theme.set_accent_pressed(to_slint_rgb(tokens.accent_deep));
    theme.set_accent_focus(to_slint_rgb(tokens.accent_bright));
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

    theme.set_status_success(to_slint_rgb(tokens.status_success));
    theme.set_status_success_bg(to_slint_argb(
        tokens.accent_subtle_alpha,
        tokens.status_success,
    ));
    theme.set_status_warning(to_slint_rgb(tokens.status_warning));
    theme.set_status_warning_bg(to_slint_argb(0x18, tokens.status_warning));
    theme.set_status_error(to_slint_rgb(tokens.status_error));
    theme.set_status_error_bg(to_slint_argb(0x18, tokens.status_error));
    theme.set_status_error_hover_bg(to_slint_argb(0x24, tokens.status_error));
    theme.set_status_error_press_bg(to_slint_argb(0x30, tokens.status_error));
    theme.set_status_error_border(to_slint_argb(0x42, tokens.status_error));
    window_chrome::sync_window_theme(tokens.is_light);
}

fn spawn_persist_theme_prefs(
    rt: Arc<tokio::runtime::Runtime>,
    path: PathBuf,
    prefs: ThemePreferences,
) {
    rt.spawn_blocking(move || {
        if let Err(e) = i18n::save_theme_prefs(&path, &prefs) {
            eprintln!("Failed to persist theme preferences: {}", e);
        }
    });
}

fn spawn_persist_playback_prefs(
    rt: Arc<tokio::runtime::Runtime>,
    path: PathBuf,
    shuffle: bool,
    repeat_mode: RepeatMode,
) {
    rt.spawn_blocking(move || {
        if let Err(e) = i18n::save_playback_prefs(&path, shuffle, repeat_mode) {
            eprintln!("Failed to persist playback preferences: {}", e);
        }
    });
}

pub fn apply_motion_to_desktop_window(app: &App, reduced_motion: bool) {
    let spec = MotionSpec::resolve(reduced_motion);
    let theme = app.global::<HarmoniaTheme>();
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
    theme.set_dur_icon(spec.state_ms as i64);
    theme.set_dur_card(spec.popover_ms as i64);
    theme.set_dur_nav(spec.popover_ms as i64);
    theme.set_dur_panel(spec.screen_ms as i64);
    theme.set_dur_page(spec.screen_ms as i64);
    theme.set_motion_slide_sm(spec.slide_sm_px);
    theme.set_motion_slide_md(spec.slide_md_px);
    theme.set_motion_sheet_offset(spec.sheet_offset_px);
    theme.set_motion_enable_scale(spec.enable_scale);
    app.set_effective_reduced_motion(spec.reduced_motion);
}

fn sync_theme_ui(app: &App, s: &SharedState, sync_hex: bool, sync_rgb: bool) {
    let ed = &s.theme_ui.editor;
    apply_theme_to_desktop_window(app, &ed.preview);
    if s.theme_ui.blur_forced_off {
        app.global::<HarmoniaTheme>().set_blur_enabled(false);
    }
    let effective_rm = ed.effective_reduced_motion(s.theme_ui.os_reduced_motion);
    apply_motion_to_desktop_window(app, effective_rm);

    app.set_appearance_mode(ed.prefs.appearance_mode.as_str().into());
    app.set_reduced_motion_mode(match ed.prefs.reduced_motion_override {
        Some(true) => "on".into(),
        Some(false) => "off".into(),
        None => "system".into(),
    });

    let active_rgb = ed.active_slot_color();
    let (h, sat, val) = rgb_to_hsv(active_rgb);
    let (hsl_h, hsl_s, hsl_l) = rgb_to_hsl(active_rgb);
    let pure_hue = hsv_to_rgb(h, 1.0, 1.0);

    app.set_theme_target(ed.target.as_str().into());
    app.set_theme_active_slot_id(ed.active_slot.as_str().into());
    app.set_theme_picker_h(h);
    app.set_theme_picker_s(sat);
    app.set_theme_picker_v(val);
    app.set_theme_picker_hue_color(to_slint_rgb(pure_hue));
    app.set_theme_preview_swatch(to_slint_rgb(active_rgb));
    app.set_theme_dirty(ed.dirty);
    app.set_theme_error(s.theme_ui.error.clone().into());
    app.set_theme_allow_low_contrast(ed.preview.allow_low_contrast);
    app.set_theme_active_palette_id(ed.prefs.active.id.clone().into());
    app.set_theme_active_palette_is_builtin(
        harmonia_shared::theme::builtin_theme_presets()
            .iter()
            .any(|p| p.id == ed.prefs.active.id),
    );

    if sync_hex {
        app.set_theme_hex_input(active_rgb.to_hex().into());
    }
    if sync_rgb {
        app.set_theme_rgb_r(active_rgb.r.to_string().into());
        app.set_theme_rgb_g(active_rgb.g.to_string().into());
        app.set_theme_rgb_b(active_rgb.b.to_string().into());
        app.set_theme_hsl_h((hsl_h.round() as i32).to_string().into());
        app.set_theme_hsl_s(((hsl_s * 100.0).round() as i32).to_string().into());
        app.set_theme_hsl_l(((hsl_l * 100.0).round() as i32).to_string().into());
    }

    let preview_tokens = derive_theme_tokens(&ed.preview);
    let slot_items: Vec<ThemeColorSlotItem> = ThemeColorSlot::ALL
        .iter()
        .map(|&slot| {
            let color = match slot {
                ThemeColorSlot::BgMain => preview_tokens.bg_main,
                ThemeColorSlot::BgSecondary => preview_tokens.bg_secondary,
                ThemeColorSlot::SurfacePrimary => preview_tokens.surface_card,
                ThemeColorSlot::SurfaceSecondary => preview_tokens.surface_secondary,
                ThemeColorSlot::SurfaceElevated => preview_tokens.surface_elevated,
                ThemeColorSlot::TextPrimary => preview_tokens.text_primary,
                ThemeColorSlot::TextSecondary => preview_tokens.text_secondary,
                ThemeColorSlot::TextMuted => preview_tokens.text_muted,
                ThemeColorSlot::AccentPrimary => preview_tokens.accent_primary,
                ThemeColorSlot::AccentSecondary => preview_tokens.accent_secondary,
                ThemeColorSlot::ButtonBg => preview_tokens.button_bg,
                ThemeColorSlot::ButtonFg => preview_tokens.button_fg,
                ThemeColorSlot::IconPrimary => preview_tokens.icon_primary,
                ThemeColorSlot::IconSecondary => preview_tokens.icon_secondary,
                ThemeColorSlot::Border => preview_tokens.border_base,
                ThemeColorSlot::Divider => preview_tokens.border_base,
                ThemeColorSlot::PlayerBackground => preview_tokens.player_background,
                ThemeColorSlot::PlayerControls => preview_tokens.player_controls,
                ThemeColorSlot::SelectionHover => preview_tokens.selection_background,
                ThemeColorSlot::NavBackground => preview_tokens.nav_background,
                ThemeColorSlot::CardBackground => preview_tokens.card_background,
            };
            ThemeColorSlotItem {
                id: slot.as_str().into(),
                label: i18n::theme_slot_label(s.locale, slot).into(),
                hex: color.to_hex().into(),
                swatch: to_slint_rgb(color),
                has_override: ed.preview.overrides.get(slot).is_some(),
            }
        })
        .collect();
    app.set_theme_slots(ModelRc::new(VecModel::from(slot_items)));

    let report = ed.contrast_report();
    app.set_theme_contrast_summary(
        format!(
            "T/BG {:.1}:1 · 2nd {:.1}:1 · Btn {:.1}:1 · Ply {:.1}:1",
            report.text_bg_ratio,
            report.secondary_text_ratio,
            report.button_ratio,
            report.player_ratio
        )
        .into(),
    );
    let issue_items: Vec<ContrastIssueItem> = report
        .issues
        .iter()
        .map(|iss| ContrastIssueItem {
            slot_id: iss.slot.as_str().into(),
            pair_label: i18n::theme_slot_label(s.locale, iss.slot).into(),
            ratio_label: format!("{:.1}:1 / {:.1}:1", iss.ratio, iss.required_ratio).into(),
            severity: match iss.severity {
                ContrastSeverity::Error => "error",
                ContrastSeverity::Warning => "warning",
            }
            .into(),
            suggested_hex: iss.suggested_color.to_hex().into(),
            suggested_color: to_slint_rgb(iss.suggested_color),
            fg_color: to_slint_rgb(iss.fg),
            bg_color: to_slint_rgb(iss.bg),
        })
        .collect();
    app.set_theme_contrast_issues(ModelRc::new(VecModel::from(issue_items)));

    let copy = i18n::ui_copy(s.locale);
    let palettes: Vec<ThemePaletteItem> = ed
        .all_palettes()
        .into_iter()
        .map(|(p, is_builtin)| {
            let derived = derive_theme_tokens(&p);
            let (localized_name, description) = match p.id.as_str() {
                "default" => (
                    copy.theme_preset_default_name,
                    copy.theme_preset_default_desc,
                ),
                "soft_white" => (
                    copy.theme_preset_soft_white_name,
                    copy.theme_preset_soft_white_desc,
                ),
                "pearl" => (copy.theme_preset_pearl_name, copy.theme_preset_pearl_desc),
                "pure_white" => (
                    copy.theme_preset_pure_white_name,
                    copy.theme_preset_pure_white_desc,
                ),
                "soft_light" => (
                    copy.theme_preset_soft_light_name,
                    copy.theme_preset_soft_light_desc,
                ),
                "light_glass" => (
                    copy.theme_preset_light_glass_name,
                    copy.theme_preset_light_glass_desc,
                ),
                _ => (p.name.as_str(), ""),
            };
            ThemePaletteItem {
                id: p.id.clone().into(),
                name: localized_name.into(),
                description: description.into(),
                accent_hex: p.accent.to_hex().into(),
                bg_hex: p.background.to_hex().into(),
                accent_color: to_slint_rgb(derived.accent_primary),
                bg_color: to_slint_rgb(derived.bg_main),
                surface_color: to_slint_rgb(derived.surface_card),
                text_color: to_slint_rgb(derived.text_primary),
                is_light: derived.is_light,
                material_mode: derived.material.as_str().into(),
                is_builtin,
                is_active: p.id == ed.prefs.active.id && !ed.dirty,
            }
        })
        .collect();
    app.set_theme_palettes(ModelRc::new(VecModel::from(palettes)));
}

fn apply_localization(app: &App, s: &SharedState) {
    apply_ui_copy(app, s.locale);
    app.set_current_locale(s.locale.code().into());
    app.set_status_text(i18n::format_status_text(s.locale, &s.status_state).into());
    app.set_pairing_status(i18n::format_pairing_status(s.locale, &s.pairing_state).into());
    app.set_library_summary(s.library_summary.clone().into());
    sync_subtitles(app, s);
    sync_tailscale_ui(app, s);
    sync_pairing_warning_ui(app, s);
    sync_approval_handoff_ui(app, s);
    sync_library_folder_ui(app, s);
    sync_scan_progress_ui(app, s);
    sync_albums_controls(app, s);
}

fn sync_tailscale_ui(app: &App, s: &SharedState) {
    let copy = i18n::ui_copy(s.locale);
    let ts = &s.tailscale_status;
    let status_text = if !ts.installed {
        copy.tailscale_not_installed_label
    } else if ts.connected {
        copy.tailscale_connected_label
    } else if ts.backend_state == "NeedsLogin" {
        copy.tailscale_needs_login_label
    } else {
        copy.tailscale_disconnected_label
    };
    let address = ts
        .preferred_address()
        .or(s.server_magic_dns.as_deref())
        .unwrap_or("")
        .to_string();
    let action_label = if !ts.installed {
        copy.tailscale_action_install
    } else if !ts.connected {
        copy.tailscale_action_connect
    } else {
        ""
    };
    app.set_tailscale_installed(ts.installed);
    app.set_tailscale_connected(ts.connected);
    app.set_tailscale_status_text(status_text.into());
    app.set_tailscale_address(address.into());
    app.set_tailscale_action_label(action_label.into());
}

fn sync_pairing_warning_ui(app: &App, s: &SharedState) {
    let http_port = url::Url::parse(&s.server_url)
        .ok()
        .and_then(|u| u.port())
        .unwrap_or(8083);
    let local_ts = if s.tailscale_status.connected {
        s.tailscale_status
            .preferred_address()
            .map(|addr| (addr, http_port))
    } else {
        None
    };
    let warning = match pairing::resolve_pairing_qr_endpoints(
        &s.pairing_server_url,
        &s.server_url,
        &s.server_advertised_endpoints,
        local_ts,
        s.locale,
    ) {
        Ok(_) => String::new(),
        Err(err) => err.message().to_string(),
    };
    app.set_pairing_qr_warning(warning.into());
}

fn sync_approval_handoff_ui(app: &App, s: &SharedState) {
    let now = Utc::now();
    if let Some(ref handoff) = s.approval_handoff.active {
        let secs = handoff.remaining_seconds(now);
        app.set_approval_device_id(handoff.device_id.clone().into());
        app.set_approval_capability(handoff.capability().into());
        app.set_approval_countdown(s.approval_handoff.countdown_label(s.locale, now).into());
        app.set_approval_expiring_soon(secs <= 15);
        app.set_approval_copied(s.approval_handoff.copied);
    } else {
        app.set_approval_device_id("".into());
        app.set_approval_capability("".into());
        app.set_approval_countdown("".into());
        app.set_approval_expiring_soon(false);
        app.set_approval_copied(false);
    }
}

fn start_desktop_ws_sync(state: Arc<Mutex<SharedState>>, weak: slint::Weak<App>) {
    if cfg!(feature = "lite") {
        return;
    }
    let (rt, url, token) = {
        let s = state.lock().unwrap();
        (s.runtime.clone(), s.server_url.clone(), s.token.clone())
    };
    let state_for_ws = state.clone();
    let weak_for_ws = weak.clone();
    let rt_handle = rt.handle().clone();

    let res = {
        let mut s = state.lock().unwrap();
        s.ws_sync.restart(&rt_handle, url, token, move |msg| {
            let state_cb = state_for_ws.clone();
            let weak_cb = weak_for_ws.clone();
            match msg {
                SyncMessage::Connected { revision } => {
                    let need_refresh = {
                        let mut s = state_cb.lock().unwrap();
                        let prev = s.revision_tracker.last_revision();
                        s.revision_tracker.set_revision(revision);
                        revision > prev
                    };
                    let weak_ui = weak_cb.clone();
                    let _ = weak_cb.upgrade_in_event_loop(move |app| {
                        let mut s = state_cb.lock().unwrap();
                        set_status(&app, &mut s, StatusState::LiveSync(revision));
                        if need_refresh {
                            drop(s);
                            refresh_library_async(state_cb, weak_ui, false);
                        }
                    });
                }
                SyncMessage::Event(ev) => {
                    let (apply, is_device_event, is_playlist_event) = {
                        let mut s = state_cb.lock().unwrap();
                        let apply = s.revision_tracker.should_apply(&ev);
                        let is_dev =
                            ev.r#type.starts_with("pairing") || ev.r#type.starts_with("device");
                        let is_pl = ev.r#type.starts_with("playlist.");
                        (apply, is_dev, is_pl)
                    };
                    if apply {
                        if is_device_event {
                            refresh_devices_async(state_cb, weak_cb);
                        } else if is_playlist_event {
                            refresh_playlists_async(state_cb, weak_cb);
                        } else {
                            refresh_library_async(state_cb, weak_cb, false);
                        }
                    }
                }
                SyncMessage::Disconnected(reason) => {
                    let _ = weak_cb.upgrade_in_event_loop(move |app| {
                        let mut s = state_cb.lock().unwrap();
                        if reason == "unauthorized" {
                            s.ws_sync.stop();
                            s.connected = false;
                            app.set_connection_state("error".into());
                            set_status(
                                &app,
                                &mut s,
                                StatusState::AuthError("401 Unauthorized".into()),
                            );
                        } else if s.connected
                            && matches!(
                                s.status_state,
                                StatusState::Connected | StatusState::LiveSync(_)
                            )
                        {
                            set_status(&app, &mut s, StatusState::WsReconnecting);
                        }
                    });
                }
            }
        })
    };

    if let Err(sync::WsBuildError::UnsupportedTls) = res {
        let _ = weak.upgrade_in_event_loop(move |app| {
            let mut s = state.lock().unwrap();
            set_status(&app, &mut s, StatusState::UnsupportedTls);
        });
    }
}

fn set_status(app: &App, s: &mut SharedState, status: StatusState) {
    s.status_state = status;
    app.set_status_text(i18n::format_status_text(s.locale, &s.status_state).into());
}

fn set_pairing(app: &App, s: &mut SharedState, pairing: PairingState) {
    s.pairing_state = pairing;
    app.set_pairing_status(i18n::format_pairing_status(s.locale, &s.pairing_state).into());
}

const DESKTOP_ART_MAX_DIM: u32 = 192;
const DESKTOP_ART_CACHE_MAX_ENTRIES: usize = 512;
const DESKTOP_ART_PREFETCH_BATCH: usize = 32;

static ART_PREFETCH_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static ART_LRU_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    static DESKTOP_ART_CACHE: std::cell::RefCell<HashMap<String, (PathBuf, u64, u64, slint::Image)>> =
        std::cell::RefCell::new(HashMap::new());
    static DESKTOP_ART_FAILED: std::cell::RefCell<HashMap<String, (PathBuf, u64)>> =
        std::cell::RefCell::new(HashMap::new());
}

fn next_art_lru_seq() -> u64 {
    ART_LRU_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn evict_desktop_art_cache_if_needed(
    cache: &mut HashMap<String, (PathBuf, u64, u64, slint::Image)>,
) {
    while cache.len() > DESKTOP_ART_CACHE_MAX_ENTRIES {
        let oldest_key = cache
            .iter()
            .min_by_key(|(_, (_, _, seq, _))| *seq)
            .map(|(k, _)| k.clone());
        match oldest_key {
            Some(k) => {
                cache.remove(&k);
            }
            None => break,
        }
    }
}

/// Aspect-preserving bilinear downscale so high-res covers (e.g. 1200x1200 = 5.5 MB RGBA)
/// are stored as compact thumbnails (<= 256x256 = 256 KB RGBA — >21x less RAM & texture memory).
fn downscale_rgba_fit(
    buf: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
    max_dim: u32,
) -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    let src_w = buf.width();
    let src_h = buf.height();
    if src_w == 0 || src_h == 0 || (src_w <= max_dim && src_h <= max_dim) {
        return buf;
    }
    let (dst_w, dst_h) = if src_w >= src_h {
        let h = ((src_h as u64 * max_dim as u64 + (src_w as u64 / 2)) / src_w as u64).max(1) as u32;
        (max_dim, h)
    } else {
        let w = ((src_w as u64 * max_dim as u64 + (src_h as u64 / 2)) / src_h as u64).max(1) as u32;
        (w, max_dim)
    };

    let src = buf.as_bytes();
    let mut dst_buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(dst_w, dst_h);
    let dst = dst_buf.make_mut_bytes();
    let src_w_usize = src_w as usize;
    let src_h_usize = src_h as usize;
    let dst_w_usize = dst_w as usize;
    let dst_h_usize = dst_h as usize;

    // Area-averaged box downscale for crisp, alias-free thumbnails in O(src_pixels).
    for dy in 0..dst_h_usize {
        let y0 = (dy * src_h_usize) / dst_h_usize;
        let y1 = (((dy + 1) * src_h_usize) / dst_h_usize)
            .max(y0 + 1)
            .min(src_h_usize);
        for dx in 0..dst_w_usize {
            let x0 = (dx * src_w_usize) / dst_w_usize;
            let x1 = (((dx + 1) * src_w_usize) / dst_w_usize)
                .max(x0 + 1)
                .min(src_w_usize);
            let mut r_sum: u64 = 0;
            let mut g_sum: u64 = 0;
            let mut b_sum: u64 = 0;
            let mut a_sum: u64 = 0;
            let mut count: u64 = 0;
            for sy in y0..y1 {
                let row_off = sy * src_w_usize * 4;
                for sx in x0..x1 {
                    let off = row_off + sx * 4;
                    r_sum += src[off] as u64;
                    g_sum += src[off + 1] as u64;
                    b_sum += src[off + 2] as u64;
                    a_sum += src[off + 3] as u64;
                    count += 1;
                }
            }
            let d_off = (dy * dst_w_usize + dx) * 4;
            let half = count / 2;
            dst[d_off] = ((r_sum + half) / count) as u8;
            dst[d_off + 1] = ((g_sum + half) / count) as u8;
            dst[d_off + 2] = ((b_sum + half) / count) as u8;
            dst[d_off + 3] = ((a_sum + half) / count) as u8;
        }
    }
    dst_buf
}

fn decode_downscaled_art_rgba(
    path: &std::path::Path,
    max_dim: u32,
) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    let bytes = std::fs::read(path).ok()?;
    let img = slint::Image::load_from_data(&bytes, None).ok()?;
    drop(bytes);
    let raw_buf = img.to_rgba8()?;
    drop(img);
    Some(downscale_rgba_fit(raw_buf, max_dim))
}

fn load_or_get_cached_art_image(s: &SharedState, album_id: &str) -> Option<slint::Image> {
    let path = s.artwork_paths.get(album_id)?.clone();
    let ver = s.artwork_versions.get(album_id).copied().unwrap_or(0);
    let seq = next_art_lru_seq();
    if let Some(img) = DESKTOP_ART_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some((p, v, last_seq, img)) = cache.get_mut(album_id) {
            if *p == path && *v == ver {
                *last_seq = seq;
                return Some(img.clone());
            }
        }
        None
    }) {
        return Some(img);
    }
    // Non-blocking cache miss: enqueue background decode on the Tokio worker pool
    // instead of stalling the UI thread with synchronous PNG/JPG decoding.
    static INFLIGHT_ART_DECODES: std::sync::OnceLock<
        Mutex<std::collections::HashSet<(String, u64)>>,
    > = std::sync::OnceLock::new();
    let key = (album_id.to_string(), ver);
    let set = INFLIGHT_ART_DECODES.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    let should_spawn = set
        .lock()
        .map(|mut g| g.insert(key.clone()))
        .unwrap_or(false);
    if should_spawn {
        let album_id_owned = album_id.to_string();
        s.runtime.spawn_blocking(move || {
            let decoded = decode_downscaled_art_rgba(&path, DESKTOP_ART_MAX_DIM);
            if let Ok(mut g) = set.lock() {
                g.remove(&key);
            }
            if let Some(buf) = decoded {
                let _ = slint::invoke_from_event_loop(move || {
                    let img = slint::Image::from_rgba8(buf);
                    let seq_now = next_art_lru_seq();
                    DESKTOP_ART_CACHE.with(|cell| {
                        let mut cache = cell.borrow_mut();
                        cache.insert(album_id_owned, (path, ver, seq_now, img));
                        evict_desktop_art_cache_if_needed(&mut cache);
                    });
                });
            }
        });
    }
    None
}

fn load_art_images(s: &SharedState) -> HashMap<String, slint::Image> {
    let mut map = HashMap::new();
    DESKTOP_ART_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.retain(|id, (p, v, _, _)| {
            s.artwork_paths.get(id) == Some(p)
                && s.artwork_versions.get(id).copied().unwrap_or(0) == *v
        });
        map.reserve(cache.len());
        for (id, path) in &s.artwork_paths {
            let ver = s.artwork_versions.get(id).copied().unwrap_or(0);
            if let Some((cached_path, cached_ver, _, img)) = cache.get(id) {
                if cached_path == path && *cached_ver == ver {
                    map.insert(id.clone(), img.clone());
                }
            }
        }
    });
    map
}

/// Decodes artwork misses off the UI thread in bounded, downscaled batches with
/// single-flight deduplication so transient decode memory stays small (~5 MB peak)
/// and every active catalog album & playlist cover loads cleanly (up to 512 covers).
fn prefetch_missing_art_images(app: &App, state: Arc<Mutex<SharedState>>, s: &SharedState) {
    if ART_PREFETCH_IN_FLIGHT.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let mut ordered_keys: Vec<String> =
        Vec::with_capacity(s.albums.len() + s.playlist_ui.playlists.len());
    let mut seen_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (al, _) in sort_albums_for_view(s) {
        let key = al.id.to_string();
        if s.artwork_paths.contains_key(&key) && seen_keys.insert(key.clone()) {
            ordered_keys.push(key);
        }
    }
    for pl in &s.playlist_ui.playlists {
        let key = playlist_art_cache_key(&pl.id.to_string());
        if s.artwork_paths.contains_key(&key) && seen_keys.insert(key.clone()) {
            ordered_keys.push(key);
        }
    }
    for tr in &s.tracks {
        let key = tr.album_id.to_string();
        if s.artwork_paths.contains_key(&key) && seen_keys.insert(key.clone()) {
            ordered_keys.push(key);
        }
    }
    if let Some(ref cur) = s.current_track {
        let key = cur.album_id.to_string();
        if s.artwork_paths.contains_key(&key) && seen_keys.insert(key.clone()) {
            ordered_keys.push(key);
        }
    }

    let mut misses: Vec<(String, PathBuf, u64)> = Vec::new();
    let mut cached_count = 0usize;
    DESKTOP_ART_CACHE.with(|cell| {
        let cache = cell.borrow();
        cached_count = cache.len();
        if cached_count >= DESKTOP_ART_CACHE_MAX_ENTRIES {
            return;
        }
        let budget = (DESKTOP_ART_CACHE_MAX_ENTRIES - cached_count).min(DESKTOP_ART_PREFETCH_BATCH);
        DESKTOP_ART_FAILED.with(|failed_cell| {
            let mut failed = failed_cell.borrow_mut();
            failed.retain(|id, (p, v)| {
                s.artwork_paths.get(id) == Some(p)
                    && s.artwork_versions.get(id).copied().unwrap_or(0) == *v
            });
            for id in &ordered_keys {
                if misses.len() >= budget {
                    break;
                }
                let Some(path) = s.artwork_paths.get(id) else {
                    continue;
                };
                let ver = s.artwork_versions.get(id).copied().unwrap_or(0);
                let cached = cache
                    .get(id)
                    .map(|(p, v, _, _)| p == path && *v == ver)
                    .unwrap_or(false);
                let previously_failed = failed
                    .get(id)
                    .map(|(p, v)| p == path && *v == ver)
                    .unwrap_or(false);
                if !cached && !previously_failed {
                    misses.push((id.clone(), path.clone(), ver));
                }
            }
        });
    });
    if misses.is_empty() {
        return;
    }
    if ART_PREFETCH_IN_FLIGHT
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let mut decoded: Vec<(
            String,
            PathBuf,
            u64,
            slint::SharedPixelBuffer<slint::Rgba8Pixel>,
        )> = Vec::with_capacity(misses.len());
        let mut failed: Vec<(String, PathBuf, u64)> = Vec::new();
        for (id, path, ver) in misses {
            match decode_downscaled_art_rgba(&path, DESKTOP_ART_MAX_DIM) {
                Some(buf) => decoded.push((id, path, ver, buf)),
                None => failed.push((id, path, ver)),
            }
        }
        let posted = weak.upgrade_in_event_loop(move |app| {
            ART_PREFETCH_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release);
            let mut inserted = false;
            let had_failed = !failed.is_empty();
            {
                let s = state.lock().unwrap();
                if had_failed {
                    DESKTOP_ART_FAILED.with(|failed_cell| {
                        let mut f = failed_cell.borrow_mut();
                        for (id, path, ver) in failed {
                            if s.artwork_paths.get(&id) == Some(&path)
                                && s.artwork_versions.get(&id).copied().unwrap_or(0) == ver
                            {
                                f.insert(id, (path, ver));
                            }
                        }
                    });
                }
                DESKTOP_ART_CACHE.with(|cell| {
                    let mut cache = cell.borrow_mut();
                    for (id, path, ver, buf) in decoded {
                        if s.artwork_paths.get(&id) != Some(&path)
                            || s.artwork_versions.get(&id).copied().unwrap_or(0) != ver
                        {
                            continue;
                        }
                        let img = slint::Image::from_rgba8(buf);
                        cache.insert(id, (path, ver, next_art_lru_seq(), img));
                        inserted = true;
                    }
                    evict_desktop_art_cache_if_needed(&mut cache);
                });
                if inserted {
                    sync_all_models(&app, state.clone(), &s);
                } else if had_failed {
                    prefetch_missing_art_images(&app, state.clone(), &s);
                }
            }
        });
        if posted.is_err() {
            ART_PREFETCH_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release);
        }
    });
}

fn sync_recent_tracks_only(app: &App, s: &SharedState) {
    let current_id = s
        .current_track
        .as_ref()
        .map(|t| t.id.to_string())
        .unwrap_or_default();
    let mut recent_arts = HashMap::new();
    let recent_tracks: Vec<TrackItem> = s
        .recent_track_ids
        .iter()
        .filter_map(|rid| {
            Uuid::parse_str(rid)
                .ok()
                .and_then(|uid| s.tracks.iter().find(|t| t.id == uid))
        })
        .take(6)
        .map(|t| {
            let alb_key = t.album_id.to_string();
            if !recent_arts.contains_key(&alb_key) {
                if let Some(img) = load_or_get_cached_art_image(s, &alb_key) {
                    recent_arts.insert(alb_key.clone(), img);
                }
            }
            build_track_item(t, s, &current_id, &recent_arts)
        })
        .collect();
    app.set_recent_tracks(ModelRc::new(VecModel::from(recent_tracks)));
}

fn sync_all_models(app: &App, state: Arc<Mutex<SharedState>>, s: &SharedState) {
    let arts = load_art_images(s);
    app.set_library_summary(s.library_summary.clone().into());
    sync_home_models(app, s, &arts);
    sync_albums_model_with_arts(app, s, &arts);
    sync_artists_model_with_arts(app, s, &arts);
    sync_tracks_model(app, s, &arts);
    sync_search_models_with_arts(app, s, &arts);
    sync_selected_album_with_arts(app, s, &arts);
    sync_selected_artist_with_arts(app, s, &arts);
    sync_playlists_models(app, s, &arts);
    sync_queue_model(app, s);
    sync_devices_models(app, s);
    sync_now_playing_artwork(app, s);
    // Bulk decode of not-yet-cached covers happens off the UI thread; the
    // posted callback re-runs this sync once DESKTOP_ART_CACHE is populated.
    prefetch_missing_art_images(app, state, s);
}

fn sync_home_models(app: &App, s: &SharedState, arts: &HashMap<String, slint::Image>) {
    let mut sorted_albums: Vec<&Album> = s.albums.iter().collect();
    sorted_albums.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let recent_albums: Vec<AlbumItem> = sorted_albums
        .iter()
        .take(6)
        .map(|a| build_album_item(a, s, arts))
        .collect();
    let quick_albums: Vec<AlbumItem> = sorted_albums
        .iter()
        .take(3)
        .map(|a| build_album_item(a, s, arts))
        .collect();

    let current_id = s
        .current_track
        .as_ref()
        .map(|t| t.id.to_string())
        .unwrap_or_default();
    let recent_tracks: Vec<TrackItem> = s
        .recent_track_ids
        .iter()
        .filter_map(|rid| s.tracks.iter().find(|t| t.id.to_string() == *rid))
        .take(6)
        .map(|t| build_track_item(t, s, &current_id, arts))
        .collect();

    app.set_recent_albums(ModelRc::new(VecModel::from(recent_albums)));
    app.set_quick_albums(ModelRc::new(VecModel::from(quick_albums)));
    app.set_recent_tracks(ModelRc::new(VecModel::from(recent_tracks)));
}

fn sync_search_models(app: &App, s: &SharedState) {
    let arts = load_art_images(s);
    sync_search_models_with_arts(app, s, &arts);
}

#[derive(Debug, Clone)]
struct BestSearchDisplay {
    kind: String,
    id: String,
    title: String,
    subtitle: String,
    artwork: slint::Image,
    has_artwork: bool,
}

impl Default for BestSearchDisplay {
    fn default() -> Self {
        Self {
            kind: String::new(),
            id: String::new(),
            title: String::new(),
            subtitle: String::new(),
            artwork: slint::Image::default(),
            has_artwork: false,
        }
    }
}

fn build_search_best_display(
    s: &SharedState,
    arts: &HashMap<String, slint::Image>,
) -> BestSearchDisplay {
    let Some(best) = s.lib_ui.search_best.as_ref() else {
        return BestSearchDisplay::default();
    };
    let copy = i18n::ui_copy(s.locale);
    match best {
        BestSearchResult::Artist(ar) => {
            let item = build_artist_item(ar, s, arts);
            BestSearchDisplay {
                kind: "artist".to_string(),
                id: item.id.into(),
                title: item.name.into(),
                subtitle: item.stats_label.into(),
                artwork: item.artwork,
                has_artwork: item.has_artwork,
            }
        }
        BestSearchResult::Album(al) => {
            let item = build_album_item(al, s, arts);
            let mut parts: Vec<String> = Vec::new();
            let artist_str: String = item.artist.into();
            if artist_str.trim().is_empty() {
                parts.push(copy.unknown_artist.to_string());
            } else {
                parts.push(artist_str);
            }
            let year_str: String = item.year_label.into();
            if !year_str.trim().is_empty() {
                parts.push(year_str);
            }
            let tracks_str: String = item.track_count_label.into();
            if !tracks_str.trim().is_empty() {
                parts.push(tracks_str);
            }
            BestSearchDisplay {
                kind: "album".to_string(),
                id: item.id.into(),
                title: item.title.into(),
                subtitle: parts.join(" · "),
                artwork: item.artwork,
                has_artwork: item.has_artwork,
            }
        }
        BestSearchResult::Track(tr) => {
            let current_id = s
                .current_track
                .as_ref()
                .map(|t| t.id.to_string())
                .unwrap_or_default();
            let item = build_track_item(tr, s, &current_id, arts);
            let artist_str: String = item.artist.into();
            let album_str: String = item.album.into();
            let artist_disp = if artist_str.trim().is_empty() {
                copy.unknown_artist.to_string()
            } else {
                artist_str
            };
            let subtitle = if album_str.trim().is_empty() {
                artist_disp
            } else {
                format!("{artist_disp} · {album_str}")
            };
            BestSearchDisplay {
                kind: "track".to_string(),
                id: item.id.into(),
                title: item.title.into(),
                subtitle,
                artwork: item.artwork,
                has_artwork: item.has_artwork,
            }
        }
    }
}

fn sync_search_models_with_arts(app: &App, s: &SharedState, arts: &HashMap<String, slint::Image>) {
    let current_id = s
        .current_track
        .as_ref()
        .map(|t| t.id.to_string())
        .unwrap_or_default();
    let best = build_search_best_display(s, arts);
    app.set_search_best_kind(best.kind.into());
    app.set_search_best_id(best.id.into());
    app.set_search_best_title(best.title.into());
    app.set_search_best_subtitle(best.subtitle.into());
    app.set_search_best_artwork(best.artwork);
    app.set_search_best_has_artwork(best.has_artwork);

    let track_items: Vec<TrackItem> = s
        .search_tracks
        .iter()
        .map(|t| build_track_item(t, s, &current_id, arts))
        .collect();
    let album_items: Vec<AlbumItem> = s
        .lib_ui
        .search_albums
        .iter()
        .map(|a| build_album_item(a, s, arts))
        .collect();
    let artist_items: Vec<ArtistItem> = s
        .lib_ui
        .search_artists
        .iter()
        .map(|ar| build_artist_item(ar, s, arts))
        .collect();
    app.set_search_tracks(ModelRc::new(VecModel::from(track_items)));
    app.set_search_albums(ModelRc::new(VecModel::from(album_items)));
    app.set_search_artists(ModelRc::new(VecModel::from(artist_items)));
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AlbumAttribution {
    display_name: String,
    sort_key: String,
    artist_id: String,
    /// 0 = named artist, 1 = compilation/various artists, 2 = unknown artist
    group_rank: u8,
}

fn effective_album_year(album: &Album) -> Option<i32> {
    album.year.filter(|&y| y > 0)
}

fn resolve_album_attribution(album: &Album, s: &SharedState) -> AlbumAttribution {
    let copy = i18n::ui_copy(s.locale);
    if let Some(aid) = album.album_artist_id {
        let aid_str = aid.to_string();
        let artist_obj = s.artists.iter().find(|ar| ar.id == aid);
        let name = artist_obj
            .map(|ar| ar.name.clone())
            .or_else(|| s.artist_names.get(&aid_str).cloned())
            .unwrap_or_default();
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            let sort_key = artist_obj
                .and_then(|ar| ar.sort_name.as_deref())
                .map(str::trim)
                .filter(|sn| !sn.is_empty())
                .unwrap_or(trimmed)
                .to_lowercase();
            return AlbumAttribution {
                display_name: trimmed.to_string(),
                sort_key,
                artist_id: aid_str,
                group_rank: 0,
            };
        }
        return AlbumAttribution {
            display_name: String::new(),
            sort_key: String::new(),
            artist_id: aid_str,
            group_rank: 2,
        };
    }

    // Compilation / unattributed fallback: inspect distinct primary track credits cleanly
    let mut primary_ids = Vec::new();
    for tr in &s.tracks {
        if tr.album_id != album.id {
            continue;
        }
        for aid in &tr.artist_ids {
            if !primary_ids.contains(aid) {
                primary_ids.push(*aid);
            }
        }
    }
    if primary_ids.len() == 1 {
        let aid = primary_ids[0];
        let aid_str = aid.to_string();
        let artist_obj = s.artists.iter().find(|ar| ar.id == aid);
        let name = artist_obj
            .map(|ar| ar.name.clone())
            .or_else(|| s.artist_names.get(&aid_str).cloned())
            .unwrap_or_default();
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            let sort_key = artist_obj
                .and_then(|ar| ar.sort_name.as_deref())
                .map(str::trim)
                .filter(|sn| !sn.is_empty())
                .unwrap_or(trimmed)
                .to_lowercase();
            return AlbumAttribution {
                display_name: trimmed.to_string(),
                sort_key,
                artist_id: aid_str,
                group_rank: 0,
            };
        }
    } else if primary_ids.len() > 1 {
        return AlbumAttribution {
            display_name: copy.albums_various_artists.to_string(),
            sort_key: copy.albums_various_artists.to_lowercase(),
            artist_id: String::new(),
            group_rank: 1,
        };
    }

    AlbumAttribution {
        display_name: String::new(),
        sort_key: String::new(),
        artist_id: String::new(),
        group_rank: 2,
    }
}

fn cmp_optional_year(a: Option<i32>, b: Option<i32>, dir: SortDirection) -> std::cmp::Ordering {
    match (a, b) {
        (Some(ya), Some(yb)) => match dir {
            SortDirection::Asc => ya.cmp(&yb),
            SortDirection::Desc => yb.cmp(&ya),
        },
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

fn cmp_optional_artist(
    a: &AlbumAttribution,
    b: &AlbumAttribution,
    dir: SortDirection,
) -> std::cmp::Ordering {
    match a.group_rank.cmp(&b.group_rank) {
        std::cmp::Ordering::Equal => {
            if a.group_rank == 0 {
                match dir {
                    SortDirection::Asc => a.sort_key.cmp(&b.sort_key),
                    SortDirection::Desc => b.sort_key.cmp(&a.sort_key),
                }
            } else {
                std::cmp::Ordering::Equal
            }
        }
        ord => ord,
    }
}

fn sort_albums_for_view<'a>(s: &'a SharedState) -> Vec<(&'a Album, AlbumAttribution)> {
    let mode = s.lib_ui.album_sort_mode;
    let dir = s.lib_ui.album_sort_dir;
    let mut entries: Vec<(&'a Album, AlbumAttribution, String)> = s
        .albums
        .iter()
        .map(|a| {
            let attr = resolve_album_attribution(a, s);
            let title_lc = a.title.trim().to_lowercase();
            (a, attr, title_lc)
        })
        .collect();

    entries.sort_by(|(aa, attr_a, title_a), (ab, attr_b, title_b)| {
        let ya = effective_album_year(aa);
        let yb = effective_album_year(ab);
        let ord = match mode {
            AlbumSortMode::ReleaseYear => cmp_optional_year(ya, yb, dir)
                .then_with(|| title_a.cmp(title_b))
                .then_with(|| cmp_optional_artist(attr_a, attr_b, SortDirection::Asc)),
            AlbumSortMode::Artist => cmp_optional_artist(attr_a, attr_b, dir)
                .then_with(|| cmp_optional_year(ya, yb, SortDirection::Asc))
                .then_with(|| title_a.cmp(title_b)),
            AlbumSortMode::Title => match dir {
                SortDirection::Asc => title_a.cmp(title_b),
                SortDirection::Desc => title_b.cmp(title_a),
            }
            .then_with(|| cmp_optional_artist(attr_a, attr_b, SortDirection::Asc))
            .then_with(|| cmp_optional_year(ya, yb, SortDirection::Asc)),
            AlbumSortMode::YearGroupedByArtist => {
                cmp_optional_artist(attr_a, attr_b, SortDirection::Asc)
                    .then_with(|| cmp_optional_year(ya, yb, dir))
                    .then_with(|| title_a.cmp(title_b))
            }
        };
        ord.then_with(|| aa.id.to_string().cmp(&ab.id.to_string()))
    });

    entries
        .into_iter()
        .map(|(alb, attr, _)| (alb, attr))
        .collect()
}

fn build_album_groups_for_view(
    sorted: &[(&Album, AlbumAttribution)],
    s: &SharedState,
    arts: &HashMap<String, slint::Image>,
) -> Vec<AlbumGroupItem> {
    let copy = i18n::ui_copy(s.locale);
    let mode = s.lib_ui.album_sort_mode;

    struct Bucket {
        key: String,
        title: String,
        artist_id: String,
        albums: Vec<AlbumItem>,
    }

    let mut buckets: Vec<Bucket> = Vec::new();
    let mut index_by_key: HashMap<String, usize> = HashMap::new();

    for (album, attr) in sorted {
        let (key, title, artist_id) = match mode {
            AlbumSortMode::Artist | AlbumSortMode::YearGroupedByArtist => {
                let k = if !attr.artist_id.is_empty() {
                    format!("artist:{}", attr.artist_id)
                } else if attr.group_rank == 1 {
                    "artist:various".to_string()
                } else {
                    "artist:unknown".to_string()
                };
                let t = if attr.display_name.is_empty() {
                    copy.unknown_artist.to_string()
                } else {
                    attr.display_name.clone()
                };
                (k, t, attr.artist_id.clone())
            }
            AlbumSortMode::ReleaseYear => match effective_album_year(album) {
                Some(y) => (format!("year:{y}"), y.to_string(), String::new()),
                None => (
                    "year:unknown".to_string(),
                    copy.albums_unknown_year.to_string(),
                    String::new(),
                ),
            },
            AlbumSortMode::Title => {
                let ch = album
                    .title
                    .trim()
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .map(|c| {
                        if c.is_alphabetic() {
                            c.to_uppercase().collect::<String>()
                        } else {
                            "#".to_string()
                        }
                    })
                    .unwrap_or_else(|| "#".to_string());
                (format!("alpha:{ch}"), ch, String::new())
            }
        };

        let item = build_album_item(album, s, arts);
        if let Some(&idx) = index_by_key.get(&key) {
            buckets[idx].albums.push(item);
        } else {
            let idx = buckets.len();
            index_by_key.insert(key.clone(), idx);
            buckets.push(Bucket {
                key,
                title,
                artist_id,
                albums: vec![item],
            });
        }
    }

    buckets
        .into_iter()
        .map(|b| AlbumGroupItem {
            key: b.key.into(),
            title: b.title.into(),
            artist_id: b.artist_id.into(),
            count_label: i18n::format_albums_count(s.locale, b.albums.len()).into(),
            albums: ModelRc::new(VecModel::from(b.albums)),
        })
        .collect()
}

fn build_album_track_counts(tracks: &[Track]) -> HashMap<Uuid, usize> {
    let mut counts = HashMap::with_capacity(tracks.len() / 8 + 16);
    for t in tracks {
        *counts.entry(t.album_id).or_insert(0) += 1;
    }
    counts
}

fn sync_albums_model_with_arts(app: &App, s: &SharedState, arts: &HashMap<String, slint::Image>) {
    let sorted = sort_albums_for_view(s);
    let track_counts = build_album_track_counts(&s.tracks);
    let items: Vec<AlbumItem> = sorted
        .iter()
        .map(|(a, _)| build_album_item_with_counts(a, s, arts, &track_counts))
        .collect();
    let groups = if s.lib_ui.album_grouped_mode {
        build_album_groups_for_view(&sorted, s, arts)
    } else {
        Vec::new()
    };
    app.set_albums(ModelRc::new(VecModel::from(items)));
    app.set_album_groups(ModelRc::new(VecModel::from(groups)));
}

fn sync_artists_model_with_arts(app: &App, s: &SharedState, arts: &HashMap<String, slint::Image>) {
    let items: Vec<ArtistItem> = s
        .artists
        .iter()
        .map(|ar| build_artist_item(ar, s, arts))
        .collect();
    app.set_artists(ModelRc::new(VecModel::from(items)));
}

fn sync_tracks_model(app: &App, s: &SharedState, arts: &HashMap<String, slint::Image>) {
    let current_id = s
        .current_track
        .as_ref()
        .map(|t| t.id.to_string())
        .unwrap_or_default();
    let items: Vec<TrackItem> = s
        .tracks
        .iter()
        .map(|t| build_track_item(t, s, &current_id, arts))
        .collect();
    app.set_tracks(ModelRc::new(VecModel::from(items)));
}

fn sync_selected_album(app: &App, s: &SharedState) {
    let arts = load_art_images(s);
    sync_selected_album_with_arts(app, s, &arts);
}

fn sync_selected_album_with_arts(app: &App, s: &SharedState, arts: &HashMap<String, slint::Image>) {
    let Some(ref sel_id) = s.selected_album_id else {
        app.set_selected_album_id("".into());
        return;
    };
    app.set_selected_album_id(sel_id.clone().into());
    if let Some(album) = Uuid::parse_str(sel_id)
        .ok()
        .and_then(|uid| s.albums.iter().find(|a| a.id == uid))
    {
        app.set_selected_album(build_album_item(album, s, arts));
    }
    let current_id = s
        .current_track
        .as_ref()
        .map(|t| t.id.to_string())
        .unwrap_or_default();
    let items: Vec<TrackItem> = s
        .album_tracks
        .iter()
        .map(|t| build_track_item(t, s, &current_id, arts))
        .collect();
    app.set_album_tracks(ModelRc::new(VecModel::from(items)));
}

fn sync_selected_artist(app: &App, s: &SharedState) {
    let arts = load_art_images(s);
    sync_selected_artist_with_arts(app, s, &arts);
}

fn sync_selected_artist_with_arts(
    app: &App,
    s: &SharedState,
    arts: &HashMap<String, slint::Image>,
) {
    let Some(ref sel_id) = s.selected_artist_id else {
        app.set_selected_artist_id("".into());
        return;
    };
    app.set_selected_artist_id(sel_id.clone().into());
    if let Some(artist) = s.artists.iter().find(|a| a.id.to_string() == *sel_id) {
        app.set_selected_artist(build_artist_item(artist, s, arts));
    }
    let albums: Vec<AlbumItem> = s
        .artist_albums
        .iter()
        .map(|a| build_album_item(a, s, arts))
        .collect();
    let current_id = s
        .current_track
        .as_ref()
        .map(|t| t.id.to_string())
        .unwrap_or_default();
    let tracks: Vec<TrackItem> = s
        .artist_tracks
        .iter()
        .map(|t| build_track_item(t, s, &current_id, arts))
        .collect();
    app.set_artist_albums(ModelRc::new(VecModel::from(albums)));
    app.set_artist_tracks(ModelRc::new(VecModel::from(tracks)));
}

fn playlist_art_cache_key(id_str: &str) -> String {
    format!("playlist:{}", id_str)
}

fn resolve_playlist_playable_tracks(
    detail: Option<&PlaylistDetail>,
    catalog_tracks: &[Track],
) -> Vec<Track> {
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
                .and_then(|tid| catalog_tracks.iter().find(|t| t.id == tid).cloned())
        })
        .collect()
}

fn upsert_playlist_summary(s: &mut SharedState, pl: Playlist) {
    if let Some(existing) = s.playlist_ui.playlists.iter_mut().find(|p| p.id == pl.id) {
        *existing = pl.clone();
    } else {
        s.playlist_ui.playlists.insert(0, pl.clone());
    }
    if let Some(ref mut detail) = s.playlist_ui.selected_detail {
        if detail.playlist.id == pl.id {
            detail.playlist = pl;
        }
    }
}

fn apply_playlist_detail_update(s: &mut SharedState, detail: PlaylistDetail) {
    upsert_playlist_summary(s, detail.playlist.clone());
    let detail_id = detail.playlist.id.to_string();
    if s.playlist_ui.selected_playlist_id.as_deref() == Some(detail_id.as_str()) {
        s.playlist_ui.selected_detail = Some(detail);
    }
}

fn playlist_expected_revision(s: &SharedState, id_str: &str) -> Option<i64> {
    if let Some(ref detail) = s.playlist_ui.selected_detail {
        if detail.playlist.id.to_string() == id_str {
            return Some(detail.playlist.revision);
        }
    }
    s.playlist_ui
        .playlists
        .iter()
        .find(|p| p.id.to_string() == id_str)
        .map(|p| p.revision)
}

fn remove_playlist_artwork_cache(s: &mut SharedState, id_str: &str) {
    let cache_key = playlist_art_cache_key(id_str);
    s.artwork_paths.remove(&cache_key);
    s.artwork_versions.remove(&cache_key);
    s.playlist_ui.artwork_stamps.remove(id_str);
}

fn invalidate_stale_playlist_artwork_cache(s: &mut SharedState, playlists: &[Playlist]) {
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
    let known_keys: Vec<String> = s
        .artwork_paths
        .keys()
        .filter_map(|k| k.strip_prefix("playlist:").map(str::to_string))
        .collect();
    for pid in known_keys {
        match active.get(&pid) {
            Some((true, stamp)) => {
                if s.playlist_ui.artwork_stamps.get(&pid).map(String::as_str)
                    != Some(stamp.as_str())
                {
                    remove_playlist_artwork_cache(s, &pid);
                }
            }
            _ => remove_playlist_artwork_cache(s, &pid),
        }
    }
}

fn record_playlist_artwork_file(
    s: &mut SharedState,
    id_str: String,
    stamp: String,
    path: PathBuf,
    len: u64,
) {
    let cache_key = playlist_art_cache_key(&id_str);
    let evicted = s
        .art_file_cache
        .record_file(cache_key.clone(), path.clone(), len);
    for ev_key in evicted {
        s.artwork_paths.remove(&ev_key);
        s.artwork_versions.remove(&ev_key);
        if let Some(pid) = ev_key.strip_prefix("playlist:") {
            s.playlist_ui.artwork_stamps.remove(pid);
        }
    }
    let next_ver = s
        .artwork_versions
        .get(&cache_key)
        .copied()
        .unwrap_or(0)
        .wrapping_add(1);
    s.artwork_versions.insert(cache_key.clone(), next_ver);
    s.artwork_paths.insert(cache_key, path);
    s.playlist_ui.artwork_stamps.insert(id_str, stamp);
}

async fn fetch_missing_playlist_artworks(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    http: &reqwest::Client,
    base_url: &str,
    token: &str,
    playlists: Vec<Playlist>,
    art_dir: PathBuf,
) {
    if cfg!(feature = "lite") {
        return;
    }
    let _ = tokio::fs::create_dir_all(&art_dir).await;
    let pending: Vec<(String, String)> = {
        let mut s = state.lock().unwrap();
        playlists
            .into_iter()
            .filter(|pl| pl.has_artwork)
            .filter_map(|pl| {
                let id_str = pl.id.to_string();
                let stamp = pl
                    .artwork_updated_at
                    .unwrap_or_else(|| pl.revision.to_string());
                let cache_key = playlist_art_cache_key(&id_str);
                let up_to_date = s.artwork_paths.contains_key(&cache_key)
                    && s.art_file_cache.get(&cache_key).is_some()
                    && s.playlist_ui.artwork_stamps.get(&id_str) == Some(&stamp);
                if up_to_date {
                    None
                } else {
                    Some((id_str, stamp))
                }
            })
            .collect()
    };
    if pending.is_empty() {
        return;
    }

    use futures_util::stream::{self, StreamExt};
    let base = base_url.trim_end_matches('/').to_string();
    let tok = token.to_string();
    let results = stream::iter(pending)
        .map(|(id_str, stamp)| {
            let http = http.clone();
            let base = base.clone();
            let tok = tok.clone();
            let art_dir = art_dir.clone();
            async move {
                let url = format!("{}/api/v1/playlists/{}/artwork", base, id_str);
                let mut req = http.get(&url);
                if !tok.is_empty() {
                    req = req.header("Authorization", format!("Bearer {}", tok));
                }
                let res = req.send().await.ok()?;
                if !res.status().is_success() {
                    return None;
                }
                let ext = res
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .map(|ct| {
                        if ct.contains("png") {
                            "png"
                        } else if ct.contains("webp") {
                            "webp"
                        } else {
                            "jpg"
                        }
                    })
                    .unwrap_or("png");
                let bytes = res.bytes().await.ok()?;
                let path = art_dir.join(format!("playlist_{}.{}", id_str, ext));
                tokio::fs::write(&path, &bytes).await.ok()?;
                Some((id_str, stamp, path, bytes.len() as u64))
            }
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;

    let mut updated = false;
    {
        let mut s = state.lock().unwrap();
        for (id_str, stamp, path, len) in results.into_iter().flatten() {
            record_playlist_artwork_file(&mut s, id_str, stamp, path, len);
            updated = true;
        }
    }

    if updated {
        let _ = weak.upgrade_in_event_loop(move |app| {
            let s = state.lock().unwrap();
            sync_all_models(&app, state.clone(), &s);
        });
    }
}

fn refresh_playlists_async(state: Arc<Mutex<SharedState>>, weak: slint::Weak<App>) {
    let (client_opt, rt, selected_pid) = {
        let s = state.lock().unwrap();
        let pid = s
            .playlist_ui
            .selected_playlist_id
            .as_deref()
            .and_then(|raw| harmonia_shared::Uuid::parse_str(raw).ok());
        (s.api_client(), s.runtime.clone(), pid)
    };
    let Some(client) = client_opt else {
        return;
    };
    rt.spawn(async move {
        let Ok(playlists) = client.playlists().await else {
            return;
        };
        let detail = if let Some(pid) = selected_pid {
            client.playlist_detail(pid).await.ok()
        } else {
            None
        };
        let (http, base_url, token, art_dir) = {
            let mut s = state.lock().unwrap();
            s.playlist_ui.playlists = playlists.clone();
            invalidate_stale_playlist_artwork_cache(&mut s, &playlists);
            if let Some(d) = detail {
                apply_playlist_detail_update(&mut s, d);
            } else if let Some(ref sel_id) = s.playlist_ui.selected_playlist_id {
                if !playlists.iter().any(|p| p.id.to_string() == *sel_id) {
                    s.playlist_ui.selected_playlist_id = None;
                    s.playlist_ui.selected_detail = None;
                }
            }
            (
                s.http_client.clone(),
                s.server_url.clone(),
                s.token.clone(),
                s.art_cache_dir.clone(),
            )
        };
        let state_ui = state.clone();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let s = state_ui.lock().unwrap();
            sync_all_models(&app, state_ui.clone(), &s);
            sync_subtitles(&app, &s);
        });
        fetch_missing_playlist_artworks(state, weak, &http, &base_url, &token, playlists, art_dir)
            .await;
    });
}

async fn apply_conflict_refresh(
    client: &ApiClient,
    state: &Arc<Mutex<SharedState>>,
    target_pid: Option<harmonia_shared::Uuid>,
) -> String {
    let playlists = client.playlists().await.ok();
    let detail = if let Some(pid) = target_pid {
        client.playlist_detail(pid).await.ok()
    } else {
        None
    };
    let mut s = state.lock().unwrap();
    if let Some(ref list) = playlists {
        s.playlist_ui.playlists = list.clone();
        invalidate_stale_playlist_artwork_cache(&mut s, list);
    }
    if let Some(d) = detail {
        apply_playlist_detail_update(&mut s, d);
    } else if let Some(ref sel_id) = s.playlist_ui.selected_playlist_id {
        if let Some(ref list) = playlists {
            if !list.iter().any(|p| p.id.to_string() == *sel_id) {
                s.playlist_ui.selected_playlist_id = None;
                s.playlist_ui.selected_detail = None;
            }
        }
    }
    let msg = i18n::format_playlist_conflict_refreshed(s.locale).to_string();
    s.playlist_ui.notice_text = msg.clone();
    msg
}

fn build_playlist_item(
    p: &Playlist,
    locale: Locale,
    arts: &HashMap<String, slint::Image>,
) -> PlaylistItem {
    let id_str = p.id.to_string();
    let cache_key = playlist_art_cache_key(&id_str);
    let (artwork, has_artwork) = arts
        .get(&cache_key)
        .map(|img| (img.clone(), true))
        .unwrap_or_else(|| (slint::Image::default(), false));
    let count = p.track_count.max(0) as usize;
    PlaylistItem {
        id: id_str.into(),
        name: p.name.clone().into(),
        description: p.description.clone().unwrap_or_default().into(),
        revision: p.revision.clamp(0, i32::MAX as i64) as i32,
        track_count: p.track_count.clamp(0, i32::MAX as i64) as i32,
        track_count_label: i18n::format_tracks_count(locale, count).into(),
        has_artwork,
        artwork,
    }
}

fn build_playlist_track_item(
    entry: &PlaylistTrackEntry,
    s: &SharedState,
    current_id: &str,
    arts: &HashMap<String, slint::Image>,
) -> PlaylistTrackItem {
    let live_track = if entry.is_available {
        entry
            .track_id
            .and_then(|tid| s.tracks.iter().find(|t| t.id == tid))
    } else {
        None
    };

    if let Some(t) = live_track {
        let tid_str = t.id.to_string();
        let alb_key = t.album_id.to_string();
        let (artwork, has_artwork) = arts
            .get(&alb_key)
            .map(|img| (img.clone(), true))
            .unwrap_or_else(|| (slint::Image::default(), false));
        PlaylistTrackItem {
            entry_id: entry.id.to_string().into(),
            track_id: tid_str.clone().into(),
            title: t.title.clone().into(),
            artist: s.resolve_artist_name(t).into(),
            album: s.resolve_album_title(t).into(),
            duration_label: format_duration(t.duration_ms).into(),
            position: entry.position,
            is_available: entry.is_available,
            is_current: !current_id.is_empty() && tid_str == current_id,
            has_artwork,
            artwork,
        }
    } else {
        let title = entry
            .fallback_title
            .clone()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| {
                i18n::ui_copy(s.locale)
                    .playlist_unavailable_badge
                    .to_string()
            });
        PlaylistTrackItem {
            entry_id: entry.id.to_string().into(),
            track_id: entry
                .track_id
                .map(|u| u.to_string())
                .unwrap_or_default()
                .into(),
            title: title.into(),
            artist: entry.fallback_artist.clone().unwrap_or_default().into(),
            album: entry.fallback_album.clone().unwrap_or_default().into(),
            duration_label: "--:--".into(),
            position: entry.position,
            is_available: false,
            is_current: false,
            has_artwork: false,
            artwork: slint::Image::default(),
        }
    }
}

fn sync_playlists_models(app: &App, s: &SharedState, arts: &HashMap<String, slint::Image>) {
    let items: Vec<PlaylistItem> = s
        .playlist_ui
        .playlists
        .iter()
        .map(|pl| build_playlist_item(pl, s.locale, arts))
        .collect();
    app.set_playlists(ModelRc::new(VecModel::from(items)));
    app.set_playlist_notice_text(s.playlist_ui.notice_text.clone().into());

    let Some(ref sel_id) = s.playlist_ui.selected_playlist_id else {
        app.set_selected_playlist_id("".into());
        app.set_playlist_tracks(ModelRc::new(
            VecModel::from(Vec::<PlaylistTrackItem>::new()),
        ));
        return;
    };
    app.set_selected_playlist_id(sel_id.clone().into());

    let detail_opt = s
        .playlist_ui
        .selected_detail
        .as_ref()
        .filter(|d| d.playlist.id.to_string() == *sel_id);

    if let Some(detail) = detail_opt {
        app.set_selected_playlist(build_playlist_item(&detail.playlist, s.locale, arts));
        let current_id = s
            .current_track
            .as_ref()
            .map(|t| t.id.to_string())
            .unwrap_or_default();
        let rows: Vec<PlaylistTrackItem> = detail
            .tracks
            .iter()
            .map(|entry| build_playlist_track_item(entry, s, &current_id, arts))
            .collect();
        app.set_playlist_tracks(ModelRc::new(VecModel::from(rows)));
    } else if let Some(summary) = s
        .playlist_ui
        .playlists
        .iter()
        .find(|p| p.id.to_string() == *sel_id)
    {
        app.set_selected_playlist(build_playlist_item(summary, s.locale, arts));
        app.set_playlist_tracks(ModelRc::new(
            VecModel::from(Vec::<PlaylistTrackItem>::new()),
        ));
    } else {
        app.set_playlist_tracks(ModelRc::new(
            VecModel::from(Vec::<PlaylistTrackItem>::new()),
        ));
    }
}

fn sync_cropper_preview_ui(app: &App, s: &SharedState) {
    app.set_playlist_crop_x(s.playlist_ui.crop_x);
    app.set_playlist_crop_y(s.playlist_ui.crop_y);
    app.set_playlist_crop_scale(s.playlist_ui.crop_scale);
    if s.playlist_ui.crop_source_rgba.is_empty()
        || s.playlist_ui.crop_source_w == 0
        || s.playlist_ui.crop_source_h == 0
    {
        return;
    }
    let Ok(crop) = normalized_square_crop(
        s.playlist_ui.crop_source_w,
        s.playlist_ui.crop_source_h,
        s.playlist_ui.crop_x,
        s.playlist_ui.crop_y,
        s.playlist_ui.crop_scale,
    ) else {
        return;
    };
    const PREVIEW_SIZE: u32 = 192;
    let Ok(preview_rgba) = crop_and_resize_rgba(
        &s.playlist_ui.crop_source_rgba,
        s.playlist_ui.crop_source_w,
        s.playlist_ui.crop_source_h,
        crop,
        PREVIEW_SIZE,
    ) else {
        return;
    };
    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &preview_rgba,
        PREVIEW_SIZE,
        PREVIEW_SIZE,
    );
    app.set_playlist_crop_preview_image(slint::Image::from_rgba8(buf));
}

#[cfg(feature = "lite")]
fn lite_catalog_snapshot(s: &SharedState) -> lite_library::LiteCatalog {
    lite_library::LiteCatalog {
        music_dir: if s.lib_ui.library_indexed_dir.is_empty() {
            None
        } else {
            Some(s.lib_ui.library_indexed_dir.clone())
        },
        last_scanned_at: None,
        artists: s.artists.clone(),
        albums: s.albums.clone(),
        tracks: s.tracks.clone(),
        track_genres: HashMap::new(),
    }
}

fn play_or_queue_playlist(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    playlist_id: String,
    play_immediately: bool,
) {
    #[cfg(feature = "lite")]
    {
        let resolved = {
            let s = state.lock().unwrap();
            let cat = lite_catalog_snapshot(&s);
            let detail = harmonia_shared::Uuid::parse_str(playlist_id.trim())
                .ok()
                .and_then(|pid| {
                    lite_library::resolve_playlist_detail(&s.lite_playlists, pid, &cat)
                });
            resolve_playlist_playable_tracks(detail.as_ref(), &s.tracks)
        };
        enqueue_and_maybe_play_tracks(state, weak, resolved, play_immediately);
        return;
    }
    let (client_opt, rt, cached_detail, catalog) = {
        let s = state.lock().unwrap();
        let detail = s
            .playlist_ui
            .selected_detail
            .as_ref()
            .filter(|d| d.playlist.id.to_string() == playlist_id)
            .cloned();
        (s.api_client(), s.runtime.clone(), detail, s.tracks.clone())
    };
    let Ok(pid) = harmonia_shared::Uuid::parse_str(playlist_id.trim()) else {
        return;
    };
    let Some(client) = client_opt else {
        let resolved = resolve_playlist_playable_tracks(cached_detail.as_ref(), &catalog);
        enqueue_and_maybe_play_tracks(state, weak, resolved, play_immediately);
        return;
    };
    rt.spawn(async move {
        let detail = client.playlist_detail(pid).await.ok().or(cached_detail);
        let resolved = {
            let mut s = state.lock().unwrap();
            if let Some(ref d) = detail {
                apply_playlist_detail_update(&mut s, d.clone());
            }
            resolve_playlist_playable_tracks(detail.as_ref(), &s.tracks)
        };
        enqueue_and_maybe_play_tracks(state, weak, resolved, play_immediately);
    });
}

fn add_track_to_playlist_async(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    playlist_id: String,
    clear_quick_input: bool,
) {
    let (client_opt, rt, track_id_str, pl_name, exp_rev, locale) = {
        let s = state.lock().unwrap();
        let Some(tid) = s.playlist_ui.add_target_track_id.clone() else {
            return;
        };
        let name = s
            .playlist_ui
            .playlists
            .iter()
            .find(|p| p.id.to_string() == playlist_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        (
            s.api_client(),
            s.runtime.clone(),
            tid,
            name,
            playlist_expected_revision(&s, &playlist_id),
            s.locale,
        )
    };
    #[cfg(feature = "lite")]
    {
        let (Ok(pid), Ok(tid)) = (
            harmonia_shared::Uuid::parse_str(playlist_id.trim()),
            harmonia_shared::Uuid::parse_str(track_id_str.trim()),
        ) else {
            return;
        };
        let _ = (client_opt, rt, exp_rev);
        let res = {
            let mut s = state.lock().unwrap();
            let data_dir = s.lite_data_dir.clone();
            let cat = lite_catalog_snapshot(&s);
            lite_library::add_track(&mut s.lite_playlists, pid, tid, &cat).map(|_| {
                let _ = lite_library::save_playlists(&data_dir, &s.lite_playlists);
                s.playlist_ui.playlists = lite_library::list_playlists(&s.lite_playlists, &cat);
                if let Some(detail) =
                    lite_library::resolve_playlist_detail(&s.lite_playlists, pid, &cat)
                {
                    apply_playlist_detail_update(&mut s, detail);
                }
            })
        };
        if let Some(app_now) = weak.upgrade() {
            let s = state.lock().unwrap();
            app_now.set_playlist_add_busy(false);
            match res {
                Ok(()) => {
                    if clear_quick_input {
                        app_now.set_playlist_add_quick_name("".into());
                    }
                    let msg = i18n::format_playlist_added(locale, &pl_name);
                    app_now.set_playlist_add_feedback(msg.into());
                    app_now.set_playlist_add_feedback_error(false);
                    sync_all_models(&app_now, state.clone(), &s);
                    sync_subtitles(&app_now, &s);
                }
                Err(err) => {
                    app_now.set_playlist_add_feedback(err.into());
                    app_now.set_playlist_add_feedback_error(true);
                }
            }
        }
        return;
    }
    let (Ok(pid), Ok(tid), Some(client)) = (
        harmonia_shared::Uuid::parse_str(playlist_id.trim()),
        harmonia_shared::Uuid::parse_str(track_id_str.trim()),
        client_opt,
    ) else {
        return;
    };

    if let Some(app_now) = weak.upgrade() {
        app_now.set_playlist_add_busy(true);
        app_now.set_playlist_add_feedback("".into());
        app_now.set_playlist_add_feedback_error(false);
    }

    rt.spawn(async move {
        let req = AddPlaylistTrackRequest {
            track_id: tid,
            expected_revision: exp_rev,
        };
        match client.add_playlist_track_with_revision(pid, &req).await {
            Ok(_) => {
                let playlists = client.playlists().await.ok();
                let detail = client.playlist_detail(pid).await.ok();
                let msg = i18n::format_playlist_added(locale, &pl_name);
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut s = state.lock().unwrap();
                    if let Some(list) = playlists {
                        s.playlist_ui.playlists = list;
                    }
                    if let Some(d) = detail {
                        apply_playlist_detail_update(&mut s, d);
                    }
                    s.playlist_ui.notice_text = msg.clone();
                    app.set_playlist_add_busy(false);
                    app.set_playlist_add_feedback(msg.into());
                    app.set_playlist_add_feedback_error(false);
                    if clear_quick_input {
                        app.set_playlist_add_quick_name("".into());
                    }
                    sync_all_models(&app, state.clone(), &s);
                    sync_subtitles(&app, &s);
                });
            }
            Err(SharedError::Conflict { message, .. })
                if message.contains("already exists in playlist") =>
            {
                let msg = i18n::format_playlist_duplicate(locale, &pl_name);
                let _ = weak.upgrade_in_event_loop(move |app| {
                    app.set_playlist_add_busy(false);
                    app.set_playlist_add_feedback(msg.into());
                    app.set_playlist_add_feedback_error(true);
                });
            }
            Err(SharedError::Conflict { .. }) => {
                let msg = apply_conflict_refresh(&client, &state, Some(pid)).await;
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let s = state.lock().unwrap();
                    app.set_playlist_add_busy(false);
                    app.set_playlist_add_feedback(msg.into());
                    app.set_playlist_add_feedback_error(true);
                    sync_all_models(&app, state.clone(), &s);
                    sync_subtitles(&app, &s);
                });
            }
            Err(err) => {
                let err_msg = err.to_string();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    app.set_playlist_add_busy(false);
                    app.set_playlist_add_feedback(err_msg.into());
                    app.set_playlist_add_feedback_error(true);
                });
            }
        }
    });
}

fn sync_queue_model(app: &App, s: &SharedState) {
    let items: Vec<QueueItem> = s
        .queue
        .iter()
        .enumerate()
        .map(|(i, t)| QueueItem {
            index: i as i32,
            track_id: t.id.to_string().into(),
            title: t.title.clone().into(),
            artist: s.resolve_artist_name(t).into(),
            duration_label: format_duration(t.duration_ms).into(),
            is_current: s.queue_index == Some(i),
        })
        .collect();
    app.set_queue_items(ModelRc::new(VecModel::from(items)));
}

fn sync_devices_models(app: &App, s: &SharedState) {
    let dev_items: Vec<DeviceItem> = s
        .devices
        .iter()
        .map(|d| DeviceItem {
            id: d.id.clone().into(),
            name: d.name.clone().into(),
            device_type: d.device_type.clone().into(),
            last_seen: i18n::format_last_seen(s.locale, d.last_seen_at.as_deref()).into(),
            is_revoked: d.revoked_at.is_some(),
        })
        .collect();
    app.set_devices(ModelRc::new(VecModel::from(dev_items)));

    let req_items: Vec<PendingRequestItem> = s
        .pending_requests
        .iter()
        .map(|r| PendingRequestItem {
            id: r.id.clone().into(),
            device_name: r.device_name.clone().into(),
            device_type: r.device_type.clone().into(),
            created_at: r.created_at.clone().into(),
        })
        .collect();
    app.set_pending_requests(ModelRc::new(VecModel::from(req_items)));
}

fn sync_current_player_nav(app: &App, s: &SharedState) {
    if let Some(ref track) = s.current_track {
        let credits = s.resolve_track_credits(track);
        let artist_str = credits
            .iter()
            .map(|(_, n)| n.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        app.set_current_album_id(track.album_id.to_string().into());
        app.set_current_artist(artist_str.into());
        app.set_current_artists(ModelRc::new(VecModel::from(
            credits
                .into_iter()
                .map(|(id, name)| ArtistCreditItem {
                    id: id.into(),
                    name: name.into(),
                })
                .collect::<Vec<_>>(),
        )));
    } else {
        app.set_current_album_id("".into());
        app.set_current_artists(ModelRc::new(VecModel::from(Vec::<ArtistCreditItem>::new())));
    }
}

fn sync_now_playing_artwork(app: &App, s: &SharedState) {
    sync_current_player_nav(app, s);
    if let Some(ref track) = s.current_track {
        let key = track.album_id.to_string();
        if let Some(img) = load_or_get_cached_art_image(s, &key) {
            app.set_current_artwork(img);
            app.set_has_current_artwork(true);
            return;
        }
    }
    app.set_has_current_artwork(false);
}

fn build_album_item(a: &Album, s: &SharedState, arts: &HashMap<String, slint::Image>) -> AlbumItem {
    let track_count = s.tracks.iter().filter(|t| t.album_id == a.id).count();
    build_album_item_inner(a, s, arts, track_count)
}

fn build_album_item_with_counts(
    a: &Album,
    s: &SharedState,
    arts: &HashMap<String, slint::Image>,
    track_counts: &HashMap<Uuid, usize>,
) -> AlbumItem {
    let track_count = track_counts.get(&a.id).copied().unwrap_or(0);
    build_album_item_inner(a, s, arts, track_count)
}

fn build_album_item_inner(
    a: &Album,
    s: &SharedState,
    arts: &HashMap<String, slint::Image>,
    track_count: usize,
) -> AlbumItem {
    let id_str = a.id.to_string();
    let attr = resolve_album_attribution(a, s);
    let artist_id = attr.artist_id;
    let artist = attr.display_name;
    let year_label = a.year.map(|y| y.to_string()).unwrap_or_default();
    let track_count_label = if track_count > 0 {
        i18n::format_tracks_count(s.locale, track_count)
    } else {
        String::new()
    };

    let (artwork, has_artwork) = arts
        .get(&id_str)
        .map(|img| (img.clone(), true))
        .unwrap_or_else(|| (slint::Image::default(), false));

    AlbumItem {
        id: id_str.into(),
        title: a.title.clone().into(),
        artist: artist.into(),
        artist_id: artist_id.into(),
        description: a.description.clone().unwrap_or_default().into(),
        year_label: year_label.into(),
        track_count_label: track_count_label.into(),
        artwork,
        has_artwork,
    }
}

fn collect_artist_library_items(s: &SharedState, artist_id: &str) -> (Vec<Album>, Vec<Track>) {
    let Ok(target_uid) = Uuid::parse_str(artist_id) else {
        return (Vec::new(), Vec::new());
    };
    let owned_album_ids: std::collections::HashSet<Uuid> = s
        .albums
        .iter()
        .filter(|al| al.album_artist_id == Some(target_uid))
        .map(|al| al.id)
        .collect();

    let mut track_album_ids: std::collections::HashSet<Uuid> = std::collections::HashSet::new();
    let tracks: Vec<Track> = s
        .tracks
        .iter()
        .filter(|t| {
            let matches =
                t.artist_ids.contains(&target_uid) || owned_album_ids.contains(&t.album_id);
            if matches {
                track_album_ids.insert(t.album_id);
            }
            matches
        })
        .cloned()
        .collect();

    let mut albums = Vec::new();
    for al in &s.albums {
        if owned_album_ids.contains(&al.id) || track_album_ids.contains(&al.id) {
            albums.push(al.clone());
        }
    }

    (albums, tracks)
}

fn build_artist_item(
    ar: &Artist,
    s: &SharedState,
    arts: &HashMap<String, slint::Image>,
) -> ArtistItem {
    let target_uid = ar.id;
    let ar_id_str = target_uid.to_string();
    let mut owned_album_ids: std::collections::HashSet<Uuid> = std::collections::HashSet::new();
    for al in &s.albums {
        if al.album_artist_id == Some(target_uid) {
            owned_album_ids.insert(al.id);
        }
    }
    let mut all_album_ids = owned_album_ids.clone();
    let mut track_count: usize = 0;
    for t in &s.tracks {
        if t.artist_ids.contains(&target_uid) || owned_album_ids.contains(&t.album_id) {
            track_count += 1;
            all_album_ids.insert(t.album_id);
        }
    }
    let album_count = s
        .albums
        .iter()
        .filter(|al| all_album_ids.contains(&al.id))
        .count();
    let (artwork, has_artwork) = s
        .albums
        .iter()
        .filter(|al| all_album_ids.contains(&al.id))
        .find_map(|al| arts.get(&al.id.to_string()))
        .map(|img| (img.clone(), true))
        .unwrap_or_else(|| (slint::Image::default(), false));

    ArtistItem {
        id: ar_id_str.into(),
        name: ar.name.clone().into(),
        bio: ar.biography.clone().unwrap_or_default().into(),
        album_count_label: i18n::format_albums_count(s.locale, album_count).into(),
        track_count_label: i18n::format_tracks_count(s.locale, track_count).into(),
        stats_label: i18n::format_artist_stats(s.locale, album_count, track_count).into(),
        artwork,
        has_artwork,
    }
}

fn build_track_item(
    t: &Track,
    s: &SharedState,
    current_id: &str,
    arts: &HashMap<String, slint::Image>,
) -> TrackItem {
    let id_str = t.id.to_string();
    let alb_key = t.album_id.to_string();
    let (artwork, has_artwork) = arts
        .get(&alb_key)
        .map(|img| (img.clone(), true))
        .unwrap_or_else(|| (slint::Image::default(), false));

    TrackItem {
        id: id_str.clone().into(),
        title: t.title.clone().into(),
        artist: s.resolve_artist_name(t).into(),
        artist_id: s.resolve_artist_id(t).into(),
        album: s.resolve_album_title(t).into(),
        album_id: alb_key.into(),
        duration_ms: t.duration_ms as i32,
        duration_label: format_duration(t.duration_ms).into(),
        format_label: t.file_format.trim_start_matches('.').to_uppercase().into(),
        track_number: t.track_number,
        is_playing: id_str == current_id,
        artwork,
        has_artwork,
    }
}

fn format_duration(ms: i64) -> String {
    let total_secs = (ms.max(0) / 1000) as u64;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, mins, secs)
    } else {
        format!("{}:{:02}", mins, secs)
    }
}

fn compute_seek_target_ms(ratio: f32, duration_ms: i64) -> u64 {
    if duration_ms <= 0 {
        return 0;
    }
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let raw_ms = ((clamped as f64) * (duration_ms as f64)).round() as i64;
    // Keep 50ms inside EOF so seeking to 100% doesn't trip demuxer EOF errors.
    let max_seek_ms = if duration_ms > 250 {
        duration_ms - 50
    } else {
        duration_ms
    };
    raw_ms.clamp(0, max_seek_ms) as u64
}

fn dispatch_async_seek(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    ratio: f32,
) -> Option<u64> {
    dispatch_async_seek_inner(state, weak, ratio).map(|(target_ms, _)| target_ms)
}

fn dispatch_async_seek_inner(
    state: Arc<Mutex<SharedState>>,
    weak: slint::Weak<App>,
    ratio: f32,
) -> Option<(u64, tokio::task::JoinHandle<()>)> {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (player, rt, seek_serial, target_ms, playback_gen, seek_gen) = {
        let mut s = state.lock().unwrap();
        s.is_seeking_drag = false;
        let duration_ms = s.effective_duration_ms();
        if !s.can_seek || duration_ms <= 0 {
            return None;
        }
        let Some(player) = s.player.clone() else {
            return None;
        };
        let target_ms = compute_seek_target_ms(clamped, duration_ms);
        s.seek_gen = s.seek_gen.wrapping_add(1);
        // Prevent the 200ms progress timer from snapping back while try_seek runs off-lock.
        s.pending_seek_until = Some(Instant::now() + Duration::from_secs(10));
        (
            player,
            s.runtime.clone(),
            s.seek_serial.clone(),
            target_ms,
            s.playback_gen,
            s.seek_gen,
        )
    };

    let handle = rt.spawn(async move {
        // Serialize mixer seeks off the UI thread and SharedState lock so superseded rapid
        // scrubs are skipped before calling try_seek and newer seeks always apply last.
        let _seek_guard = seek_serial.lock().await;
        let is_still_latest = {
            let s = state.lock().unwrap();
            s.playback_gen == playback_gen && s.seek_gen == seek_gen
        };
        if !is_still_latest {
            return;
        }

        let seek_res =
            tokio::task::spawn_blocking(move || player.try_seek(Duration::from_millis(target_ms)))
                .await;

        let err_msg = match seek_res {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(format!("Seek failed: {e}")),
            Err(e) => Some(format!("Seek task panicked: {e}")),
        };

        let is_current = {
            let mut s = state.lock().unwrap();
            if s.playback_gen == playback_gen && s.seek_gen == seek_gen {
                s.pending_seek_until = None;
                true
            } else {
                false
            }
        };

        if is_current {
            if let Some(msg) = err_msg {
                let state_ui = state.clone();
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let mut s = state_ui.lock().unwrap();
                    if s.playback_gen == playback_gen && s.seek_gen == seek_gen {
                        set_status(&app, &mut s, StatusState::AudioError(msg));
                    }
                });
            }
        }
    });

    Some((target_ms, handle))
}

fn configure_seekable_decoder<R>(
    data: R,
    byte_len: u64,
    format_hint: &str,
    coarse_seek: bool,
) -> Result<rodio::Decoder<R>, StatusState>
where
    R: std::io::Read + std::io::Seek + Send + Sync + 'static,
{
    let mut builder = rodio::Decoder::builder()
        .with_data(data)
        .with_byte_len(byte_len)
        .with_seekable(true)
        .with_gapless(true)
        .with_coarse_seek(coarse_seek);
    let hint = format_hint
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if !hint.is_empty() {
        builder = builder.with_hint(&hint);
    }
    builder
        .build()
        .map_err(|e| StatusState::DecodeError(e.to_string()))
}

fn open_seekable_decoder_from_factory<R, F>(
    mut make_reader: F,
    byte_len: u64,
    format_hint: &str,
) -> Result<(rodio::Decoder<R>, bool, Option<Duration>), StatusState>
where
    R: std::io::Read + std::io::Seek + Send + Sync + 'static,
    F: FnMut() -> Result<R, StatusState>,
{
    let mut accurate = configure_seekable_decoder(make_reader()?, byte_len, format_hint, false)?;
    let total_duration = rodio::Source::total_duration(&accurate);
    if rodio::Source::try_seek(&mut accurate, Duration::ZERO).is_ok() {
        return Ok((accurate, true, total_duration));
    }

    if let Ok(mut coarse) = configure_seekable_decoder(make_reader()?, byte_len, format_hint, true)
    {
        let coarse_dur = rodio::Source::total_duration(&coarse).or(total_duration);
        if rodio::Source::try_seek(&mut coarse, Duration::ZERO).is_ok() {
            return Ok((coarse, true, coarse_dur));
        }
    }

    let fallback = configure_seekable_decoder(make_reader()?, byte_len, format_hint, false)?;
    Ok((fallback, false, total_duration))
}

fn open_seekable_decoder(
    path: &std::path::Path,
    format_hint: &str,
) -> Result<
    (
        rodio::Decoder<std::io::BufReader<std::fs::File>>,
        bool,
        Option<Duration>,
    ),
    StatusState,
> {
    let byte_len = std::fs::metadata(path)
        .map_err(|e| StatusState::FileError(e.to_string()))?
        .len();
    open_seekable_decoder_from_factory(
        || {
            std::fs::File::open(path)
                .map(std::io::BufReader::new)
                .map_err(|e| StatusState::FileError(e.to_string()))
        },
        byte_len,
        format_hint,
    )
}

fn open_seekable_decoder_from_range(
    source: HttpRangeSource,
    format_hint: &str,
) -> Result<(rodio::Decoder<HttpRangeSource>, bool, Option<Duration>), StatusState> {
    let byte_len = source.total_len();
    open_seekable_decoder_from_factory(|| Ok(source.clone_reset_cursor()), byte_len, format_hint)
}

fn load_token() -> Option<String> {
    keyring::Entry::new("harmonia", "api_token")
        .ok()?
        .get_password()
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn save_token(token: &str) {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Ok(entry) = keyring::Entry::new("harmonia", "api_token") {
        if let Err(err) = entry.set_password(trimmed) {
            eprintln!("Failed to store API token in OS keyring: {}", err);
        }
    }
}

fn delete_token() {
    if let Ok(entry) = keyring::Entry::new("harmonia", "api_token") {
        let _ = entry.delete_credential();
    }
}

const QR_QUIET_ZONE_MODULES: usize = 4;
const QR_MIN_LOGICAL_SIZE: f32 = 324.0;
const QR_MIN_PHYSICAL_MODULE_PX: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq)]
struct QrRasterLayout {
    qr_modules: usize,
    grid_modules: usize,
    px_per_module: usize,
    canvas_phys_px: usize,
    origin_px: usize,
    logical_size: f32,
}

struct RenderedQr {
    image: slint::Image,
    logical_size: f32,
}

fn compute_qr_layout(qr_modules: usize, scale_factor: f32) -> QrRasterLayout {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let grid_modules = qr_modules + QR_QUIET_ZONE_MODULES * 2;
    let min_phys_canvas = (QR_MIN_LOGICAL_SIZE * scale)
        .round()
        .max(QR_MIN_LOGICAL_SIZE) as usize;
    // Keep at least 4 physical pixels per module at 100% DPI and scale linearly by DPI factor
    // so 100%/125%/150%/175%/200% each map to exact 4/5/6/7/8 physical px per module on V14.
    let min_module_px = ((QR_MIN_PHYSICAL_MODULE_PX as f32) * scale)
        .round()
        .max(QR_MIN_PHYSICAL_MODULE_PX as f32) as usize;
    let px_per_module = (min_phys_canvas / grid_modules).max(min_module_px);
    let qr_phys_px = grid_modules * px_per_module;
    let canvas_phys_px = min_phys_canvas.max(qr_phys_px);
    let extra_quiet_px = (canvas_phys_px - qr_phys_px) / 2;
    let origin_px = extra_quiet_px + QR_QUIET_ZONE_MODULES * px_per_module;
    let logical_size = (canvas_phys_px as f32) / scale;
    QrRasterLayout {
        qr_modules,
        grid_modules,
        px_per_module,
        canvas_phys_px,
        origin_px,
        logical_size,
    }
}

fn render_qr_pixel_buffer(
    uri: &str,
    scale_factor: f32,
) -> Result<(slint::SharedPixelBuffer<slint::Rgb8Pixel>, QrRasterLayout), String> {
    let code = qrcode::QrCode::new(uri.as_bytes()).map_err(|e| e.to_string())?;
    let layout = compute_qr_layout(code.width(), scale_factor);
    let width_u32 = u32::try_from(layout.canvas_phys_px)
        .map_err(|_| "QR buffer dimensions exceed u32".to_string())?;
    let white = slint::Rgb8Pixel {
        r: 255,
        g: 255,
        b: 255,
    };
    let black = slint::Rgb8Pixel { r: 0, g: 0, b: 0 };
    let mut pixel_buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(width_u32, width_u32);
    let pixels = pixel_buffer.make_mut_slice();
    pixels.fill(white);

    let stride = layout.canvas_phys_px;
    let cell = layout.px_per_module;
    for my in 0..layout.qr_modules {
        for mx in 0..layout.qr_modules {
            if code[(mx, my)] == qrcode::Color::Dark {
                let start_y = layout.origin_px + my * cell;
                let start_x = layout.origin_px + mx * cell;
                for dy in 0..cell {
                    let row = (start_y + dy) * stride + start_x;
                    pixels[row..row + cell].fill(black);
                }
            }
        }
    }

    Ok((pixel_buffer, layout))
}

fn render_qr_image_for_scale(uri: &str, scale_factor: f32) -> Result<RenderedQr, String> {
    let (pixel_buffer, layout) = render_qr_pixel_buffer(uri, scale_factor)?;
    Ok(RenderedQr {
        image: slint::Image::from_rgb8(pixel_buffer),
        logical_size: layout.logical_size,
    })
}

#[cfg(test)]
mod qr_tests {
    use super::*;
    use harmonia_shared::extract_pairing_payload_json;

    fn sample_payload(server_url: &str, expires_at: &str) -> PairingPayload {
        PairingPayload {
            version: 2,
            server_url: server_url.to_string(),
            pairing_id: "00000000-0000-4000-8000-000000000001".to_string(),
            pairing_code: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .to_string(),
            expires_at: expires_at.to_string(),
            endpoints: Vec::new(),
        }
    }

    #[test]
    fn active_qr_pixel_alignment_across_windows_dpis() {
        let payload = sample_payload(
            "http://100.78.60.25:8083",
            "2026-11-26T09:30:00.123456789+00:00",
        );
        let uri = pairing::build_pairing_qr_uri(&payload).expect("uri");
        assert!(uri.starts_with("harmonia://pair?payload="));
        let extracted_json = extract_pairing_payload_json(&uri).expect("roundtrip extract");
        let parsed: PairingPayload = serde_json::from_str(&extracted_json).expect("json");
        assert_eq!(parsed.server_url, payload.server_url);
        assert_eq!(parsed.pairing_id, payload.pairing_id);
        assert_eq!(parsed.pairing_code, payload.pairing_code);
        assert_eq!(parsed.expires_at, payload.expires_at);

        let code = qrcode::QrCode::new(uri.as_bytes()).expect("qr");
        assert_eq!(
            code.width(),
            73,
            "342-byte active payload uses Version 14 (73x73)"
        );

        for (scale, expected_ppm, expected_px) in [
            (1.00_f32, 4_usize, 324_usize),
            (1.25_f32, 5_usize, 405_usize),
            (1.50_f32, 6_usize, 486_usize),
            (1.75_f32, 7_usize, 567_usize),
            (2.00_f32, 8_usize, 648_usize),
        ] {
            let (buf, layout) = render_qr_pixel_buffer(&uri, scale).expect("render");
            assert_eq!(layout.grid_modules, 81);
            assert_eq!(layout.px_per_module, expected_ppm);
            assert_eq!(layout.canvas_phys_px, expected_px);
            assert_eq!(buf.width() as usize, expected_px);
            assert_eq!(buf.height() as usize, expected_px);
            assert!((layout.logical_size - 324.0).abs() < f32::EPSILON);

            let pixels = buf.as_slice();
            let stride = layout.canvas_phys_px;
            // Verify pure binary contrast and full 4-module quiet zone around all 4 edges.
            for p in pixels {
                assert!(
                    (p.r == 0 && p.g == 0 && p.b == 0) || (p.r == 255 && p.g == 255 && p.b == 255),
                    "anti-aliased gray pixel detected"
                );
            }
            let min_quiet_px = QR_QUIET_ZONE_MODULES * layout.px_per_module;
            for y in 0..stride {
                for x in 0..stride {
                    if x < layout.origin_px
                        || x >= layout.origin_px + layout.qr_modules * layout.px_per_module
                        || y < layout.origin_px
                        || y >= layout.origin_px + layout.qr_modules * layout.px_per_module
                    {
                        let p = pixels[y * stride + x];
                        assert_eq!((p.r, p.g, p.b), (255, 255, 255));
                    }
                }
            }
            assert!(layout.origin_px >= min_quiet_px);
            assert!(
                stride - (layout.origin_px + layout.qr_modules * layout.px_per_module)
                    >= min_quiet_px
            );

            // Verify every module block matches the encoded matrix bit-for-bit across full cell area.
            for my in 0..layout.qr_modules {
                for mx in 0..layout.qr_modules {
                    let expected_rgb = match code[(mx, my)] {
                        qrcode::Color::Dark => (0_u8, 0_u8, 0_u8),
                        qrcode::Color::Light => (255_u8, 255_u8, 255_u8),
                    };
                    let sy = layout.origin_px + my * layout.px_per_module;
                    let sx = layout.origin_px + mx * layout.px_per_module;
                    for dy in 0..layout.px_per_module {
                        for dx in 0..layout.px_per_module {
                            let p = pixels[(sy + dy) * stride + (sx + dx)];
                            assert_eq!((p.r, p.g, p.b), expected_rgb);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn qr_layout_preserves_min_size_and_integer_modules_for_v13_and_v15() {
        // V13 (69x69 => 77x77 grid) fits centered inside >= 324 lp with integer module pitch
        for scale in [1.00_f32, 1.25, 1.50, 1.75, 2.00] {
            let v13 = compute_qr_layout(69, scale);
            assert_eq!(v13.grid_modules, 77);
            assert!(v13.logical_size >= 324.0);
            assert_eq!(v13.px_per_module, (4.0 * scale).round() as usize);
            assert!(v13.origin_px >= QR_QUIET_ZONE_MODULES * v13.px_per_module);

            // Longer V15 hostname (77x77 => 85x85 grid) expands cleanly while staying exact 1:1 physical pixels
            let v15 = compute_qr_layout(77, scale);
            assert_eq!(v15.grid_modules, 85);
            assert_eq!(v15.px_per_module, (4.0 * scale).round() as usize);
            assert_eq!(v15.canvas_phys_px, 85 * v15.px_per_module);
            assert_eq!(
                (v15.logical_size * scale).round() as usize,
                v15.canvas_phys_px
            );
            assert!(v15.logical_size >= 324.0);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_credential_manager_keyring_roundtrip_isolated_entry() {
        let user = format!("harmonia_v3_unit_{}", std::process::id());
        let entry = keyring::Entry::new("harmonia-v3-test", &user)
            .expect("keyring entry construction must succeed on Windows");
        let secret = "v3_keyring_secret_probe_value";
        entry
            .set_password(secret)
            .expect("Windows Credential Manager must store credential");
        let loaded = entry
            .get_password()
            .expect("Windows Credential Manager must retrieve stored credential");
        assert_eq!(loaded, secret);
        entry
            .delete_credential()
            .expect("Windows Credential Manager must delete credential cleanly");
        assert!(
            entry.get_password().is_err(),
            "deleted credential must no longer exist"
        );
    }
}

#[cfg(test)]
mod player_and_library_tests {
    use super::*;
    use rodio::Source;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn test_wav_with_silence_then_signal() -> Vec<u8> {
        let sr = 8000u32;
        let total_samples = sr * 4; // 4 seconds mono
        let data_bytes = total_samples * 2;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&sr.to_le_bytes());
        out.extend_from_slice(&(sr * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..total_samples {
            // [0..2s) = silence, [2..4s) = distinct +/-8000 square wave
            let sample: i16 = if i < sr * 2 {
                0
            } else if (i / 10) % 2 == 0 {
                8000
            } else {
                -8000
            };
            out.extend_from_slice(&sample.to_le_bytes());
        }
        out
    }

    fn test_cbr_mp3_bytes(frames: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(frames * 1044);
        for _ in 0..frames {
            out.extend_from_slice(&[0xFF, 0xFB, 0xE0, 0x00]);
            out.resize(out.len() + 1040, 0u8);
        }
        out
    }

    #[test]
    fn format_duration_formats_seconds_minutes_and_hours() {
        assert_eq!(format_duration(-500), "0:00");
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(28_000), "0:28");
        assert_eq!(format_duration(268_000), "4:28");
        assert_eq!(format_duration(268_880), "4:28");
        assert_eq!(format_duration(3_599_000), "59:59");
        assert_eq!(format_duration(3_600_000), "1:00:00");
        assert_eq!(format_duration(3_868_000), "1:04:28");
    }

    #[test]
    fn compute_seek_target_ms_clamps_bounds_and_avoids_eof_error() {
        assert_eq!(compute_seek_target_ms(-0.5, 268_880), 0);
        assert_eq!(compute_seek_target_ms(0.0, 268_880), 0);
        assert_eq!(compute_seek_target_ms(0.5, 268_880), 134_440);
        assert_eq!(compute_seek_target_ms(1.0, 268_880), 268_830);
        assert_eq!(compute_seek_target_ms(1.5, 268_880), 268_830);
        assert_eq!(compute_seek_target_ms(f32::NAN, 268_880), 0);
        assert_eq!(compute_seek_target_ms(0.5, 0), 0);
    }

    #[test]
    fn open_seekable_decoder_and_player_seek_real_wav_and_mp3_playing_and_paused() {
        let dir = std::env::temp_dir().join(format!("harmonia_seek_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);

        // 1. Verify MP3 seekability (previously broke under Decoder::try_from(BufReader::new(file)))
        let mp3_path = dir.join("test_cbr.mp3");
        std::fs::write(&mp3_path, test_cbr_mp3_bytes(115)).unwrap(); // ~3.0s
        let (mut mp3_dec, mp3_seekable, mp3_dur) =
            open_seekable_decoder(&mp3_path, "mp3").expect("open mp3 decoder");
        assert!(mp3_seekable, "MP3 with known byte_len must be seekable");
        assert!(
            mp3_dur.is_some_and(|d| d.as_millis() >= 2800),
            "MP3 decoder must expose duration, got {mp3_dur:?}"
        );
        mp3_dec
            .try_seek(Duration::from_millis(1800))
            .expect("MP3 forward seek");
        mp3_dec
            .try_seek(Duration::from_millis(200))
            .expect("MP3 backward seek");

        // 2. Verify decoded audio waveform actually shifts on WAV forward & backward seeks
        let wav_path = dir.join("test_seek.wav");
        std::fs::write(&wav_path, test_wav_with_silence_then_signal()).unwrap();
        let (mut wav_dec, wav_seekable, wav_dur) =
            open_seekable_decoder(&wav_path, "wav").expect("open wav decoder");
        assert!(wav_seekable);
        assert!(wav_dur.is_some_and(|d| d.as_millis() >= 3900));

        wav_dec.try_seek(Duration::from_millis(500)).unwrap();
        let peak_early = (0..400)
            .filter_map(|_| wav_dec.next())
            .map(f32::abs)
            .fold(0.0f32, f32::max);
        assert!(
            peak_early < 0.01,
            "0.5s region should be silent, got {peak_early}"
        );

        wav_dec.try_seek(Duration::from_millis(2500)).unwrap();
        let peak_late = (0..400)
            .filter_map(|_| wav_dec.next())
            .map(f32::abs)
            .fold(0.0f32, f32::max);
        assert!(
            peak_late > 0.1,
            "2.5s region should carry audio signal, got {peak_late}"
        );

        wav_dec.try_seek(Duration::from_millis(250)).unwrap();
        let peak_back = (0..400)
            .filter_map(|_| wav_dec.next())
            .map(f32::abs)
            .fold(0.0f32, f32::max);
        assert!(
            peak_back < 0.01,
            "backward seek to 0.25s should return to silence, got {peak_back}"
        );

        // 3. Verify rodio::Player seek while playing & while paused (stays paused, resumes from target)
        let (player_src, ok, _) = open_seekable_decoder(&wav_path, "wav").unwrap();
        assert!(ok);
        let (player, mut queue_rx) = rodio::Player::new();
        let stop_puller = Arc::new(AtomicBool::new(false));
        let stop_flag = stop_puller.clone();
        // Pull at real-time 8kHz rate (~80 samples per 10ms) so the 4s test track does not drain in microseconds.
        let puller = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                for _ in 0..80 {
                    let _ = queue_rx.next();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });

        player.append(player_src);
        std::thread::sleep(Duration::from_millis(30));
        assert!(
            !player.empty(),
            "player must still hold active track before seeking"
        );
        player
            .try_seek(Duration::from_millis(2200))
            .expect("playing forward seek");
        assert!(
            !player.empty(),
            "track must still be active after forward seek"
        );
        assert!(player.get_pos() >= Duration::from_millis(2150));

        player.pause();
        assert!(player.is_paused());
        player
            .try_seek(Duration::from_millis(1200))
            .expect("paused backward seek");
        assert!(
            player.is_paused(),
            "seeking while paused must not auto-start playback"
        );
        let paused_pos = player.get_pos();
        assert!(
            (1100..=1400).contains(&(paused_pos.as_millis() as u64)),
            "paused position should stay near 1200ms, got {paused_pos:?}"
        );

        player.play();
        assert!(!player.is_paused());
        std::thread::sleep(Duration::from_millis(30));
        assert!(player.get_pos() >= Duration::from_millis(1200));

        stop_puller.store(true, Ordering::Relaxed);
        player.stop();
        let _ = puller.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn artist_relationship_counts_and_resolution_handle_credited_and_owned_tracks() {
        let a1_id = "11111111-1111-4111-8111-111111111111";
        let a2_id = "22222222-2222-4222-8222-222222222222";
        let a3_id = "33333333-3333-4333-8333-333333333333";
        let alb_id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let t1_id = "bbbbbbbb-bbbb-4bbb-8bbb-000000000001";
        let t2_id = "bbbbbbbb-bbbb-4bbb-8bbb-000000000002";

        let artist_1: Artist = serde_json::from_value(serde_json::json!({
            "id": a1_id, "name": "MEGADETH", "sort_name": "MEGADETH",
            "biography": null, "image_path": null,
            "created_at": "2026-11-26T00:00:00Z", "updated_at": "2026-11-26T00:00:00Z"
        }))
        .unwrap();
        let artist_2: Artist = serde_json::from_value(serde_json::json!({
            "id": a2_id, "name": "Guest Star", "sort_name": "Guest Star",
            "biography": null, "image_path": null,
            "created_at": "2026-11-26T00:00:00Z", "updated_at": "2026-11-26T00:00:00Z"
        }))
        .unwrap();
        let artist_3: Artist = serde_json::from_value(serde_json::json!({
            "id": a3_id, "name": "MEGADETH", "sort_name": "MEGADETH",
            "biography": null, "image_path": null,
            "created_at": "2026-11-26T00:00:01Z", "updated_at": "2026-11-26T00:00:01Z"
        }))
        .unwrap();
        let album: Album = serde_json::from_value(serde_json::json!({
            "id": alb_id, "title": "Rust Test", "release_date": null, "year": null,
            "album_artist_id": a1_id, "cover_path": null, "description": null, "album_type": null,
            "created_at": "2026-11-26T00:00:00Z", "updated_at": "2026-11-26T00:00:00Z"
        }))
        .unwrap();
        let t1: Track = serde_json::from_value(serde_json::json!({
            "id": t1_id, "title": "Track One", "duration_ms": 268000, "track_number": 1, "disc_number": 1,
            "album_id": alb_id, "file_path": "/music/01.mp3", "file_format": "mp3", "file_size": 1000,
            "bitrate": 320, "sample_rate": 44100, "channels": 2,
            "created_at": "2026-11-26T00:00:00Z", "updated_at": "2026-11-26T00:00:00Z",
            "artist_ids": [a1_id]
        }))
        .unwrap();
        let t2: Track = serde_json::from_value(serde_json::json!({
            "id": t2_id, "title": "Track Two", "duration_ms": 180000, "track_number": 2, "disc_number": 1,
            "album_id": alb_id, "file_path": "/music/02.mp3", "file_format": "mp3", "file_size": 1000,
            "bitrate": 320, "sample_rate": 44100, "channels": 2,
            "created_at": "2026-11-26T00:00:00Z", "updated_at": "2026-11-26T00:00:00Z",
            "artist_ids": [a1_id, a2_id]
        }))
        .unwrap();

        let tmp = std::env::temp_dir().join(format!("harmonia_state_test_{}", std::process::id()));
        let rt = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let mut artist_names = HashMap::new();
        artist_names.insert(a1_id.to_string(), "MEGADETH".to_string());
        artist_names.insert(a2_id.to_string(), "Guest Star".to_string());
        artist_names.insert(a3_id.to_string(), "MEGADETH".to_string());
        let mut album_titles = HashMap::new();
        album_titles.insert(alb_id.to_string(), "Rust Test".to_string());

        let state = SharedState {
            runtime: rt,
            http_client: streaming::build_shared_http_client(),
            server_url: String::new(),
            pairing_server_url: String::new(),
            server_id: None,
            server_name: String::new(),
            endpoint_urls: Vec::new(),
            server_advertised_endpoints: Vec::new(),
            server_magic_dns: None,
            tailscale_status: tailscale::LocalTailscaleStatus::default(),
            discovered_servers: Vec::new(),
            explicit_connect_target: None,
            devices_poll_ticks: 0,
            token: String::new(),
            connected: false,
            albums: vec![album],
            artists: vec![artist_1.clone(), artist_2.clone(), artist_3.clone()],
            tracks: vec![t1, t2.clone()],
            search_tracks: Vec::new(),
            search_offline_fallback: false,
            album_tracks: Vec::new(),
            artist_albums: Vec::new(),
            artist_tracks: Vec::new(),
            recent_track_ids: Vec::new(),
            selected_album_id: None,
            selected_artist_id: None,
            artist_names,
            album_titles,
            artwork_paths: HashMap::new(),
            artwork_versions: HashMap::new(),
            art_file_cache: BoundedFileCache::new(tmp.join("art"), 4, 1024),
            audio_file_cache: BoundedFileCache::new(tmp.join("audio"), 4, 1024),
            queue: Vec::new(),
            queue_index: None,
            shuffle: false,
            repeat_mode: RepeatMode::Off,
            repeat_album_id: None,
            shuffle_remaining: Vec::new(),
            shuffle_cycle: 0,
            current_track: None,
            current_duration_ms: 0,
            player: None,
            audio_sink: Arc::new(Mutex::new(None)),
            playing: false,
            paused: false,
            can_seek: false,
            is_seeking_drag: false,
            volume: 0.85,
            pre_mute_volume: 0.85,
            muted: false,
            devices: Vec::new(),
            pending_requests: Vec::new(),
            library_summary: String::new(),
            library_counts: None,
            last_search_query: String::new(),
            locale: Locale::En,
            prefs_path: None,
            status_state: StatusState::Offline,
            pairing_state: PairingState::None,
            approval_handoff: ApprovalHandoffController::default(),
            active_qr_uri: None,
            rendered_qr_scale: 1.0,
            ws_sync: WsSyncHandle::default(),
            revision_tracker: RevisionTracker::new(),
            playback_gen: 0,
            seek_gen: 0,
            pending_seek_until: None,
            seek_serial: Arc::new(tokio::sync::Mutex::new(())),
            active_stream_cancel: None,
            no_keyring: true,
            verify_mode: true,
            art_cache_dir: tmp.join("art"),
            lib_ui: LibraryUiState::default(),
            theme_ui: ThemeUiState::default(),
            playlist_ui: PlaylistUiState::default(),
        };

        let arts = HashMap::new();
        let item_1 = build_artist_item(&artist_1, &state, &arts);
        assert_eq!(item_1.stats_label.as_str(), "1 album · 2 tracks");

        let item_2 = build_artist_item(&artist_2, &state, &arts);
        assert_eq!(item_2.stats_label.as_str(), "1 album · 1 track");

        let item_3 = build_artist_item(&artist_3, &state, &arts);
        assert_eq!(item_3.stats_label.as_str(), "0 albums · 0 tracks");

        let (guest_albums, guest_tracks) = collect_artist_library_items(&state, a2_id);
        assert_eq!(guest_albums.len(), 1);
        assert_eq!(guest_tracks.len(), 1);
        assert_eq!(state.resolve_artist_name(&t2), "MEGADETH, Guest Star");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn playback_cache_artwork_reuse_and_multi_track_mixer_transitions() {
        let dir = std::env::temp_dir().join(format!(
            "harmonia_desktop_playback_reg_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Write valid 1x1 PNG artwork to verify DESKTOP_ART_CACHE reuses handles cleanly
        let png_1x1: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let art_path = dir.join("alb-1.png");
        std::fs::write(&art_path, png_1x1).unwrap();

        let rt = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let mut s = SharedState {
            runtime: rt,
            http_client: streaming::build_shared_http_client(),
            server_url: String::new(),
            pairing_server_url: String::new(),
            server_id: None,
            server_name: String::new(),
            endpoint_urls: Vec::new(),
            server_advertised_endpoints: Vec::new(),
            server_magic_dns: None,
            tailscale_status: tailscale::LocalTailscaleStatus::default(),
            discovered_servers: Vec::new(),
            explicit_connect_target: None,
            devices_poll_ticks: 0,
            token: String::new(),
            connected: false,
            albums: Vec::new(),
            artists: Vec::new(),
            tracks: Vec::new(),
            search_tracks: Vec::new(),
            search_offline_fallback: false,
            album_tracks: Vec::new(),
            artist_albums: Vec::new(),
            artist_tracks: Vec::new(),
            recent_track_ids: Vec::new(),
            selected_album_id: None,
            selected_artist_id: None,
            artist_names: HashMap::new(),
            album_titles: HashMap::new(),
            artwork_paths: HashMap::new(),
            artwork_versions: HashMap::new(),
            art_file_cache: BoundedFileCache::new(dir.join("art"), 4, 4096),
            audio_file_cache: BoundedFileCache::new(dir.join("audio"), 4, 1024 * 1024),
            queue: Vec::new(),
            queue_index: None,
            shuffle: false,
            repeat_mode: RepeatMode::Off,
            repeat_album_id: None,
            shuffle_remaining: Vec::new(),
            shuffle_cycle: 0,
            current_track: None,
            current_duration_ms: 0,
            player: None,
            audio_sink: Arc::new(Mutex::new(None)),
            playing: false,
            paused: false,
            can_seek: false,
            is_seeking_drag: false,
            volume: 0.85,
            pre_mute_volume: 0.85,
            muted: false,
            devices: Vec::new(),
            pending_requests: Vec::new(),
            library_summary: String::new(),
            library_counts: None,
            last_search_query: String::new(),
            locale: Locale::En,
            prefs_path: None,
            status_state: StatusState::Offline,
            pairing_state: PairingState::None,
            approval_handoff: ApprovalHandoffController::default(),
            active_qr_uri: None,
            rendered_qr_scale: 1.0,
            ws_sync: WsSyncHandle::default(),
            revision_tracker: RevisionTracker::new(),
            playback_gen: 0,
            seek_gen: 0,
            pending_seek_until: None,
            seek_serial: Arc::new(tokio::sync::Mutex::new(())),
            active_stream_cancel: None,
            no_keyring: true,
            verify_mode: true,
            art_cache_dir: dir.join("art"),
            lib_ui: LibraryUiState::default(),
            theme_ui: ThemeUiState::default(),
            playlist_ui: PlaylistUiState::default(),
        };

        // 1. Recent history deduplicates & caps cleanly in memory without blocking disk I/O
        for i in 0..12 {
            let persist = record_recent_track(&mut s, &format!("tr-{i}"));
            assert!(persist.is_none());
        }
        assert_eq!(s.recent_track_ids.len(), 8);
        assert_eq!(s.recent_track_ids[0], "tr-11");
        record_recent_track(&mut s, "tr-9");
        assert_eq!(s.recent_track_ids[0], "tr-9");
        assert_eq!(s.recent_track_ids.len(), 8);

        // 2. Non-blocking cache miss returns None immediately without stalling the UI thread
        //    and enqueues background decode. Once cached, the slint::Image is reused even if the
        //    original file is removed, until a version bump invalidates it.
        s.artwork_paths.insert("alb-1".into(), art_path.clone());
        s.artwork_versions.insert("alb-1".into(), 1);
        assert!(
            load_or_get_cached_art_image(&s, "alb-1").is_none(),
            "cache miss must return None immediately and decode off the UI thread"
        );
        let decoded = decode_downscaled_art_rgba(&art_path, DESKTOP_ART_MAX_DIM)
            .expect("background decoder must decode the cover");
        let cached_img = slint::Image::from_rgba8(decoded);
        let seq_now = next_art_lru_seq();
        DESKTOP_ART_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            cache.insert("alb-1".into(), (art_path.clone(), 1, seq_now, cached_img));
        });
        std::fs::remove_file(&art_path).unwrap();
        let loaded_cached = load_or_get_cached_art_image(&s, "alb-1");
        assert!(
            loaded_cached.is_some(),
            "must reuse cached slint::Image handle"
        );
        s.artwork_versions.insert("alb-1".into(), 2);
        assert!(
            load_or_get_cached_art_image(&s, "alb-1").is_none(),
            "version bump invalidates removed cover"
        );

        // 3. Reusing one mixer across Stop -> Play, manual track switch, and automatic next-track
        let wav_path = dir.join("multi.wav");
        std::fs::write(&wav_path, test_wav_with_silence_then_signal()).unwrap();
        let (mixer, mut mixer_rx) = rodio::mixer::mixer(
            std::num::NonZero::new(1).unwrap(),
            std::num::NonZero::new(8_000).unwrap(),
        );
        let stop_puller = Arc::new(AtomicBool::new(false));
        let stop_flag = stop_puller.clone();
        let puller = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                for _ in 0..80 {
                    let _ = mixer_rx.next();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });

        let (src1, ok1, _) = open_seekable_decoder(&wav_path, "wav").unwrap();
        assert!(ok1);
        let p1 = rodio::Player::connect_new(&mixer);
        p1.append(src1);
        assert!(!p1.empty());
        p1.stop();

        // Second player on the SAME persistent mixer (models Stop -> Play and next-track reuse)
        let (src2, ok2, _) = open_seekable_decoder(&wav_path, "wav").unwrap();
        assert!(ok2);
        let p2 = rodio::Player::connect_new(&mixer);
        p2.append(src2);
        std::thread::sleep(Duration::from_millis(20));
        assert!(!p2.empty());
        p2.try_seek(Duration::from_millis(2200)).unwrap();
        assert!(p2.get_pos() >= Duration::from_millis(2150));
        p2.pause();
        assert!(p2.is_paused());
        p2.play();
        assert!(!p2.is_paused());
        p2.stop();

        stop_puller.store(true, Ordering::Relaxed);
        let _ = puller.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ignored live-hardware benchmark capturing Desktop audio/artwork timings without touching running production.
    #[test]
    #[ignore]
    fn benchmark_desktop_play_subsystems() {
        let t_cold_sink = std::time::Instant::now();
        let sink = rodio::DeviceSinkBuilder::open_default_sink().unwrap();
        let cold_ms = t_cold_sink.elapsed().as_secs_f64() * 1000.0;

        let t_warm_p1 = std::time::Instant::now();
        let p1 = rodio::Player::connect_new(&sink.mixer());
        let p1_ms = t_warm_p1.elapsed().as_secs_f64() * 1000.0;
        p1.stop();

        let flac = std::path::Path::new(
            r"F:\Harmonia\music\1985 - Killing Is My Business... and Business Is Good! [restored]\01. Last RitesLoved to Deth.flac",
        );
        let dec_ms = if flac.exists() {
            let t_dec = std::time::Instant::now();
            let (_s, ok, dur) = open_seekable_decoder(flac, "flac").unwrap();
            let el = t_dec.elapsed().as_secs_f64() * 1000.0;
            println!("DESKTOP_BENCH flac_decoder_ms={el:.2} seekable={ok} dur={dur:?}");
            el
        } else {
            0.0
        };

        let art_dir = std::path::Path::new(r"F:\Harmonia\cache\artwork");
        let mut s_bench_paths = HashMap::new();
        let mut s_bench_vers = HashMap::new();
        if let Ok(entries) = std::fs::read_dir(art_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_file() {
                    if let Some(key) = p
                        .file_stem()
                        .and_then(|x| x.to_str())
                        .map(|s| s.to_string())
                    {
                        s_bench_paths.insert(key.clone(), p);
                        s_bench_vers.insert(key, 1);
                    }
                }
            }
        }
        let art_count = s_bench_paths.len();
        let rt = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let s = SharedState {
            runtime: rt,
            http_client: streaming::build_shared_http_client(),
            server_url: String::new(),
            pairing_server_url: String::new(),
            server_id: None,
            server_name: String::new(),
            endpoint_urls: Vec::new(),
            server_advertised_endpoints: Vec::new(),
            server_magic_dns: None,
            tailscale_status: tailscale::LocalTailscaleStatus::default(),
            discovered_servers: Vec::new(),
            explicit_connect_target: None,
            devices_poll_ticks: 0,
            token: String::new(),
            connected: false,
            albums: Vec::new(),
            artists: Vec::new(),
            tracks: Vec::new(),
            search_tracks: Vec::new(),
            search_offline_fallback: false,
            album_tracks: Vec::new(),
            artist_albums: Vec::new(),
            artist_tracks: Vec::new(),
            recent_track_ids: Vec::new(),
            selected_album_id: None,
            selected_artist_id: None,
            artist_names: HashMap::new(),
            album_titles: HashMap::new(),
            artwork_paths: s_bench_paths,
            artwork_versions: s_bench_vers,
            art_file_cache: BoundedFileCache::new(std::env::temp_dir().join("hb_art"), 4, 1024),
            audio_file_cache: BoundedFileCache::new(std::env::temp_dir().join("hb_aud"), 4, 1024),
            queue: Vec::new(),
            queue_index: None,
            shuffle: false,
            repeat_mode: RepeatMode::Off,
            repeat_album_id: None,
            shuffle_remaining: Vec::new(),
            shuffle_cycle: 0,
            current_track: None,
            current_duration_ms: 0,
            player: None,
            audio_sink: Arc::new(Mutex::new(None)),
            playing: false,
            paused: false,
            can_seek: false,
            is_seeking_drag: false,
            volume: 0.85,
            pre_mute_volume: 0.85,
            muted: false,
            devices: Vec::new(),
            pending_requests: Vec::new(),
            library_summary: String::new(),
            library_counts: None,
            last_search_query: String::new(),
            locale: Locale::En,
            prefs_path: None,
            status_state: StatusState::Offline,
            pairing_state: PairingState::None,
            approval_handoff: ApprovalHandoffController::default(),
            active_qr_uri: None,
            rendered_qr_scale: 1.0,
            ws_sync: WsSyncHandle::default(),
            revision_tracker: RevisionTracker::new(),
            playback_gen: 0,
            seek_gen: 0,
            pending_seek_until: None,
            seek_serial: Arc::new(tokio::sync::Mutex::new(())),
            active_stream_cancel: None,
            no_keyring: true,
            verify_mode: true,
            art_cache_dir: art_dir.to_path_buf(),
            lib_ui: LibraryUiState::default(),
            theme_ui: ThemeUiState::default(),
            playlist_ui: PlaylistUiState::default(),
        };
        // Bulk sync is hits-only: with an empty DESKTOP_ART_CACHE it must not
        // decode anything on the UI thread (decoding moved to the worker thread).
        let t_art_hits = std::time::Instant::now();
        let m1 = load_art_images(&s);
        let art_hits_ms = t_art_hits.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(m1.len(), 0, "hits-only bulk sync must not decode");
        println!(
            "DESKTOP_BENCH cold_sink_ms={cold_ms:.2} persistent_mixer_connect_ms={p1_ms:.2} dec_ms={dec_ms:.2} art_count={art_count} art_hits_only_ms={art_hits_ms:.3}"
        );
    }

    async fn spawn_mock_range_server(
        payload: Arc<Vec<u8>>,
        stall_forever: bool,
    ) -> (
        String,
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().unwrap();
        let req_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let req_count_srv = req_count.clone();
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    accept_res = listener.accept() => {
                        let Ok((mut sock, _)) = accept_res else { break; };
                        let data = payload.clone();
                        let count = req_count_srv.clone();
                        tokio::spawn(async move {
                            let mut buf = [0u8; 4096];
                            let n = match sock.read(&mut buf).await {
                                Ok(n) if n > 0 => n,
                                _ => return,
                            };
                            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            if stall_forever {
                                tokio::time::sleep(Duration::from_secs(30)).await;
                                return;
                            }
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let total = data.len() as u64;
                            let mut range_bounds: Option<(u64, u64)> = None;
                            for line in req.lines() {
                                let lower = line.to_ascii_lowercase();
                                if let Some(val) = lower.strip_prefix("range:") {
                                    if let Some(spec) = val.trim().strip_prefix("bytes=") {
                                        if let Some((s, e)) = spec.split_once('-') {
                                            if let Ok(start) = s.trim().parse::<u64>() {
                                                let end = if e.trim().is_empty() {
                                                    total.saturating_sub(1)
                                                } else {
                                                    e.trim().parse::<u64>().unwrap_or(total - 1).min(total - 1)
                                                };
                                                range_bounds = Some((start, end));
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some((start, end)) = range_bounds {
                                if start >= total || start > end {
                                    let hdr = format!(
                                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                    );
                                    let _ = sock.write_all(hdr.as_bytes()).await;
                                    return;
                                }
                                let slice = &data[start as usize..=end as usize];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{total}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    slice.len()
                                );
                                let _ = sock.write_all(hdr.as_bytes()).await;
                                let _ = sock.write_all(slice).await;
                            } else {
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                                );
                                let _ = sock.write_all(hdr.as_bytes()).await;
                                let _ = sock.write_all(&data).await;
                            }
                        });
                    }
                }
            }
        });

        (format!("http://{addr}"), req_count, stop_tx)
    }

    fn large_seek_wav_bytes() -> Vec<u8> {
        let sr = 44_100u32;
        let total_samples = sr * 10; // 10s mono -> 882,044 bytes (> 3 * 256 KiB windows)
        let data_bytes = total_samples * 2;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&sr.to_le_bytes());
        out.extend_from_slice(&(sr * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..total_samples {
            // [0..5s) = silence, [5..10s) = +/-8000 square wave
            let sample: i16 = if i < sr * 5 {
                0
            } else if (i / 20) % 2 == 0 {
                8000
            } else {
                -8000
            };
            out.extend_from_slice(&sample.to_le_bytes());
        }
        out
    }

    #[test]
    fn range_decoder_seeks_real_wav_and_mp3_over_mock_http_206_without_full_download() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = streaming::build_shared_http_client();

        // 1. Real 882 KiB WAV across 4x 256 KiB Range windows
        let wav = Arc::new(large_seek_wav_bytes());
        let (base_url, wav_reqs, wav_stop) =
            rt.block_on(spawn_mock_range_server(wav.clone(), false));
        let cancel_wav = StreamCancellation::new();
        let src_wav = rt
            .block_on(HttpRangeSource::open(
                rt.handle().clone(),
                client.clone(),
                &base_url,
                "wav-large",
                "tok",
                cancel_wav.clone(),
            ))
            .expect("open WAV range source");

        // Opening only fetches window 0 (plus async prefetch at most); never reads the tail windows up front.
        assert!(
            wav_reqs.load(std::sync::atomic::Ordering::SeqCst) <= 2,
            "open must only probe initial window"
        );
        let (mut wav_dec, wav_seekable, wav_dur) =
            open_seekable_decoder_from_range(src_wav, "wav").expect("open seekable WAV decoder");
        assert!(wav_seekable);
        assert!(wav_dur.is_some_and(|d| d.as_millis() >= 9900));

        // Jump straight to 6.5s (window 2/3) and verify waveform is the square wave, not silence.
        wav_dec
            .try_seek(Duration::from_millis(6500))
            .expect("forward seek over HTTP Range");
        let peak_late = (0..500)
            .filter_map(|_| wav_dec.next())
            .map(f32::abs)
            .fold(0.0f32, f32::max);
        assert!(
            peak_late > 0.1,
            "expected square wave after 6.5s seek, got {peak_late}"
        );

        // Seek back to 0.5s and verify silence.
        wav_dec
            .try_seek(Duration::from_millis(500))
            .expect("backward seek over HTTP Range");
        let peak_early = (0..500)
            .filter_map(|_| wav_dec.next())
            .map(f32::abs)
            .fold(0.0f32, f32::max);
        assert!(
            peak_early < 0.01,
            "expected silence at 0.5s, got {peak_early}"
        );
        drop(wav_dec);
        assert!(
            cancel_wav.is_cancelled(),
            "dropping last decoder handle cancels lifecycle"
        );
        let _ = wav_stop.send(());

        // 2. Real CBR MP3 > 256 KiB (320 frames = 334,080 bytes)
        let mp3 = Arc::new(test_cbr_mp3_bytes(320));
        let (mp3_url, _mp3_reqs, mp3_stop) = rt.block_on(spawn_mock_range_server(mp3, false));
        let cancel_mp3 = StreamCancellation::new();
        let src_mp3 = rt
            .block_on(HttpRangeSource::open(
                rt.handle().clone(),
                client,
                &mp3_url,
                "mp3-large",
                "tok",
                cancel_mp3,
            ))
            .expect("open MP3 range source");
        let (mut mp3_dec, mp3_seekable, mp3_dur) =
            open_seekable_decoder_from_range(src_mp3, "mp3").expect("open seekable MP3 decoder");
        assert!(mp3_seekable);
        assert!(mp3_dur.is_some_and(|d| d.as_millis() >= 8000));
        mp3_dec
            .try_seek(Duration::from_millis(6000))
            .expect("MP3 forward seek");
        mp3_dec
            .try_seek(Duration::from_millis(500))
            .expect("MP3 backward seek");
        let _ = mp3_stop.send(());
    }

    #[test]
    fn dispatch_async_seek_does_not_hold_shared_state_lock_and_honors_seek_gen() {
        let dir = std::env::temp_dir().join(format!("harmonia_async_seek_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let wav_path = dir.join("test_async_seek.wav");
        std::fs::write(&wav_path, test_wav_with_silence_then_signal()).unwrap();
        let (src, ok, _) = open_seekable_decoder(&wav_path, "wav").unwrap();
        assert!(ok);

        let (player, mut queue_rx) = rodio::Player::new();
        let player = Arc::new(player);
        player.append(src);

        let stall_pull = Arc::new(AtomicBool::new(true));
        let stop_pull = Arc::new(AtomicBool::new(false));
        let stall_clone = stall_pull.clone();
        let stop_clone = stop_pull.clone();
        let puller = std::thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                if stall_clone.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                for _ in 0..80 {
                    let _ = queue_rx.next();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });

        let rt = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let state = Arc::new(Mutex::new(SharedState {
            server_url: String::new(),
            pairing_server_url: String::new(),
            server_id: None,
            server_name: String::new(),
            endpoint_urls: Vec::new(),
            server_advertised_endpoints: Vec::new(),
            server_magic_dns: None,
            tailscale_status: tailscale::LocalTailscaleStatus::default(),
            discovered_servers: Vec::new(),
            explicit_connect_target: None,
            devices_poll_ticks: 0,
            http_client: streaming::build_shared_http_client(),
            token: String::new(),
            connected: false,
            albums: Vec::new(),
            artists: Vec::new(),
            tracks: Vec::new(),
            search_tracks: Vec::new(),
            search_offline_fallback: false,
            album_tracks: Vec::new(),
            artist_albums: Vec::new(),
            artist_tracks: Vec::new(),
            recent_track_ids: Vec::new(),
            selected_album_id: None,
            selected_artist_id: None,
            artist_names: HashMap::new(),
            album_titles: HashMap::new(),
            artwork_paths: HashMap::new(),
            artwork_versions: HashMap::new(),
            art_file_cache: BoundedFileCache::new(dir.join("art"), 4, 1024),
            audio_file_cache: BoundedFileCache::new(dir.join("audio"), 4, 1024),
            queue: Vec::new(),
            queue_index: None,
            shuffle: false,
            repeat_mode: RepeatMode::Off,
            repeat_album_id: None,
            shuffle_remaining: Vec::new(),
            shuffle_cycle: 0,
            current_track: None,
            current_duration_ms: 4_000,
            player: Some(player.clone()),
            audio_sink: Arc::new(Mutex::new(None)),
            playing: true,
            paused: false,
            can_seek: true,
            is_seeking_drag: false,
            volume: 0.85,
            pre_mute_volume: 0.85,
            muted: false,
            devices: Vec::new(),
            pending_requests: Vec::new(),
            library_summary: String::new(),
            library_counts: None,
            last_search_query: String::new(),
            locale: Locale::En,
            prefs_path: None,
            status_state: StatusState::Offline,
            pairing_state: PairingState::None,
            approval_handoff: ApprovalHandoffController::default(),
            active_qr_uri: None,
            rendered_qr_scale: 1.0,
            ws_sync: WsSyncHandle::default(),
            revision_tracker: RevisionTracker::new(),
            playback_gen: 1,
            seek_gen: 0,
            pending_seek_until: None,
            seek_serial: Arc::new(tokio::sync::Mutex::new(())),
            active_stream_cancel: None,
            no_keyring: true,
            verify_mode: true,
            art_cache_dir: dir.join("art_dir"),
            runtime: rt.clone(),
            lib_ui: LibraryUiState::default(),
            theme_ui: ThemeUiState::default(),
            playlist_ui: PlaylistUiState::default(),
        }));

        // Dispatch seek #1 while puller thread intentionally stalls try_seek's feedback channel:
        // SharedState lock MUST remain completely uncontended.
        let (target1, handle1) =
            dispatch_async_seek_inner(state.clone(), slint::Weak::default(), 0.25)
                .expect("dispatch seek #1");
        assert_eq!(target1, 1_000);
        assert!(
            state.try_lock().is_ok(),
            "SharedState mutex must NOT be held across async player.try_seek"
        );
        assert!(state.lock().unwrap().pending_seek_until.is_some());

        // Supersede seek #1 with seek #2 before releasing the puller.
        let (target2, handle2) =
            dispatch_async_seek_inner(state.clone(), slint::Weak::default(), 0.75)
                .expect("dispatch seek #2");
        assert_eq!(target2, 3_000);
        assert_eq!(state.lock().unwrap().seek_gen, 2);

        stall_pull.store(false, Ordering::Relaxed);
        rt.block_on(async {
            let _ = handle1.await;
            let _ = handle2.await;
        });

        assert!(
            state.lock().unwrap().pending_seek_until.is_none(),
            "latest completed seek_gen clears pending_seek_until"
        );
        assert!(
            player.get_pos() >= Duration::from_millis(2900),
            "player must reflect latest seek position (~3000ms), got {:?}",
            player.get_pos()
        );

        stop_pull.store(true, Ordering::Relaxed);
        let _ = puller.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stream_cancellation_aborts_stalled_range_open_immediately() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let payload = Arc::new(vec![0u8; 4096]);
        let (base_url, _reqs, stop_tx) = rt.block_on(spawn_mock_range_server(payload, true));
        let client = streaming::build_shared_http_client();
        let cancel = StreamCancellation::new();
        let cancel_trigger = cancel.clone();

        let started = Instant::now();
        let res = rt.block_on(async move {
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                cancel_trigger.cancel();
            });
            HttpRangeSource::open(
                tokio::runtime::Handle::current(),
                client,
                &base_url,
                "stalled-track",
                "tok",
                cancel,
            )
            .await
        });

        assert_eq!(res.err(), Some(streaming::RangeStreamError::Cancelled));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancelled Range open must unblock immediately instead of waiting for HTTP timeout"
        );
        let _ = stop_tx.send(());
    }
}

#[cfg(test)]
mod shuffle_repeat_tests {
    use super::*;

    fn track(n: u32, album: &str) -> Track {
        serde_json::from_value(serde_json::json!({
            "id": format!("bbbbbbbb-bbbb-4bbb-8bbb-{n:012x}"),
            "title": format!("Track {n}"), "duration_ms": 180000,
            "track_number": n as i32, "disc_number": 1, "album_id": album,
            "file_path": format!("/music/{n}.mp3"), "file_format": "mp3", "file_size": 1000,
            "bitrate": 320, "sample_rate": 44100, "channels": 2,
            "created_at": "2026-11-26T00:00:00Z", "updated_at": "2026-11-26T00:00:00Z",
            "artist_ids": []
        }))
        .unwrap()
    }

    fn make_state(
        queue: Vec<Track>,
        queue_index: Option<usize>,
        shuffle: bool,
        repeat_mode: RepeatMode,
    ) -> SharedState {
        let dir =
            std::env::temp_dir().join(format!("harmonia_shuffle_test_{}", std::process::id()));
        SharedState {
            runtime: Arc::new(tokio::runtime::Runtime::new().unwrap()),
            http_client: streaming::build_shared_http_client(),
            server_url: String::new(),
            pairing_server_url: String::new(),
            server_id: None,
            server_name: String::new(),
            endpoint_urls: Vec::new(),
            server_advertised_endpoints: Vec::new(),
            server_magic_dns: None,
            tailscale_status: tailscale::LocalTailscaleStatus::default(),
            discovered_servers: Vec::new(),
            explicit_connect_target: None,
            devices_poll_ticks: 0,
            token: String::new(),
            connected: false,
            albums: Vec::new(),
            artists: Vec::new(),
            tracks: Vec::new(),
            search_tracks: Vec::new(),
            search_offline_fallback: false,
            album_tracks: Vec::new(),
            artist_albums: Vec::new(),
            artist_tracks: Vec::new(),
            recent_track_ids: Vec::new(),
            selected_album_id: None,
            selected_artist_id: None,
            artist_names: HashMap::new(),
            album_titles: HashMap::new(),
            artwork_paths: HashMap::new(),
            artwork_versions: HashMap::new(),
            art_file_cache: BoundedFileCache::new(dir.join("art"), 4, 4096),
            audio_file_cache: BoundedFileCache::new(dir.join("audio"), 4, 1024 * 1024),
            queue,
            queue_index,
            shuffle,
            repeat_mode,
            repeat_album_id: None,
            shuffle_remaining: Vec::new(),
            shuffle_cycle: 0,
            current_track: None,
            current_duration_ms: 0,
            player: None,
            audio_sink: Arc::new(Mutex::new(None)),
            playing: false,
            paused: false,
            can_seek: false,
            is_seeking_drag: false,
            volume: 0.85,
            pre_mute_volume: 0.85,
            muted: false,
            devices: Vec::new(),
            pending_requests: Vec::new(),
            library_summary: String::new(),
            library_counts: None,
            last_search_query: String::new(),
            locale: Locale::En,
            prefs_path: None,
            status_state: StatusState::Offline,
            pairing_state: PairingState::None,
            approval_handoff: ApprovalHandoffController::default(),
            active_qr_uri: None,
            rendered_qr_scale: 1.0,
            ws_sync: WsSyncHandle::default(),
            revision_tracker: RevisionTracker::new(),
            playback_gen: 0,
            seek_gen: 0,
            pending_seek_until: None,
            seek_serial: Arc::new(tokio::sync::Mutex::new(())),
            active_stream_cancel: None,
            no_keyring: true,
            verify_mode: true,
            art_cache_dir: dir.join("art_dir"),
            lib_ui: LibraryUiState::default(),
            theme_ui: ThemeUiState::default(),
            playlist_ui: PlaylistUiState::default(),
        }
    }

    fn album_uid(slot: usize) -> String {
        format!("aaaaaaaa-aaaa-4aaa-8aaa-00000000000{:x}", slot % 16)
    }

    /// Maps distinct album labels to deterministic UUIDs in first-seen order.
    fn queue_of(albums: &[&str]) -> Vec<Track> {
        let mut slots: HashMap<&str, usize> = HashMap::new();
        albums
            .iter()
            .enumerate()
            .map(|(i, alb)| {
                let slot = match slots.get(alb) {
                    Some(s) => *s,
                    None => {
                        slots.insert(*alb, i % 16);
                        i % 16
                    }
                };
                track((i + 1) as u32, &album_uid(slot))
            })
            .collect()
    }

    #[test]
    fn empty_and_single_track_queues_are_safe() {
        let mut s = make_state(Vec::new(), None, true, RepeatMode::Album);
        assert_eq!(next_playback_index(&mut s), None);

        let mut s = make_state(queue_of(&["A"]), Some(0), true, RepeatMode::Off);
        assert_eq!(next_playback_index(&mut s), Some(0));
        assert_eq!(next_playback_index(&mut s), Some(0));

        let mut s = make_state(queue_of(&["A"]), Some(0), true, RepeatMode::Album);
        assert_eq!(next_playback_index(&mut s), Some(0));
    }

    #[test]
    fn shuffle_has_no_immediate_duplicates_until_cycle_exhausted() {
        let mut s = make_state(
            queue_of(&["A", "A", "A", "A", "A"]),
            Some(0),
            true,
            RepeatMode::Off,
        );
        let mut prev = 0usize;
        let mut seen = vec![0usize];
        for _ in 0..4 {
            let next = next_playback_index(&mut s).expect("advance");
            assert_ne!(next, prev, "immediate duplicate of index {prev}");
            assert!(!seen.contains(&next), "repeat before cycle exhausted");
            s.queue_index = Some(next);
            prev = next;
            seen.push(next);
        }
    }

    #[test]
    fn shuffle_pool_never_rebuilds_with_current_index_inside() {
        let mut s = make_state(queue_of(&["A", "A", "A"]), Some(1), true, RepeatMode::Off);
        s.shuffle_remaining = vec![0, 1, 2];
        // Manual selection of the current index removes it from the pool.
        s.shuffle_remaining.retain(|&i| i != 1);
        let next = next_playback_index(&mut s).unwrap();
        assert_ne!(next, 1);
    }

    #[test]
    fn repeat_off_advances_and_stops_at_end() {
        let mut s = make_state(queue_of(&["A", "A", "A"]), Some(0), false, RepeatMode::Off);
        assert_eq!(next_playback_index(&mut s), Some(1));
        s.queue_index = Some(1);
        assert_eq!(next_playback_index(&mut s), Some(2));
        s.queue_index = Some(2);
        assert_eq!(next_playback_index(&mut s), None);
    }

    #[test]
    fn repeat_track_replays_current() {
        let mut s = make_state(queue_of(&["A", "A"]), Some(0), false, RepeatMode::Track);
        assert_eq!(next_playback_index(&mut s), Some(0));
        s.queue_index = Some(1);
        assert_eq!(next_playback_index(&mut s), Some(1));
        assert_eq!(next_playback_index(&mut s), Some(1));
    }

    #[test]
    fn repeat_album_wraps_within_album_scope() {
        // Queue: A1 A2 B1 A3
        let mut s = make_state(
            queue_of(&["A", "A", "B", "A"]),
            Some(1),
            false,
            RepeatMode::Album,
        );
        // A2 -> A3, skipping B1.
        assert_eq!(next_playback_index(&mut s), Some(3));
        s.queue_index = Some(3);
        // End of queue: wrap to the first in-scope track, A1.
        assert_eq!(next_playback_index(&mut s), Some(0));
        assert_eq!(s.repeat_album_id.as_deref(), Some(album_uid(0).as_str()));
    }

    #[test]
    fn repeat_album_reanchors_on_manual_selection() {
        let mut s = make_state(
            queue_of(&["A", "A", "B", "A"]),
            Some(1),
            false,
            RepeatMode::Album,
        );
        assert_eq!(next_playback_index(&mut s), Some(3));
        // User manually selects B1 (index 2): scope re-anchors to B.
        s.queue_index = Some(2);
        // B is a single track in the queue: wraps to itself.
        assert_eq!(next_playback_index(&mut s), Some(2));
        assert_eq!(s.repeat_album_id.as_deref(), Some(album_uid(2).as_str()));
    }

    #[test]
    fn shuffle_with_repeat_album_stays_in_scope() {
        // Queue: A1 A2 A3 B1, start on A1.
        let mut s = make_state(
            queue_of(&["A", "A", "A", "B"]),
            Some(0),
            true,
            RepeatMode::Album,
        );
        let mut prev = 0usize;
        for _ in 0..8 {
            let next = next_playback_index(&mut s).expect("advance");
            assert_ne!(next, prev, "immediate duplicate of index {prev}");
            assert_eq!(s.queue[next].album_id, s.queue[0].album_id);
            s.queue_index = Some(next);
            prev = next;
        }
    }

    #[test]
    fn shuffle_avoids_duplicate_track_ids_even_when_queued_twice() {
        let alb = album_uid(0);
        let dup_a = track(1, &alb);
        let t2 = track(2, &alb);
        let t3 = track(3, &alb);
        let mut s = make_state(
            vec![dup_a.clone(), dup_a, t2, t3],
            Some(0),
            true,
            RepeatMode::Off,
        );
        let next = next_playback_index(&mut s).expect("advance");
        assert!(
            next == 2 || next == 3,
            "should avoid duplicate track id at index 1, got {next}"
        );
    }

    #[test]
    fn shuffle_multi_cycle_varies_order_and_never_repeats_immediately() {
        let mut s = make_state(
            queue_of(&["A", "A", "A", "A"]),
            Some(0),
            true,
            RepeatMode::Off,
        );
        let mut prev = 0usize;
        let mut history = Vec::new();
        for _ in 0..18 {
            let next = next_playback_index(&mut s).expect("advance");
            assert_ne!(next, prev, "immediate duplicate of index {prev}");
            s.queue_index = Some(next);
            prev = next;
            history.push(next);
        }
        assert!(s.shuffle_cycle >= 4);
        assert_ne!(history[0..6], history[6..12]);
    }

    #[test]
    fn prev_playback_index_honors_repeat_album_scope_and_prunes_shuffle_pool() {
        // Queue: A1 A2 B1 A3
        let mut s = make_state(
            queue_of(&["A", "A", "B", "A"]),
            Some(3),
            true,
            RepeatMode::Album,
        );
        s.shuffle_remaining = vec![0, 1];
        // Prev from A3 (3) skips B1 (2) and selects A2 (1), removing 1 from shuffle pool.
        assert_eq!(prev_playback_index(&mut s), Some(1));
        assert!(!s.shuffle_remaining.contains(&1));
        assert_eq!(prev_playback_index(&mut s), Some(0));
        // Prev from first in-scope track A1 (0) wraps to last in-scope track A3 (3).
        assert_eq!(prev_playback_index(&mut s), Some(3));
    }

    #[test]
    fn task5_library_folder_validation_persistence_and_state_isolation() {
        let root = std::env::temp_dir().join(format!("harmonia_d_folder_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let music_ok = root.join("MusicOk");
        let music_next = root.join("MusicNext");
        let art_internal = root.join("art_cache");
        let file_not_dir = root.join("track.flac");
        std::fs::create_dir_all(&music_ok).unwrap();
        std::fs::create_dir_all(&music_next).unwrap();
        std::fs::create_dir_all(&art_internal).unwrap();
        std::fs::write(&file_not_dir, b"abc").unwrap();

        // 1. Empty, missing, file-as-dir, internal-dir, and system root are rejected
        assert_eq!(
            folder_picker::validate_music_folder_local("   ", &[]),
            Err(folder_picker::FolderValidationError::Empty)
        );
        assert!(matches!(
            folder_picker::validate_music_folder_local(
                &root.join("Missing").to_string_lossy(),
                &[]
            ),
            Err(folder_picker::FolderValidationError::NotFound(_))
        ));
        assert!(matches!(
            folder_picker::validate_music_folder_local(&file_not_dir.to_string_lossy(), &[]),
            Err(folder_picker::FolderValidationError::NotADirectory(_))
        ));
        assert!(matches!(
            folder_picker::validate_music_folder_local(
                &art_internal.to_string_lossy(),
                &[art_internal.as_path()],
            ),
            Err(folder_picker::FolderValidationError::InternalAppDir(_))
        ));
        #[cfg(target_os = "windows")]
        {
            assert!(matches!(
                folder_picker::validate_music_folder_local("C:\\", &[]),
                Err(folder_picker::FolderValidationError::SystemOrRoot(_))
            ));
        }

        // 2. Valid directory passes & normalizes cleanly
        let ok_res = folder_picker::validate_music_folder_local(
            &music_ok.to_string_lossy(),
            &[art_internal.as_path()],
        );
        assert!(ok_res.is_ok());

        // 3. Prefs persistence keeps unrelated locale / URL / playback keys intact
        let prefs = root.join("prefs.json");
        i18n::save_persisted_locale(&prefs, Locale::En).unwrap();
        i18n::save_server_url(&prefs, "http://127.0.0.1:8083").unwrap();
        i18n::save_playback_prefs(&prefs, true, RepeatMode::Track).unwrap();
        i18n::save_library_folder_path(&prefs, &music_ok.to_string_lossy()).unwrap();

        assert_eq!(
            i18n::load_library_folder_path(Some(&prefs)).as_deref(),
            Some(music_ok.to_string_lossy().as_ref())
        );
        assert_eq!(i18n::load_persisted_locale(Some(&prefs)), Locale::En);
        assert_eq!(
            i18n::load_server_url(Some(&prefs)).as_deref(),
            Some("http://127.0.0.1:8083")
        );
        assert_eq!(
            i18n::load_playback_prefs(Some(&prefs)),
            (true, RepeatMode::Track)
        );

        // 4. LibraryUiState clearly separates indexed_dir vs selected_dir and revert is non-destructive
        let mut ui = LibraryUiState::default();
        ui.apply_server_folder_config(&harmonia_shared::LibraryFolderConfig {
            selected_dir: music_ok.to_string_lossy().to_string(),
            indexed_dir: Some(music_ok.to_string_lossy().to_string()),
            dir_exists: true,
            dir_readable: true,
            validation_error: None,
            pending_scan: false,
        });
        assert!(!ui.library_folder_dirty);

        ui.apply_local_selection(music_next.to_string_lossy().to_string());
        assert!(ui.library_folder_dirty);
        assert_eq!(ui.library_indexed_dir, music_ok.to_string_lossy().as_ref());
        assert_eq!(
            ui.library_selected_dir,
            music_next.to_string_lossy().as_ref()
        );

        ui.revert_to_indexed();
        assert!(!ui.library_folder_dirty);
        assert_eq!(ui.library_selected_dir, music_ok.to_string_lossy().as_ref());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn task7_scan_progress_reporting_never_fabricates_percentages_and_localizes_stages() {
        let mut st = harmonia_shared::ScanProgressStatus {
            active: true,
            stage: "discovering".to_string(),
            files_discovered: 0,
            files_processed: 0,
            ..Default::default()
        };
        assert_eq!(compute_scan_progress_bar(&st), (false, 0.0));
        assert!(i18n::format_scan_status_line(Locale::Ru, &st).contains("Поиск"));
        assert!(i18n::format_scan_status_line(Locale::En, &st).contains("Discovering"));

        st.stage = "reconciling".to_string();
        st.files_discovered = 40;
        assert_eq!(compute_scan_progress_bar(&st), (false, 0.0));

        st.stage = "reading_metadata".to_string();
        st.files_processed = 20;
        let (measurable, ratio) = compute_scan_progress_bar(&st);
        assert!(measurable);
        assert!((ratio - 0.5).abs() < 0.001);
        assert!(i18n::format_scan_status_line(Locale::Ru, &st).contains("20 из 40"));

        st.active = false;
        st.stage = "error".to_string();
        st.message = Some("permission denied".to_string());
        assert_eq!(compute_scan_progress_bar(&st), (false, 0.0));
        assert!(i18n::format_scan_status_line(Locale::En, &st).contains("preserved"));
    }

    #[test]
    fn task8_metadata_edit_validation_multi_artist_and_diff_summary() {
        // 1. Multi-artist semicolon & comma parsing with deduplication
        let parsed = parse_metadata_edit_inputs(
            Locale::En,
            "  Midnight Echo ",
            "AC/DC, Guest One; guest one; Кино",
            "Live Album",
            "1991",
            "Hard Rock",
            false,
        )
        .unwrap();
        assert_eq!(parsed.title, "Midnight Echo");
        assert_eq!(parsed.artists, vec!["AC/DC", "Guest One", "Кино"]);
        assert_eq!(parsed.year, Some(1991));
        assert_eq!(parsed.genre.as_deref(), Some("Hard Rock"));
        assert!(!parsed.write_source_file);

        // 2. Empty title, empty artist, and invalid year are rejected cleanly
        assert!(
            parse_metadata_edit_inputs(Locale::Ru, "   ", "Кино", "Альбом", "", "", false).is_err()
        );
        assert!(
            parse_metadata_edit_inputs(Locale::Ru, "Track", " , ; ", "Альбом", "", "", false)
                .is_err()
        );
        assert!(parse_metadata_edit_inputs(
            Locale::En,
            "Track",
            "Artist",
            "Album",
            "9999",
            "",
            true
        )
        .is_err());

        // 3. Diff summary accurately lists changed fields in active locale
        let base = MetadataEditBaseline {
            track_id: "id-1".into(),
            title: "Track".into(),
            artists_csv: "Artist A".into(),
            album: "Album 1".into(),
            year: "2020".into(),
            genre: "Rock".into(),
        };
        assert_eq!(
            format_metadata_diff_summary(
                Locale::En,
                &base,
                "Track",
                "Artist A",
                "Album 1",
                "2020",
                "Rock",
            ),
            ""
        );
        let summary_ru = format_metadata_diff_summary(
            Locale::Ru,
            &base,
            "Track (Remaster)",
            "Artist A, Guest B",
            "Album 1",
            "2024",
            "Rock",
        );
        assert!(summary_ru.contains("Название"));
        assert!(summary_ru.contains("Исполнители"));
        assert!(summary_ru.contains("Год"));
    }

    fn make_test_shared_state(locale: Locale) -> SharedState {
        let tmp = std::env::temp_dir().join(format!(
            "harmonia_stage2_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let rt = Arc::new(tokio::runtime::Runtime::new().unwrap());
        SharedState {
            runtime: rt,
            http_client: streaming::build_shared_http_client(),
            server_url: String::new(),
            pairing_server_url: String::new(),
            server_id: None,
            server_name: String::new(),
            endpoint_urls: Vec::new(),
            server_advertised_endpoints: Vec::new(),
            server_magic_dns: None,
            tailscale_status: tailscale::LocalTailscaleStatus::default(),
            discovered_servers: Vec::new(),
            explicit_connect_target: None,
            devices_poll_ticks: 0,
            token: String::new(),
            connected: false,
            albums: Vec::new(),
            artists: Vec::new(),
            tracks: Vec::new(),
            search_tracks: Vec::new(),
            search_offline_fallback: false,
            album_tracks: Vec::new(),
            artist_albums: Vec::new(),
            artist_tracks: Vec::new(),
            recent_track_ids: Vec::new(),
            selected_album_id: None,
            selected_artist_id: None,
            artist_names: HashMap::new(),
            album_titles: HashMap::new(),
            artwork_paths: HashMap::new(),
            artwork_versions: HashMap::new(),
            art_file_cache: BoundedFileCache::new(tmp.join("art"), 4, 1024),
            audio_file_cache: BoundedFileCache::new(tmp.join("audio"), 4, 1024),
            queue: Vec::new(),
            queue_index: None,
            shuffle: false,
            repeat_mode: RepeatMode::Off,
            repeat_album_id: None,
            shuffle_remaining: Vec::new(),
            shuffle_cycle: 0,
            current_track: None,
            current_duration_ms: 0,
            player: None,
            audio_sink: Arc::new(Mutex::new(None)),
            playing: false,
            paused: false,
            can_seek: false,
            is_seeking_drag: false,
            volume: 0.85,
            pre_mute_volume: 0.85,
            muted: false,
            devices: Vec::new(),
            pending_requests: Vec::new(),
            library_summary: String::new(),
            library_counts: None,
            last_search_query: String::new(),
            locale,
            prefs_path: None,
            status_state: StatusState::Offline,
            pairing_state: PairingState::None,
            approval_handoff: ApprovalHandoffController::default(),
            active_qr_uri: None,
            rendered_qr_scale: 1.0,
            ws_sync: WsSyncHandle::default(),
            revision_tracker: RevisionTracker::new(),
            playback_gen: 0,
            seek_gen: 0,
            pending_seek_until: None,
            seek_serial: Arc::new(tokio::sync::Mutex::new(())),
            active_stream_cancel: None,
            no_keyring: true,
            verify_mode: true,
            art_cache_dir: tmp.join("art"),
            lib_ui: LibraryUiState::default(),
            theme_ui: ThemeUiState::default(),
            playlist_ui: PlaylistUiState::default(),
        }
    }

    #[test]
    fn task9_offline_search_and_best_display_build_all_entity_types() {
        let ar_bjork_id = "10000000-0000-0000-0000-000000000001";
        let ar_guest_id = "10000000-0000-0000-0000-000000000002";
        let alb_post_id = "20000000-0000-0000-0000-000000000001";
        let tr_elka_id = "30000000-0000-0000-0000-000000000001";
        let tr_hyper_id = "30000000-0000-0000-0000-000000000002";

        let ar_bjork: Artist = serde_json::from_value(serde_json::json!({
            "id": ar_bjork_id, "name": "Björk", "sort_name": null, "biography": null,
            "image_path": null, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        })).unwrap();
        let ar_guest: Artist = serde_json::from_value(serde_json::json!({
            "id": ar_guest_id, "name": "Guest Feat", "sort_name": null, "biography": null,
            "image_path": null, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        })).unwrap();
        let alb_post: Album = serde_json::from_value(serde_json::json!({
            "id": alb_post_id, "title": "Post", "album_artist_id": ar_bjork_id,
            "release_date": null, "year": 1995, "description": null, "album_type": null,
            "cover_path": null, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        })).unwrap();
        let tr_elka: Track = serde_json::from_value(serde_json::json!({
            "id": tr_elka_id, "album_id": alb_post_id, "title": "Ёлка", "track_number": 1, "disc_number": 1,
            "duration_ms": 180000, "file_path": "/music/elka.flac", "file_format": "flac", "file_size": 1000,
            "bitrate": null, "sample_rate": 44100, "channels": 2, "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z", "artist_ids": [ar_bjork_id]
        })).unwrap();
        let tr_hyper: Track = serde_json::from_value(serde_json::json!({
            "id": tr_hyper_id, "album_id": alb_post_id, "title": "Hyperballad", "track_number": 2, "disc_number": 1,
            "duration_ms": 320000, "file_path": "/music/hyper.flac", "file_format": "flac", "file_size": 1000,
            "bitrate": null, "sample_rate": 44100, "channels": 2, "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z", "artist_ids": [ar_bjork_id, ar_guest_id]
        })).unwrap();

        let mut s = make_test_shared_state(Locale::En);
        s.artists = vec![ar_bjork, ar_guest];
        s.albums = vec![alb_post];
        s.tracks = vec![tr_elka, tr_hyper];
        s.artist_names.insert(ar_bjork_id.into(), "Björk".into());
        s.artist_names
            .insert(ar_guest_id.into(), "Guest Feat".into());
        s.album_titles.insert(alb_post_id.into(), "Post".into());

        let arts = HashMap::new();

        // 1. Diacritic query matches Artist best result
        let resp_artist = search_catalog(&s.artists, &s.albums, &s.tracks, "bjork");
        s.apply_search_response("bjork".into(), resp_artist, true);
        let disp_artist = build_search_best_display(&s, &arts);
        assert_eq!(disp_artist.kind, "artist");
        assert_eq!(disp_artist.title, "Björk");
        assert!(disp_artist.subtitle.contains("album"));

        // 2. Album query matches Album best result with year + track count
        let resp_album = search_catalog(&s.artists, &s.albums, &s.tracks, "post");
        s.apply_search_response("post".into(), resp_album, false);
        let disp_album = build_search_best_display(&s, &arts);
        assert_eq!(disp_album.kind, "album");
        assert_eq!(disp_album.title, "Post");
        assert!(disp_album.subtitle.contains("1995"));
        assert!(disp_album.subtitle.contains("Björk"));

        // 3. Cyrillic ё/е normalization matches Track best result + featured search matches collaboration
        let resp_track = search_catalog(&s.artists, &s.albums, &s.tracks, "елка");
        s.apply_search_response("елка".into(), resp_track, true);
        let disp_track = build_search_best_display(&s, &arts);
        assert_eq!(disp_track.kind, "track");
        assert_eq!(disp_track.title, "Ёлка");
        assert!(disp_track.subtitle.contains("Post"));

        let resp_feat = search_catalog(&s.artists, &s.albums, &s.tracks, "guest feat");
        assert_eq!(resp_feat.tracks.len(), 1);
        assert_eq!(resp_feat.tracks[0].title, "Hyperballad");

        s.clear_search();
        assert_eq!(build_search_best_display(&s, &arts).kind, "");
    }

    #[test]
    fn task10_album_sorting_missing_year_direction_attribution_and_grouping() {
        use slint::Model;
        let mut s = make_test_shared_state(Locale::Ru);
        let arts = HashMap::new();

        // Empty state is safe
        assert!(sort_albums_for_view(&s).is_empty());
        assert!(build_album_groups_for_view(&[], &s, &arts).is_empty());

        let mk_artist = |id: &str, name: &str, sort_name: Option<&str>| -> Artist {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "name": name,
                "sort_name": sort_name,
                "biography": null,
                "image_path": null,
                "created_at": "2026-01-01T00:00:00Z",
                "updated_at": "2026-01-01T00:00:00Z"
            }))
            .unwrap()
        };
        let mk_album = |id: &str, title: &str, aid: Option<&str>, year: Option<i32>| -> Album {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "title": title,
                "album_artist_id": aid,
                "release_date": null,
                "year": year,
                "description": null,
                "album_type": null,
                "cover_path": null,
                "created_at": "2026-01-01T00:00:00Z",
                "updated_at": "2026-01-01T00:00:00Z"
            }))
            .unwrap()
        };
        let mk_track = |id: &str, title: &str, alb: &str, aids: &[&str]| -> Track {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "album_id": alb,
                "title": title,
                "track_number": 1,
                "disc_number": 1,
                "duration_ms": 180000,
                "file_path": "/music/x.flac",
                "file_format": "flac",
                "file_size": 1000,
                "bitrate": null,
                "sample_rate": 44100,
                "channels": 2,
                "created_at": "2026-01-01T00:00:00Z",
                "updated_at": "2026-01-01T00:00:00Z",
                "artist_ids": aids
            }))
            .unwrap()
        };

        let ar_alpha = "a0000000-0000-0000-0000-000000000001";
        let ar_zulu = "a0000000-0000-0000-0000-000000000002";
        let ar_guest = "a0000000-0000-0000-0000-000000000003";

        let alb_z_old = "b0000000-0000-0000-0000-000000000001"; // Zulu, 1991
        let alb_a_new = "b0000000-0000-0000-0000-000000000002"; // Alpha, 2022 (has guest track!)
        let alb_a_old = "b0000000-0000-0000-0000-000000000003"; // Alpha, 1998
        let alb_a_noyear = "b0000000-0000-0000-0000-000000000004"; // Alpha, None
        let alb_comp = "b0000000-0000-0000-0000-000000000005"; // Compilation (None album_artist_id, 2005)
        let alb_unk = "b0000000-0000-0000-0000-000000000006"; // No artist, zero year (Some(0))

        s.artists = vec![
            mk_artist(ar_alpha, "The Alpha Band", Some("Alpha Band, The")),
            mk_artist(ar_zulu, "Zulu", None),
            mk_artist(ar_guest, "Guest Star", None),
        ];
        for a in &s.artists {
            s.artist_names.insert(a.id.to_string(), a.name.clone());
        }
        s.albums = vec![
            mk_album(alb_z_old, "Zebra Dawn", Some(ar_zulu), Some(1991)),
            mk_album(alb_a_new, "Midnight Feature", Some(ar_alpha), Some(2022)),
            mk_album(alb_a_old, "Early Tape", Some(ar_alpha), Some(1998)),
            mk_album(alb_a_noyear, "Undated Demos", Some(ar_alpha), None),
            mk_album(alb_comp, "Festival Live", None, Some(2005)),
            mk_album(alb_unk, "Mystery Bootleg", None, Some(0)),
        ];
        for al in &s.albums {
            s.album_titles.insert(al.id.to_string(), al.title.clone());
        }
        s.tracks = vec![
            mk_track(
                "c0000000-0000-0000-0000-000000000001",
                "Duet",
                alb_a_new,
                &[ar_alpha, ar_guest],
            ),
            mk_track(
                "c0000000-0000-0000-0000-000000000002",
                "Comp 1",
                alb_comp,
                &[ar_alpha],
            ),
            mk_track(
                "c0000000-0000-0000-0000-000000000003",
                "Comp 2",
                alb_comp,
                &[ar_zulu],
            ),
        ];

        // 1. Release Year Descending: 2022 -> 2005 -> 1998 -> 1991 -> missing years (None & 0 sorted deterministically at end!)
        s.lib_ui.album_sort_mode = AlbumSortMode::ReleaseYear;
        s.lib_ui.album_sort_dir = SortDirection::Desc;
        let desc_titles: Vec<&str> = sort_albums_for_view(&s)
            .into_iter()
            .map(|(a, _)| a.title.as_str())
            .collect();
        assert_eq!(
            desc_titles,
            vec![
                "Midnight Feature",
                "Festival Live",
                "Early Tape",
                "Zebra Dawn",
                "Mystery Bootleg",
                "Undated Demos",
            ]
        );

        // 2. Release Year Ascending: 1991 -> 1998 -> 2005 -> 2022 -> missing STILL at end (never 0!)
        s.lib_ui.album_sort_dir = SortDirection::Asc;
        let asc_titles: Vec<&str> = sort_albums_for_view(&s)
            .into_iter()
            .map(|(a, _)| a.title.as_str())
            .collect();
        assert_eq!(
            asc_titles,
            vec![
                "Zebra Dawn",
                "Early Tape",
                "Festival Live",
                "Midnight Feature",
                "Mystery Bootleg",
                "Undated Demos",
            ]
        );

        // Grouping by Release Year groups missing & Some(0) under localized Unknown Year at end
        let sorted_yr = sort_albums_for_view(&s);
        let yr_groups = build_album_groups_for_view(&sorted_yr, &s, &arts);
        assert_eq!(yr_groups.last().unwrap().title.as_str(), "Год не указан");
        assert_eq!(yr_groups.last().unwrap().albums.row_count(), 2);

        // 3. Artist sort (A-Z via sort_name, compilation as Various Artists, missing at end, no duplication of multi-artist album)
        s.lib_ui.album_sort_mode = AlbumSortMode::Artist;
        s.lib_ui.album_sort_dir = SortDirection::Asc;
        let artist_sorted = sort_albums_for_view(&s);
        assert_eq!(artist_sorted.len(), 6);
        let artist_titles: Vec<&str> = artist_sorted
            .iter()
            .map(|(a, _)| a.title.as_str())
            .collect();
        assert_eq!(
            artist_titles,
            vec![
                "Early Tape",       // Alpha 1998
                "Midnight Feature", // Alpha 2022
                "Undated Demos",    // Alpha missing year
                "Zebra Dawn",       // Zulu
                "Festival Live",    // Various Artists
                "Mystery Bootleg",  // Unknown Artist
            ]
        );
        assert_eq!(
            build_album_item(&s.albums[4], &s, &arts).artist.as_str(),
            "Разные исполнители"
        );

        // 4. Title Asc & Desc
        s.lib_ui.album_sort_mode = AlbumSortMode::Title;
        s.lib_ui.album_sort_dir = SortDirection::Desc;
        let title_desc: Vec<&str> = sort_albums_for_view(&s)
            .into_iter()
            .map(|(a, _)| a.title.as_str())
            .collect();
        assert_eq!(title_desc[0], "Zebra Dawn");
        assert_eq!(*title_desc.last().unwrap(), "Early Tape");

        // 5. Release Year grouped by Artist (newest first within artist, missing year last within artist)
        s.lib_ui.album_sort_mode = AlbumSortMode::YearGroupedByArtist;
        s.lib_ui.album_sort_dir = SortDirection::Desc;
        let grouped_input = sort_albums_for_view(&s);
        let art_groups = build_album_groups_for_view(&grouped_input, &s, &arts);
        assert_eq!(art_groups.len(), 4); // The Alpha Band, Zulu, Разные исполнители, Неизвестный исполнитель
        assert_eq!(art_groups[0].title.as_str(), "The Alpha Band");
        assert_eq!(art_groups[0].albums.row_count(), 3);
        assert_eq!(
            art_groups[0].albums.row_data(0).unwrap().title.as_str(),
            "Midnight Feature"
        );
        assert_eq!(
            art_groups[0].albums.row_data(1).unwrap().title.as_str(),
            "Early Tape"
        );
        assert_eq!(
            art_groups[0].albums.row_data(2).unwrap().title.as_str(),
            "Undated Demos"
        );
    }

    #[test]
    fn stage3_desktop_theme_language_and_artwork_cropper_controls() {
        // 1. Default theme & localization contract (Russian default + Soft Blue #78BFE8, zero #4FC390)
        let def_theme = CustomThemeConfig::default();
        assert_eq!(def_theme.accent.to_hex(), "#78BFE8");
        assert_ne!(def_theme.accent.to_hex(), "#4FC390");

        let prefs_dir = std::env::temp_dir().join(format!(
            "harmonia_stage3_desk_{}",
            harmonia_shared::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&prefs_dir).unwrap();
        let prefs_path = prefs_dir.join("prefs.json");

        assert_eq!(i18n::resolve_initial_locale(Some(&prefs_path)), Locale::Ru);
        let ru_copy = i18n::ui_copy(Locale::Ru);
        let en_copy = i18n::ui_copy(Locale::En);
        assert_eq!(ru_copy.nav_playlists, "Плейлисты");
        assert_eq!(en_copy.nav_playlists, "Playlists");
        assert_eq!(
            i18n::format_playlist_added(Locale::Ru, "Mix"),
            "Добавлено в плейлист «Mix»"
        );
        assert_eq!(
            i18n::format_playlist_duplicate(Locale::En, "Mix"),
            "Track is already in \"Mix\""
        );

        // 2. Theme validation + HSV/RGB/HEX sync + cancel preview + custom palette persistence
        let mut ed = ThemeEditorState::new(Default::default());
        ed.target = ThemeColorTarget::Accent;
        assert!(ed.apply_hex("#55BDF0").is_ok());
        assert!(ed.dirty);
        assert_eq!(ed.preview.accent.to_hex(), "#55BDF0");
        ed.cancel_preview();
        assert!(!ed.dirty);
        assert_eq!(ed.preview.accent.to_hex(), "#78BFE8");

        // Unrestricted Accent & Background: low-contrast colors are allowed and persisted without blocking
        ed.target = ThemeColorTarget::Accent;
        assert!(ed.apply_hex("#080A0C").is_ok());
        assert!(ed.preview.allow_low_contrast);

        // Save custom palette & persist
        ed.apply_hex("#64B5F6").unwrap();
        let saved_prefs = ed.save_custom_palette("Midnight Ocean").unwrap();
        i18n::save_theme_prefs(&prefs_path, &saved_prefs).unwrap();
        let reloaded = i18n::load_theme_prefs(Some(&prefs_path));
        assert_eq!(reloaded.active.accent.to_hex(), "#64B5F6");
        assert!(!reloaded.saved_palettes.is_empty());

        // 3. Cropper & validation: valid PNG resize + corrupt/oversize localized error
        let rgba: Vec<u8> = (0..(8 * 6))
            .flat_map(|i| [((i * 5) as u8), 160, 220, 255])
            .collect();
        let crop = normalized_square_crop(8, 6, 0.5, 0.5, 0.8).unwrap();
        let png = crop_resize_encode_png(&rgba, 8, 6, crop, 64).unwrap();
        let info = inspect_image_bytes(&png).unwrap();
        assert_eq!((info.width, info.height), (64, 64));

        let err_big = i18n::format_artwork_error(
            Locale::En,
            &harmonia_shared::artwork::ArtworkValidationError::FileTooLarge {
                size_bytes: MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES + 1,
                max_bytes: MAX_PLAYLIST_ARTWORK_UPLOAD_BYTES,
            },
        );
        assert!(err_big.contains("10 MiB"));

        let _ = std::fs::remove_dir_all(&prefs_dir);
    }

    #[test]
    fn stage3_desktop_playlist_unavailable_fallback_and_mock_sync_roundtrip() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut s = make_state(Vec::new(), None, false, RepeatMode::Off);
        let rt = s.runtime.clone();

        // Seed 2 catalog tracks, build PlaylistDetail with 1 available + 1 unavailable track
        let alb_id = harmonia_shared::Uuid::new_v4();
        let ar_id = harmonia_shared::Uuid::new_v4();
        let t_ok_id = harmonia_shared::Uuid::new_v4();
        let t_gone_id = harmonia_shared::Uuid::new_v4();
        s.artists.push(Artist {
            id: ar_id,
            name: "Desktop Artist".into(),
            sort_name: None,
            biography: None,
            image_path: None,
            created_at: "t".into(),
            updated_at: "t".into(),
        });
        s.artist_names
            .insert(ar_id.to_string(), "Desktop Artist".into());
        s.albums.push(Album {
            id: alb_id,
            title: "Desktop Album".into(),
            release_date: None,
            year: Some(2026),
            album_artist_id: Some(ar_id),
            cover_path: None,
            description: None,
            album_type: None,
            created_at: "t".into(),
            updated_at: "t".into(),
        });
        s.album_titles
            .insert(alb_id.to_string(), "Desktop Album".into());
        let ok_track = Track {
            id: t_ok_id,
            title: "Available Song".into(),
            duration_ms: 180_000,
            track_number: 1,
            disc_number: 1,
            album_id: alb_id,
            file_path: "/music/a.flac".into(),
            file_format: "flac".into(),
            file_size: 1024,
            bitrate: None,
            sample_rate: Some(44100),
            channels: Some(2),
            created_at: "t".into(),
            updated_at: "t".into(),
            artist_ids: vec![ar_id],
            artist_credits: Vec::new(),
            is_available: true,
        };
        s.tracks.push(ok_track.clone());

        let pid = harmonia_shared::Uuid::new_v4();
        let detail = PlaylistDetail {
            playlist: Playlist {
                id: pid,
                name: "Offline Check".into(),
                description: None,
                artwork_path: None,
                revision: 3,
                track_count: 2,
                has_artwork: false,
                artwork_updated_at: None,
                created_at: "t".into(),
                updated_at: "t".into(),
            },
            tracks: vec![
                PlaylistTrackEntry {
                    id: harmonia_shared::Uuid::new_v4(),
                    playlist_id: pid,
                    track_id: Some(t_ok_id),
                    position: 0,
                    fallback_title: Some("Available Song".into()),
                    fallback_artist: Some("Desktop Artist".into()),
                    fallback_album: Some("Desktop Album".into()),
                    is_available: true,
                    added_at: "t".into(),
                },
                PlaylistTrackEntry {
                    id: harmonia_shared::Uuid::new_v4(),
                    playlist_id: pid,
                    track_id: Some(t_gone_id),
                    position: 1,
                    fallback_title: Some("Removed Song".into()),
                    fallback_artist: Some("Ghost Artist".into()),
                    fallback_album: Some("Ghost Album".into()),
                    is_available: false,
                    added_at: "t".into(),
                },
            ],
        };

        // Play/queue resolution skips unavailable entry without crashing
        let playable = resolve_playlist_playable_tracks(Some(&detail), &s.tracks);
        assert_eq!(playable.len(), 1);
        assert_eq!(playable[0].id, t_ok_id);

        let arts = HashMap::new();
        let row_gone = build_playlist_track_item(&detail.tracks[1], &s, "", &arts);
        assert!(!row_gone.is_available);
        assert_eq!(row_gone.title.as_str(), "Removed Song");

        // Mock HTTP server testing ApiClient duplicate / 409 conflict handling cleanly
        let (tx_port, rx_port) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let local_rt = tokio::runtime::Runtime::new().unwrap();
            local_rt.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                tx_port.send(addr.port()).unwrap();
                for idx in 0..2 {
                    let (mut sock, _) = listener.accept().await.unwrap();
                    let mut buf = [0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let (status, body) = if idx == 0 {
                        (
                            "409 Conflict",
                            serde_json::json!({
                                "error": "track already exists in playlist",
                                "duplicate": true,
                                "current_revision": 3
                            })
                            .to_string(),
                        )
                    } else {
                        (
                            "409 Conflict",
                            serde_json::json!({
                                "error": "playlist revision conflict",
                                "current_revision": 4
                            })
                            .to_string(),
                        )
                    };
                    let resp = format!(
                        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        status,
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                }
            });
        });

        let port = rx_port.recv().unwrap();
        let client = ApiClient::new(&format!("http://127.0.0.1:{}", port), "tok");
        let err_dup = rt
            .block_on(client.add_playlist_track_with_revision(
                pid,
                &AddPlaylistTrackRequest {
                    track_id: t_ok_id,
                    expected_revision: Some(3),
                },
            ))
            .unwrap_err();
        assert!(matches!(
            err_dup,
            SharedError::Conflict { current_revision: Some(3), ref message }
            if message.contains("already exists in playlist")
        ));

        let err_rev = rt
            .block_on(client.rename_playlist(
                pid,
                &RenamePlaylistRequest {
                    name: "Stale".into(),
                    description: None,
                    expected_revision: Some(2),
                },
            ))
            .unwrap_err();
        assert!(matches!(
            err_rev,
            SharedError::Conflict {
                current_revision: Some(4),
                ..
            }
        ));
    }

    #[test]
    fn desktop_ui_layout_and_device_delete_invariants() {
        let artists_slint = include_str!("../ui/views/artists_view.slint");
        let albums_pos = artists_slint
            .find("if root.artist-albums.length > 0:")
            .expect("artist albums section present");
        let tracks_pos = artists_slint
            .find("if root.artist-tracks.length > 0: VerticalLayout")
            .expect("artist tracks section present");
        assert!(
            albums_pos < tracks_pos,
            "Desktop artist page must render Albums before Tracks"
        );

        let track_row_slint = include_str!("../ui/components/track_row.slint");
        assert!(track_row_slint.contains("min-width: 0px;\n            preferred-width: 0px;"));
        let tracks_view_slint = include_str!("../ui/views/tracks_view.slint");
        assert!(tracks_view_slint.contains("min-width: 0px;"));

        let devices_slint = include_str!("../ui/views/devices_view.slint");
        assert!(devices_slint.contains("if dev.is_revoked: GlassIconButton"));
        assert!(devices_slint.contains("if root.revoked-count > 0: GlassButton"));
    }

    #[test]
    fn desktop_light_themes_motion_tokens_and_os_detection_invariants() {
        // 1. OS detection helpers must never panic and return coherent values.
        let _os_dark: Option<bool> = detect_os_prefers_dark();
        let _os_rm: bool = detect_os_reduced_motion();

        // 2. Theme contract properties exist in desktop/ui/theme.slint and app/views preserve scroll & click-safety.
        let theme_slint = include_str!("../ui/theme.slint");
        for prop in [
            "in-out property <bool> is-light:",
            "in-out property <string> material-mode:",
            "in-out property <color> bg-secondary:",
            "in-out property <color> surface-secondary:",
            "in-out property <color> icon-primary:",
            "in-out property <color> icon-secondary:",
            "in-out property <color> divider:",
            "in-out property <color> player-background:",
            "in-out property <color> player-controls:",
            "in-out property <color> selection-background:",
            "in-out property <color> status-success:",
            "in-out property <color> status-success-bg:",
            "in-out property <color> accent-pressed:",
            "in-out property <bool> reduced-motion:",
            "in-out property <duration> dur-press:",
            "in-out property <duration> dur-state:",
            "in-out property <duration> dur-popover:",
            "in-out property <duration> dur-dialog:",
            "in-out property <duration> dur-screen:",
            "in-out property <duration> dur-player-expand:",
            "in-out property <duration> dur-artwork:",
            "in-out property <length> motion-slide-sm:",
            "in-out property <length> motion-slide-md:",
            "in-out property <length> motion-sheet-offset:",
            "in-out property <bool> motion-enable-scale:",
        ] {
            assert!(
                theme_slint.contains(prop),
                "missing HarmoniaTheme prop: {}",
                prop
            );
        }

        // Scroll preservation on hierarchical views (grid stays mounted via visible: self.opacity > 0.01)
        for view_slint in [
            include_str!("../ui/views/albums_view.slint"),
            include_str!("../ui/views/artists_view.slint"),
            include_str!("../ui/views/playlists_view.slint"),
        ] {
            assert!(view_slint.contains("sv-grid := ScrollView"));
            assert!(view_slint.contains("visible: self.opacity > 0.01;"));
            assert!(view_slint.contains("HarmoniaTheme.motion-slide-md"));
        }

        // 3. Light & Dark ThemeEditorState + custom picker + persistence roundtrip
        let prefs_dir = std::env::temp_dir().join(format!(
            "harmonia_wave2_desk_{}",
            harmonia_shared::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&prefs_dir).unwrap();
        let prefs_path = prefs_dir.join("prefs.json");

        let mut ed = ThemeEditorState::new(Default::default());
        assert_eq!(ed.prefs.appearance_mode, AppearanceMode::Dark);
        let light_prefs = ed.select_palette("pure_white").expect("pure_white preset");
        assert_eq!(light_prefs.appearance_mode, AppearanceMode::Light);
        assert_eq!(ed.preview.tone, harmonia_shared::theme::ThemeTone::Light);

        // Unrestricted Accent & Background: any valid color is accepted on light or dark themes
        ed.target = ThemeColorTarget::Accent;
        assert!(ed.apply_hex("#1E4D72").is_ok());
        assert!(ed.apply_hex("#EAEFF5").is_ok()); // allowed even when low contrast
        assert!(ed.apply_hex("#1E4D72").is_ok());
        ed.target = ThemeColorTarget::Background;
        assert!(ed.apply_hex("#101418").is_ok()); // switches polarity automatically to dark
        assert_eq!(ed.preview.tone, harmonia_shared::theme::ThemeTone::Dark);
        assert!(ed.apply_hex("#F0F4FA").is_ok()); // switches polarity automatically to light
        assert_eq!(ed.preview.tone, harmonia_shared::theme::ThemeTone::Light);

        let committed = ed.commit_preview().unwrap();
        i18n::save_theme_prefs(&prefs_path, &committed).unwrap();
        let reloaded = i18n::load_theme_prefs(Some(&prefs_path));
        assert_eq!(reloaded.appearance_mode, AppearanceMode::Light);
        assert_eq!(
            reloaded.active.tone,
            harmonia_shared::theme::ThemeTone::Light
        );
        assert_eq!(reloaded.active.accent.to_hex(), "#1E4D72");

        // Reduced motion override & MotionSpec resolution
        let mut ed2 = ThemeEditorState::new(reloaded);
        ed2.set_reduced_motion_override(Some(true));
        let eff_rm = ed2.effective_reduced_motion(false);
        assert!(eff_rm);
        let spec_rm = MotionSpec::resolve(eff_rm);
        assert_eq!(spec_rm.press_ms, 0);
        assert_eq!(spec_rm.slide_sm_px, 0.0);
        assert!(!spec_rm.enable_scale);

        // Bilingual localization coverage for appearance & motion
        let ru = i18n::ui_copy(Locale::Ru);
        let en = i18n::ui_copy(Locale::En);
        assert_ne!(ru.appearance_mode_light, en.appearance_mode_light);
        assert_ne!(
            ru.appearance_reduced_motion_label,
            en.appearance_reduced_motion_label
        );
        assert_ne!(
            ru.theme_preset_pure_white_name,
            en.theme_preset_pure_white_name
        );

        let _ = std::fs::remove_dir_all(&prefs_dir);
    }
}
