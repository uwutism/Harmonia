use harmonia_shared::i18n::{
    find_supported_language, resolve_language_code, resolve_translation_with_fallback,
};
use harmonia_shared::theme::{
    default_harmonia_theme, migrate_preset_id, validate_theme_config, ContrastIssue,
    ContrastReport, ThemeColorSlot, ThemePreferences, ThemeValidationError,
};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    Ru,
    En,
}

impl Default for Locale {
    fn default() -> Self {
        match resolve_language_code(None) {
            "en" => Self::En,
            _ => Self::Ru,
        }
    }
}

impl Locale {
    pub fn from_code(raw: &str) -> Option<Self> {
        find_supported_language(raw).map(|spec| match spec.code {
            "en" => Self::En,
            _ => Self::Ru,
        })
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Ru => "ru",
            Self::En => "en",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Offline,
    Connecting,
    Connected,
    AuthError(String),
    ConnectionFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingUiStatus {
    Idle,
    Scanning,
    Submitting,
    WaitingForApproval,
    RequestApproved,
    ReceivingCredentials,
    Connected,
    Expired,
    Rejected,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibraryCounts {
    pub albums: usize,
    pub tracks: usize,
    pub artists: usize,
}

/// Non-secret Android client preferences. Never stores bearer tokens or
/// ephemeral pairing secrets.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct AppPreferences {
    pub locale: Option<String>,
    pub server_url: Option<String>,
    #[serde(default)]
    pub server_id: Option<String>,
    #[serde(default)]
    pub endpoint_urls: Vec<String>,
    pub device_name: Option<String>,
    pub recent_track_ids: Vec<String>,
    pub gapless_hint: Option<bool>,
    #[serde(default)]
    pub download_quality: Option<String>,
    #[serde(default)]
    pub download_over_mobile_data: Option<bool>,
    #[serde(default)]
    pub track_download_quality_overrides: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub stream_auto_network: Option<bool>,
    #[serde(default)]
    pub stream_quality_global: Option<String>,
    #[serde(default)]
    pub stream_quality_wifi: Option<String>,
    #[serde(default)]
    pub stream_quality_mobile: Option<String>,
    #[serde(default)]
    pub stream_cache_max_bytes: Option<u64>,
    #[serde(default)]
    pub theme: ThemePreferences,
}

pub fn load_preferences(path: Option<&Path>) -> AppPreferences {
    let Some(p) = path else {
        return AppPreferences::default();
    };
    let Ok(raw) = std::fs::read_to_string(p) else {
        return AppPreferences::default();
    };
    let mut prefs: AppPreferences = serde_json::from_str(&raw).unwrap_or_default();
    let migrated_id = migrate_preset_id(&prefs.theme.active.id);
    if migrated_id != prefs.theme.active.id {
        prefs.theme.active.id = migrated_id.to_string();
    }
    if validate_theme_config(&prefs.theme.active).is_err() {
        prefs.theme.active = default_harmonia_theme();
    }
    prefs
        .theme
        .saved_palettes
        .retain(|c| validate_theme_config(c).is_ok());
    prefs
}

pub fn format_theme_validation_error(locale: Locale, err: &ThemeValidationError) -> &'static str {
    match (locale, err) {
        (Locale::Ru, ThemeValidationError::InvalidHex) => {
            "Введите корректный 6-значный HEX-цвет (#RRGGBB)."
        }
        (Locale::En, ThemeValidationError::InvalidHex) => {
            "Enter a valid 6-digit HEX color (#RRGGBB)."
        }
        (Locale::Ru, ThemeValidationError::InvalidRgbChannel) => {
            "Значения RGB должны быть целыми числами от 0 до 255."
        }
        (Locale::En, ThemeValidationError::InvalidRgbChannel) => {
            "RGB channels must be whole integers between 0 and 255."
        }
        (Locale::Ru, ThemeValidationError::InvalidHslChannel) => {
            "HSL: оттенок 0–360, насыщенность и светлота 0–100%."
        }
        (Locale::En, ThemeValidationError::InvalidHslChannel) => {
            "HSL values must be Hue 0–360 and S/L 0–100%."
        }
        (Locale::Ru, ThemeValidationError::BackgroundTooBright) => {
            "Светлый фон поддерживается — при необходимости подстройте контраст текста."
        }
        (Locale::En, ThemeValidationError::BackgroundTooBright) => {
            "Light backgrounds are supported — adjust text contrast if needed."
        }
        (Locale::Ru, ThemeValidationError::InsufficientContrast) => {
            "Низкий контраст: вы можете применить подсказку или оставить свои цвета."
        }
        (Locale::En, ThemeValidationError::InsufficientContrast) => {
            "Low contrast: you can apply the suggestion or keep your colors."
        }
    }
}

pub fn format_theme_slot_label(locale: Locale, slot: ThemeColorSlot) -> &'static str {
    match (locale, slot) {
        (Locale::Ru, ThemeColorSlot::BgMain) => "Фон",
        (Locale::En, ThemeColorSlot::BgMain) => "Background",
        (Locale::Ru, ThemeColorSlot::BgSecondary) => "Фон 2",
        (Locale::En, ThemeColorSlot::BgSecondary) => "Secondary BG",
        (Locale::Ru, ThemeColorSlot::SurfacePrimary) => "Поверхность",
        (Locale::En, ThemeColorSlot::SurfacePrimary) => "Surface",
        (Locale::Ru, ThemeColorSlot::SurfaceSecondary) => "Поверхность 2",
        (Locale::En, ThemeColorSlot::SurfaceSecondary) => "Surface 2",
        (Locale::Ru, ThemeColorSlot::SurfaceElevated) => "Приподнятая",
        (Locale::En, ThemeColorSlot::SurfaceElevated) => "Elevated",
        (Locale::Ru, ThemeColorSlot::TextPrimary) => "Текст",
        (Locale::En, ThemeColorSlot::TextPrimary) => "Text",
        (Locale::Ru, ThemeColorSlot::TextSecondary) => "Подпись",
        (Locale::En, ThemeColorSlot::TextSecondary) => "Secondary Text",
        (Locale::Ru, ThemeColorSlot::TextMuted) => "Приглушённый",
        (Locale::En, ThemeColorSlot::TextMuted) => "Muted Text",
        (Locale::Ru, ThemeColorSlot::AccentPrimary) => "Акцент",
        (Locale::En, ThemeColorSlot::AccentPrimary) => "Accent",
        (Locale::Ru, ThemeColorSlot::AccentSecondary) => "Акцент 2",
        (Locale::En, ThemeColorSlot::AccentSecondary) => "Accent 2",
        (Locale::Ru, ThemeColorSlot::ButtonBg) => "Кнопка",
        (Locale::En, ThemeColorSlot::ButtonBg) => "Button BG",
        (Locale::Ru, ThemeColorSlot::ButtonFg) => "Текст кнопки",
        (Locale::En, ThemeColorSlot::ButtonFg) => "Button Text",
        (Locale::Ru, ThemeColorSlot::IconPrimary) => "Иконки",
        (Locale::En, ThemeColorSlot::IconPrimary) => "Icons",
        (Locale::Ru, ThemeColorSlot::IconSecondary) => "Иконки 2",
        (Locale::En, ThemeColorSlot::IconSecondary) => "Icons 2",
        (Locale::Ru, ThemeColorSlot::Border) => "Граница",
        (Locale::En, ThemeColorSlot::Border) => "Border",
        (Locale::Ru, ThemeColorSlot::Divider) => "Разделитель",
        (Locale::En, ThemeColorSlot::Divider) => "Divider",
        (Locale::Ru, ThemeColorSlot::PlayerBackground) => "Плеер",
        (Locale::En, ThemeColorSlot::PlayerBackground) => "Player BG",
        (Locale::Ru, ThemeColorSlot::PlayerControls) => "Кнопки плеера",
        (Locale::En, ThemeColorSlot::PlayerControls) => "Player Controls",
        (Locale::Ru, ThemeColorSlot::SelectionHover) => "Выделение",
        (Locale::En, ThemeColorSlot::SelectionHover) => "Selection",
        (Locale::Ru, ThemeColorSlot::NavBackground) => "Навигация",
        (Locale::En, ThemeColorSlot::NavBackground) => "Nav BG",
        (Locale::Ru, ThemeColorSlot::CardBackground) => "Карточка",
        (Locale::En, ThemeColorSlot::CardBackground) => "Card BG",
    }
}

pub fn format_contrast_summary(locale: Locale, report: &ContrastReport) -> String {
    match locale {
        Locale::Ru => format!(
            "Контраст — текст {:.1}:1 · вторичн. {:.1}:1 · кнопка {:.1}:1 · плеер {:.1}:1",
            report.text_bg_ratio,
            report.secondary_text_ratio,
            report.button_ratio,
            report.player_ratio
        ),
        Locale::En => format!(
            "Contrast — text {:.1}:1 · secondary {:.1}:1 · button {:.1}:1 · player {:.1}:1",
            report.text_bg_ratio,
            report.secondary_text_ratio,
            report.button_ratio,
            report.player_ratio
        ),
    }
}

pub fn format_contrast_warning(locale: Locale, issue: &ContrastIssue) -> String {
    let slot_label = format_theme_slot_label(locale, issue.slot);
    match locale {
        Locale::Ru => format!(
            "Низкий контраст для «{}»: {:.1}:1 (рекомендуется {:.1}:1). Совет: {}.",
            slot_label,
            issue.ratio,
            issue.required_ratio,
            issue.suggested_color.to_hex()
        ),
        Locale::En => format!(
            "Low contrast for {}: {:.1}:1 (recommended {:.1}:1). Suggested: {}.",
            slot_label,
            issue.ratio,
            issue.required_ratio,
            issue.suggested_color.to_hex()
        ),
    }
}

pub fn localize_or_fallback<'a>(localized: &'a str, fallback: &'a str) -> &'a str {
    resolve_translation_with_fallback(localized, fallback)
}

pub fn save_preferences(path: Option<&Path>, prefs: &AppPreferences) -> Result<(), String> {
    let Some(p) = path else {
        return Ok(());
    };
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(prefs).map_err(|e| e.to_string())?;
    std::fs::write(p, json).map_err(|e| e.to_string())
}

pub fn default_prefs_path(app_data_dir: &Path) -> PathBuf {
    if let Ok(explicit) = std::env::var("HARMONIA_ANDROID_PREFS_PATH") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    app_data_dir.join("android_preferences.json")
}

pub fn resolve_initial_locale(path: Option<&Path>) -> Locale {
    let prefs = load_preferences(path);
    prefs
        .locale
        .as_deref()
        .and_then(Locale::from_code)
        .unwrap_or(Locale::Ru)
}

pub fn russian_plural(n: usize, one: &str, few: &str, many: &str) -> String {
    let mod100 = n % 100;
    let mod10 = n % 10;
    let form = if (11..=19).contains(&mod100) {
        many
    } else if mod10 == 1 {
        one
    } else if (2..=4).contains(&mod10) {
        few
    } else {
        many
    };
    format!("{} {}", n, form)
}

pub fn english_plural(n: usize, singular: &str, plural: &str) -> String {
    if n == 1 {
        format!("{} {}", n, singular)
    } else {
        format!("{} {}", n, plural)
    }
}

pub fn format_tracks(locale: Locale, n: usize) -> String {
    match locale {
        Locale::Ru => russian_plural(n, "трек", "трека", "треков"),
        Locale::En => english_plural(n, "track", "tracks"),
    }
}

pub fn format_albums(locale: Locale, n: usize) -> String {
    match locale {
        Locale::Ru => russian_plural(n, "альбом", "альбома", "альбомов"),
        Locale::En => english_plural(n, "album", "albums"),
    }
}

pub fn format_artists(locale: Locale, n: usize) -> String {
    match locale {
        Locale::Ru => russian_plural(n, "исполнитель", "исполнителя", "исполнителей"),
        Locale::En => english_plural(n, "artist", "artists"),
    }
}

pub fn format_devices(locale: Locale, n: usize) -> String {
    match locale {
        Locale::Ru => russian_plural(n, "устройство", "устройства", "устройств"),
        Locale::En => english_plural(n, "device", "devices"),
    }
}

pub fn format_results(locale: Locale, n: usize) -> String {
    match locale {
        Locale::Ru => russian_plural(n, "результат", "результата", "результатов"),
        Locale::En => english_plural(n, "result", "results"),
    }
}

pub fn format_library_summary(locale: Locale, counts: LibraryCounts) -> String {
    format!(
        "{} · {} · {}",
        format_albums(locale, counts.albums),
        format_tracks(locale, counts.tracks),
        format_artists(locale, counts.artists)
    )
}

pub fn format_artist_stats(locale: Locale, albums: usize, tracks: usize) -> String {
    format!(
        "{} · {}",
        format_albums(locale, albums),
        format_tracks(locale, tracks)
    )
}

pub fn format_connection_status(locale: Locale, state: &ConnectionState) -> String {
    match (locale, state) {
        (Locale::Ru, ConnectionState::Offline) => "Не в сети".into(),
        (Locale::En, ConnectionState::Offline) => "Offline".into(),
        (Locale::Ru, ConnectionState::Connecting) => "Подключение...".into(),
        (Locale::En, ConnectionState::Connecting) => "Connecting...".into(),
        (Locale::Ru, ConnectionState::Connected) => "Сервер в сети".into(),
        (Locale::En, ConnectionState::Connected) => "Connected".into(),
        (Locale::Ru, ConnectionState::AuthError(msg)) => format!("Ошибка авторизации: {}", msg),
        (Locale::En, ConnectionState::AuthError(msg)) => format!("Auth error: {}", msg),
        (Locale::Ru, ConnectionState::ConnectionFailed(msg)) => {
            format!("Ошибка подключения: {}", msg)
        }
        (Locale::En, ConnectionState::ConnectionFailed(msg)) => {
            format!("Connection failed: {}", msg)
        }
    }
}

pub fn unsupported_tls_message(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Протоколы https:// и wss:// не поддерживаются без настроенной проверки TLS-сертификатов. Используйте plain http:// (например, через Tailscale).",
        Locale::En => "HTTPS and WSS are not supported without verified TLS certificate configuration. Use plain http:// (for example, over Tailscale).",
    }
}

pub fn invalid_scheme_message(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Адрес сервера должен начинаться с http://.",
        Locale::En => "Server URL must start with http://.",
    }
}

pub fn format_pairing_status(locale: Locale, st: &PairingUiStatus) -> String {
    match (locale, st) {
        (_, PairingUiStatus::Idle) => String::new(),
        (Locale::Ru, PairingUiStatus::Scanning) => "Сканирование QR-кода...".into(),
        (Locale::En, PairingUiStatus::Scanning) => "Scanning QR code...".into(),
        (Locale::Ru, PairingUiStatus::Submitting) => "Отправка запроса на сопряжение...".into(),
        (Locale::En, PairingUiStatus::Submitting) => "Submitting pairing request...".into(),
        (Locale::Ru, PairingUiStatus::WaitingForApproval) => {
            "Ожидание подтверждения на Harmonia Desktop".into()
        }
        (Locale::En, PairingUiStatus::WaitingForApproval) => {
            "Waiting for approval on Harmonia Desktop".into()
        }
        (Locale::Ru, PairingUiStatus::RequestApproved) => "Запрос подтверждён".into(),
        (Locale::En, PairingUiStatus::RequestApproved) => "Request approved".into(),
        (Locale::Ru, PairingUiStatus::ReceivingCredentials) => {
            "Получение и расшифровка учётных данных...".into()
        }
        (Locale::En, PairingUiStatus::ReceivingCredentials) => {
            "Receiving secure credentials...".into()
        }
        (Locale::Ru, PairingUiStatus::Connected) => "Подключено к серверу Harmonia".into(),
        (Locale::En, PairingUiStatus::Connected) => "Connected to Harmonia server".into(),
        (Locale::Ru, PairingUiStatus::Expired) => "Срок действия сеанса сопряжения истёк".into(),
        (Locale::En, PairingUiStatus::Expired) => "Pairing request expired".into(),
        (Locale::Ru, PairingUiStatus::Rejected) => "Запрос на сопряжение отклонён".into(),
        (Locale::En, PairingUiStatus::Rejected) => "Pairing request rejected".into(),
        (Locale::Ru, PairingUiStatus::Failed(msg)) => format!("Ошибка сопряжения: {}", msg),
        (Locale::En, PairingUiStatus::Failed(msg)) => format!("Connection failed: {}", msg),
    }
}

pub fn format_playlist_tracks_count(locale: Locale, count: usize) -> String {
    match locale {
        Locale::Ru => format!("{} треков", count),
        Locale::En => {
            if count == 1 {
                "1 track".to_string()
            } else {
                format!("{} tracks", count)
            }
        }
    }
}

pub fn format_playlist_added(locale: Locale, playlist_name: &str) -> String {
    match locale {
        Locale::Ru => format!("Добавлено в плейлист «{}»", playlist_name),
        Locale::En => format!("Added to \"{}\"", playlist_name),
    }
}

pub fn format_playlist_duplicate(locale: Locale, playlist_name: &str) -> String {
    match locale {
        Locale::Ru => format!("Трек уже есть в «{}»", playlist_name),
        Locale::En => format!("Already in \"{}\"", playlist_name),
    }
}

pub fn format_playlist_conflict_refreshed(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Плейлист обновлён на другом устройстве — список синхронизирован.",
        Locale::En => "Playlist changed on another device — list refreshed.",
    }
}

pub fn format_artwork_error(
    locale: Locale,
    err: &harmonia_shared::artwork::ArtworkValidationError,
) -> String {
    use harmonia_shared::artwork::ArtworkValidationError;
    match (locale, err) {
        (Locale::Ru, ArtworkValidationError::Empty) => "Файл изображения пуст.".to_string(),
        (Locale::En, ArtworkValidationError::Empty) => "Image file is empty.".to_string(),
        (Locale::Ru, ArtworkValidationError::FileTooLarge { .. }) => {
            "Файл превышает допустимый размер 10 МБ.".to_string()
        }
        (Locale::En, ArtworkValidationError::FileTooLarge { .. }) => {
            "Image exceeds the 10 MiB limit.".to_string()
        }
        (Locale::Ru, ArtworkValidationError::UnsupportedFormat) => {
            "Поддерживаются только изображения PNG, JPEG и WebP.".to_string()
        }
        (Locale::En, ArtworkValidationError::UnsupportedFormat) => {
            "Only PNG, JPEG, and WebP images are supported.".to_string()
        }
        (Locale::Ru, ArtworkValidationError::CorruptImage(_)) => {
            "Файл изображения повреждён или имеет неверный формат.".to_string()
        }
        (Locale::En, ArtworkValidationError::CorruptImage(_)) => {
            "Image file is corrupted or malformed.".to_string()
        }
        (Locale::Ru, ArtworkValidationError::DimensionsOutOfRange { width, height }) => {
            format!("Недопустимые размеры изображения: {}×{}.", width, height)
        }
        (Locale::En, ArtworkValidationError::DimensionsOutOfRange { width, height }) => {
            format!("Unsupported image dimensions: {}x{}.", width, height)
        }
        _ => err.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct UiStrings {
    pub app_title: &'static str,
    pub nav_home: &'static str,
    pub nav_search: &'static str,
    pub nav_library: &'static str,
    pub nav_devices: &'static str,
    pub nav_settings: &'static str,
    pub home_title: &'static str,
    pub home_recently_played: &'static str,
    pub home_recent_albums: &'static str,
    pub home_recent_tracks: &'static str,
    pub home_artists: &'static str,
    pub home_connect_cta: &'static str,
    pub home_empty_title: &'static str,
    pub home_empty_body: &'static str,
    pub search_title: &'static str,
    pub search_placeholder: &'static str,
    pub search_loading: &'static str,
    pub search_empty_title: &'static str,
    pub search_empty_body: &'static str,
    pub search_songs: &'static str,
    pub search_albums: &'static str,
    pub search_artists: &'static str,
    pub search_best_result: &'static str,
    pub search_type_artist: &'static str,
    pub search_type_album: &'static str,
    pub search_type_track: &'static str,
    pub library_title: &'static str,
    pub library_tab_albums: &'static str,
    pub library_tab_artists: &'static str,
    pub library_tab_tracks: &'static str,
    pub library_tab_playlists: &'static str,
    pub playlists_new_btn: &'static str,
    pub playlists_empty_title: &'static str,
    pub playlists_empty_body: &'static str,
    pub playlist_play: &'static str,
    pub playlist_add_queue: &'static str,
    pub playlist_rename_btn: &'static str,
    pub playlist_cover_btn: &'static str,
    pub playlist_delete_btn: &'static str,
    pub playlist_delete_title: &'static str,
    pub playlist_delete_confirm: &'static str,
    pub playlist_unavailable_badge: &'static str,
    pub playlist_empty_tracks_title: &'static str,
    pub playlist_empty_tracks_hint: &'static str,
    pub playlist_move_up: &'static str,
    pub playlist_move_down: &'static str,
    pub playlist_remove_track: &'static str,
    pub playlist_create_title: &'static str,
    pub playlist_rename_title: &'static str,
    pub playlist_name_placeholder: &'static str,
    pub playlist_desc_placeholder: &'static str,
    pub playlist_save_btn: &'static str,
    pub playlist_add_popup_title: &'static str,
    pub playlist_add_action_label: &'static str,
    pub playlist_quick_create_placeholder: &'static str,
    pub playlist_quick_create_btn: &'static str,
    pub playlist_cover_crop_title: &'static str,
    pub playlist_choose_image_btn: &'static str,
    pub playlist_crop_pos_x: &'static str,
    pub playlist_crop_pos_y: &'static str,
    pub playlist_crop_zoom: &'static str,
    pub playlist_crop_upload_btn: &'static str,
    pub sort_default: &'static str,
    pub sort_title: &'static str,
    pub sort_year: &'static str,
    pub sort_recent: &'static str,
    pub album_play: &'static str,
    pub album_shuffle: &'static str,
    pub album_add_queue: &'static str,
    pub artist_play: &'static str,
    pub artist_albums: &'static str,
    pub artist_tracks: &'static str,
    pub artist_additional_tracks: &'static str,
    pub tracks_empty_title: &'static str,
    pub tracks_empty_body: &'static str,
    pub player_nothing_playing: &'static str,
    pub player_select_track: &'static str,
    pub player_now_playing: &'static str,
    pub player_up_next: &'static str,
    pub player_shuffle: &'static str,
    pub player_repeat: &'static str,
    pub player_prev: &'static str,
    pub player_next: &'static str,
    pub queue_title: &'static str,
    pub queue_empty: &'static str,
    pub queue_clear: &'static str,
    pub queue_move_up: &'static str,
    pub queue_move_down: &'static str,
    pub queue_remove: &'static str,
    pub queue_clear_confirm_title: &'static str,
    pub queue_clear_confirm_body: &'static str,
    pub confirm: &'static str,
    pub cancel: &'static str,
    pub devices_title: &'static str,
    pub devices_connect_desktop: &'static str,
    pub devices_empty: &'static str,
    pub devices_refresh: &'static str,
    pub devices_revoked: &'static str,
    pub devices_active: &'static str,
    pub devices_this_device: &'static str,
    pub devices_delete_revoked: &'static str,
    pub devices_delete_all_revoked: &'static str,
    pub devices_delete_confirm_title: &'static str,
    pub devices_delete_confirm_body: &'static str,
    pub devices_delete_all_confirm_title: &'static str,
    pub devices_delete_all_confirm_body: &'static str,
    pub devices_delete_btn: &'static str,
    pub pairing_title: &'static str,
    pub pairing_discover_btn: &'static str,
    pub pairing_server_url_label: &'static str,
    pub pairing_server_url_hint: &'static str,
    pub pairing_connect_direct_btn: &'static str,
    pub pairing_or_qr_label: &'static str,
    pub pairing_waiting_hint: &'static str,
    pub pairing_scan_btn: &'static str,
    pub pairing_paste_qr_label: &'static str,
    pub pairing_paste_qr_hint: &'static str,
    pub pairing_submit_qr_btn: &'static str,
    pub pairing_capability_label: &'static str,
    pub pairing_capability_hint: &'static str,
    pub pairing_poll_btn: &'static str,
    pub pairing_retry_btn: &'static str,
    pub pairing_device_name_label: &'static str,
    pub settings_title: &'static str,
    pub settings_server_label: &'static str,
    pub settings_server_identity_prefix: &'static str,
    pub settings_token_saved: &'static str,
    pub settings_token_missing: &'static str,
    pub settings_language: &'static str,
    pub settings_lang_ru: &'static str,
    pub settings_lang_en: &'static str,
    pub settings_theme: &'static str,
    pub settings_theme_val: &'static str,
    pub appearance_section_title: &'static str,
    pub appearance_mode_label: &'static str,
    pub appearance_dark: &'static str,
    pub appearance_light: &'static str,
    pub appearance_system: &'static str,
    pub appearance_presets_label: &'static str,
    pub motion_reduced_label: &'static str,
    pub motion_system: &'static str,
    pub motion_on: &'static str,
    pub motion_off: &'static str,
    pub theme_section_title: &'static str,
    pub theme_target_accent: &'static str,
    pub theme_target_bg: &'static str,
    pub theme_hex_label: &'static str,
    pub theme_save_btn: &'static str,
    pub theme_cancel_preview_btn: &'static str,
    pub theme_reset_btn: &'static str,
    pub theme_reset_slot_btn: &'static str,
    pub theme_rename_palette_btn: &'static str,
    pub theme_duplicate_palette_btn: &'static str,
    pub theme_preview_suggestion_btn: &'static str,
    pub theme_apply_suggestion_btn: &'static str,
    pub theme_keep_colors_btn: &'static str,
    pub theme_slots_label: &'static str,
    pub theme_preview_notice: &'static str,
    pub theme_palettes_label: &'static str,
    pub theme_palette_name_placeholder: &'static str,
    pub theme_save_palette_btn: &'static str,
    pub settings_audio_cache: &'static str,
    pub settings_clear_cache: &'static str,
    pub settings_version: &'static str,
    pub settings_disconnect: &'static str,
    pub settings_connect_btn: &'static str,
    pub lite_music_folder_title: &'static str,
    pub lite_choose_folder: &'static str,
    pub lite_rescan_folder: &'static str,
    pub lite_no_folder_selected: &'static str,
    pub lite_empty_library_title: &'static str,
    pub lite_empty_library_body: &'static str,
    pub unknown_artist: &'static str,
    pub back: &'static str,
    pub add_to_queue: &'static str,
    pub play_now: &'static str,
    pub offline_banner: &'static str,
    pub download_action: &'static str,
    pub download_cancel: &'static str,
    pub download_retry: &'static str,
    pub download_remove: &'static str,
    pub download_state_queued: &'static str,
    pub download_state_downloading: &'static str,
    pub download_state_downloaded: &'static str,
    pub download_state_failed: &'static str,
    pub download_quality_override_label: &'static str,
    pub download_quality_default: &'static str,
    pub settings_downloads_title: &'static str,
    pub settings_download_quality: &'static str,
    pub settings_downloads_clear: &'static str,
    pub settings_streaming_title: &'static str,
    pub settings_stream_auto_network: &'static str,
    pub settings_stream_quality_global: &'static str,
    pub settings_stream_quality_wifi: &'static str,
    pub settings_stream_quality_mobile: &'static str,
    pub stream_active_network_label: &'static str,
    pub stream_active_quality_label: &'static str,
    pub stream_local_download_note: &'static str,
    pub storage_section_title: &'static str,
    pub storage_total_label: &'static str,
    pub storage_downloads_label: &'static str,
    pub storage_stream_cache_label: &'static str,
    pub storage_stream_cache_limit_label: &'static str,
    pub storage_artwork_cache_label: &'static str,
    pub storage_clear_stream_cache_btn: &'static str,
    pub storage_clear_artwork_cache_btn: &'static str,
    pub storage_reconcile_btn: &'static str,
    pub storage_downloaded_tracks_title: &'static str,
    pub storage_downloaded_tracks_empty: &'static str,
    pub storage_delete_selected_btn: &'static str,
    pub storage_delete_all_downloads_btn: &'static str,
    pub storage_track_delete_btn: &'static str,
    pub storage_active_playing_badge: &'static str,
    pub storage_active_protected_note: &'static str,
    pub storage_confirm_clear_stream_title: &'static str,
    pub storage_confirm_clear_stream_body: &'static str,
    pub storage_confirm_clear_artwork_title: &'static str,
    pub storage_confirm_clear_artwork_body: &'static str,
    pub storage_confirm_clear_downloads_title: &'static str,
    pub storage_confirm_delete_selected_title: &'static str,
    pub storage_confirm_btn: &'static str,
    pub storage_cancel_btn: &'static str,
    pub library_tab_downloads: &'static str,
    pub downloads_title: &'static str,
    pub downloads_empty_title: &'static str,
    pub downloads_empty_body: &'static str,
    pub downloads_section_active: &'static str,
    pub downloads_section_queued: &'static str,
    pub downloads_section_failed: &'static str,
    pub downloads_section_completed: &'static str,
    pub downloads_waiting_wifi_banner: &'static str,
    pub downloads_waiting_wifi_badge: &'static str,
    pub downloads_retry_all: &'static str,
    pub downloads_cancel_all: &'static str,
    pub downloads_open_btn: &'static str,
    pub album_download: &'static str,
    pub playlist_download: &'static str,
    pub batch_download_title: &'static str,
    pub batch_download_start_btn: &'static str,
    pub batch_download_cancel_btn: &'static str,
    pub download_redownload_action: &'static str,
    pub settings_download_over_mobile: &'static str,
    pub settings_download_wifi_only_note: &'static str,
}

pub fn strings_for(locale: Locale) -> UiStrings {
    match locale {
        Locale::Ru => UiStrings {
            app_title: "Harmonia",
            nav_home: "Главная",
            nav_search: "Поиск",
            nav_library: "Медиатека",
            nav_devices: "Устройства",
            nav_settings: "Настройки",
            home_title: "Главная",
            home_recently_played: "Недавно прослушано",
            home_recent_albums: "Недавно добавленные альбомы",
            home_recent_tracks: "Недавно добавленные треки",
            home_artists: "Исполнители",
            home_connect_cta: "Подключиться к Desktop",
            home_empty_title: "Подключите сервер Harmonia",
            home_empty_body: "Найдите сервер в сети, введите адрес или отсканируйте QR-код Harmonia Desktop.",
            search_title: "Поиск",
            search_placeholder: "Треки, альбомы, исполнители...",
            search_loading: "Поиск по медиатеке...",
            search_empty_title: "Ничего не найдено",
            search_empty_body: "Измените поисковый запрос или обновите библиотеку.",
            search_songs: "Треки",
            search_albums: "Альбомы",
            search_artists: "Исполнители",
            search_best_result: "Лучшее совпадение",
            search_type_artist: "Исполнитель",
            search_type_album: "Альбом",
            search_type_track: "Трек",
            library_title: "Медиатека",
            library_tab_albums: "Альбомы",
            library_tab_artists: "Исполнители",
            library_tab_tracks: "Треки",
            library_tab_playlists: "Плейлисты",
            playlists_new_btn: "Новый плейлист",
            playlists_empty_title: "Плейлистов пока нет",
            playlists_empty_body: "Создайте плейлист или нажмите + на любом треке.",
            playlist_play: "Слушать",
            playlist_add_queue: "В очередь",
            playlist_rename_btn: "Переименовать",
            playlist_cover_btn: "Обложка",
            playlist_delete_btn: "Удалить",
            playlist_delete_title: "Удалить плейлист?",
            playlist_delete_confirm: "Плейлист и его обложка будут удалены на всех устройствах.",
            playlist_unavailable_badge: "Недоступен",
            playlist_empty_tracks_title: "В плейлисте пока нет треков",
            playlist_empty_tracks_hint: "Добавляйте треки кнопкой + или через меню трека.",
            playlist_move_up: "Переместить вверх",
            playlist_move_down: "Переместить вниз",
            playlist_remove_track: "Убрать из плейлиста",
            playlist_create_title: "Создать плейлист",
            playlist_rename_title: "Переименовать плейлист",
            playlist_name_placeholder: "Название плейлиста",
            playlist_desc_placeholder: "Описание (необязательно)",
            playlist_save_btn: "Сохранить",
            playlist_add_popup_title: "Добавить в плейлист",
            playlist_add_action_label: "Добавить в плейлист...",
            playlist_quick_create_placeholder: "Новый плейлист...",
            playlist_quick_create_btn: "Создать",
            playlist_cover_crop_title: "Обложка плейлиста",
            playlist_choose_image_btn: "Выбрать фото",
            playlist_crop_pos_x: "X",
            playlist_crop_pos_y: "Y",
            playlist_crop_zoom: "Масштаб",
            playlist_crop_upload_btn: "Сохранить обложку",
            sort_default: "По умолчанию",
            sort_title: "По названию",
            sort_year: "По году",
            sort_recent: "Недавние",
            album_play: "Слушать",
            album_shuffle: "Перемешать",
            album_add_queue: "В очередь",
            artist_play: "Слушать всё",
            artist_albums: "Альбомы",
            artist_tracks: "Треки",
            artist_additional_tracks: "Дополнительные треки",
            tracks_empty_title: "Медиатека пуста",
            tracks_empty_body: "На сервере пока нет проиндексированных треков.",
            player_nothing_playing: "Ничего не воспроизводится",
            player_select_track: "Выберите трек из медиатеки",
            player_now_playing: "Сейчас играет",
            player_up_next: "Далее в очереди",
            player_shuffle: "Перемешать",
            player_repeat: "Повтор",
            player_prev: "Предыдущий трек",
            player_next: "Следующий трек",
            queue_title: "Очередь",
            queue_empty: "Очередь воспроизведения пуста",
            queue_clear: "Очистить",
            queue_move_up: "Переместить вверх",
            queue_move_down: "Переместить вниз",
            queue_remove: "Удалить из очереди",
            queue_clear_confirm_title: "Очистить очередь?",
            queue_clear_confirm_body: "Все треки будут удалены из текущей очереди.",
            confirm: "Очистить",
            cancel: "Отмена",
            devices_title: "Устройства",
            devices_connect_desktop: "Подключить к Desktop",
            devices_empty: "Авторизованных устройств пока нет",
            devices_refresh: "Обновить",
            devices_revoked: "Отозвано",
            devices_active: "Активно",
            devices_this_device: "Это устройство",
            devices_delete_revoked: "Удалить отозванное устройство",
            devices_delete_all_revoked: "Удалить все отозванные",
            devices_delete_confirm_title: "Удалить устройство?",
            devices_delete_confirm_body: "Отозванное устройство будет окончательно удалено с сервера.",
            devices_delete_all_confirm_title: "Удалить все отозванные устройства?",
            devices_delete_all_confirm_body: "Все отозванные устройства будут окончательно удалены с сервера. Активные устройства останутся.",
            devices_delete_btn: "Удалить",
            pairing_title: "Сопряжение устройств",
            pairing_discover_btn: "Найти серверы в сети",
            pairing_server_url_label: "Адрес сервера (LAN / Tailscale)",
            pairing_server_url_hint: "uwupc.tailnet.ts.net / 100.x.y.z:8083",
            pairing_connect_direct_btn: "Отправить запрос на сопряжение",
            pairing_or_qr_label: "Или через QR-код (опционально)",
            pairing_waiting_hint: "Подтвердите запрос на Harmonia Desktop — ключ доступа придёт автоматически.",
            pairing_scan_btn: "Сканировать QR-код",
            pairing_paste_qr_label: "JSON / ссылка QR (опционально)",
            pairing_paste_qr_hint: "harmonia://pair?payload=...",
            pairing_submit_qr_btn: "Отправить по QR",
            pairing_capability_label: "Ключ доставки v2.1 (опционально)",
            pairing_capability_hint: "Только для старых серверов v2.1",
            pairing_poll_btn: "Получить токен",
            pairing_retry_btn: "Проверить",
            pairing_device_name_label: "Имя устройства",
            settings_title: "Настройки",
            settings_server_label: "Адрес сервера",
            settings_server_identity_prefix: "Сервер: ",
            settings_token_saved: "Токен защищён в Android Keystore",
            settings_token_missing: "Токен не сохранён",
            settings_language: "Язык интерфейса",
            settings_lang_ru: "Русский",
            settings_lang_en: "English",
            settings_theme: "Оформление",
            settings_theme_val: "Почти чёрный графит · Мягкий синий · Жидкое стекло",
            appearance_section_title: "Оформление",
            appearance_mode_label: "Режим темы",
            appearance_dark: "Тёмная",
            appearance_light: "Светлая",
            appearance_system: "Системная",
            appearance_presets_label: "Темы",
            motion_reduced_label: "Уменьшение движения",
            motion_system: "Системная",
            motion_on: "Вкл",
            motion_off: "Выкл",
            theme_section_title: "Настройка темы и цветов",
            theme_target_accent: "Акцент",
            theme_target_bg: "Фон",
            theme_hex_label: "HEX (#RRGGBB)",
            theme_save_btn: "Сохранить",
            theme_cancel_preview_btn: "Отменить",
            theme_reset_btn: "Сбросить тему",
            theme_reset_slot_btn: "Сбросить цвет",
            theme_rename_palette_btn: "Переименовать",
            theme_duplicate_palette_btn: "Дублировать",
            theme_preview_suggestion_btn: "Предпросмотр",
            theme_apply_suggestion_btn: "Применить совет",
            theme_keep_colors_btn: "Оставить мои цвета",
            theme_slots_label: "Роль цвета",
            theme_preview_notice: "Активен предпросмотр (ещё не сохранено)",
            theme_palettes_label: "Сохранённые палитры",
            theme_palette_name_placeholder: "Название палитры",
            theme_save_palette_btn: "Сохранить палитру",
            settings_audio_cache: "Локальный кэш обложек и метаданных",
            settings_clear_cache: "Очистить кэш",
            settings_version: "Версия приложения",
            settings_disconnect: "Отключиться и удалить токен",
            settings_connect_btn: "Проверить соединение",
            lite_music_folder_title: "Папка с музыкой",
            lite_choose_folder: "Выбрать папку",
            lite_rescan_folder: "Пересканировать папку",
            lite_no_folder_selected: "Папка с музыкой не выбрана",
            lite_empty_library_title: "Выберите папку с музыкой",
            lite_empty_library_body: "Укажите папку на устройстве с аудиофайлами для локального воспроизведения.",
            unknown_artist: "Неизвестный исполнитель",
            back: "Назад",
            add_to_queue: "В очередь",
            play_now: "Слушать",
            offline_banner: "Автономный режим: показаны кэшированные метаданные",
            download_action: "Скачать",
            download_cancel: "Отменить загрузку",
            download_retry: "Повторить загрузку",
            download_remove: "Удалить загрузку",
            download_state_queued: "В очереди",
            download_state_downloading: "Загрузка",
            download_state_downloaded: "Скачано",
            download_state_failed: "Ошибка загрузки",
            download_quality_override_label: "Качество для трека",
            download_quality_default: "По умолчанию",
            settings_downloads_title: "Офлайн-загрузки",
            settings_download_quality: "Качество загрузки по умолчанию",
            settings_downloads_clear: "Удалить все загрузки",
            settings_streaming_title: "Качество потокового воспроизведения",
            settings_stream_auto_network: "Автоматическое качество по типу сети",
            settings_stream_quality_global: "Качество потокового воспроизведения",
            settings_stream_quality_wifi: "Качество по Wi-Fi",
            settings_stream_quality_mobile: "Качество по мобильной сети",
            stream_active_network_label: "Сеть",
            stream_active_quality_label: "Активный поток",
            stream_local_download_note: "Воспроизводится сохранённая загрузка",
            storage_section_title: "Управление хранилищем",
            storage_total_label: "Всего занято Harmonia",
            storage_downloads_label: "Постоянные загрузки",
            storage_stream_cache_label: "Временный кэш потоков",
            storage_stream_cache_limit_label: "Лимит кэша потоков",
            storage_artwork_cache_label: "Кэш обложек",
            storage_clear_stream_cache_btn: "Очистить кэш потоков",
            storage_clear_artwork_cache_btn: "Очистить кэш обложек",
            storage_reconcile_btn: "Проверить и очистить мусор",
            storage_downloaded_tracks_title: "Скачанные треки",
            storage_downloaded_tracks_empty: "Нет скачанных треков",
            storage_delete_selected_btn: "Удалить выбранные",
            storage_delete_all_downloads_btn: "Удалить все загрузки",
            storage_track_delete_btn: "Удалить",
            storage_active_playing_badge: "Сейчас играет",
            storage_active_protected_note: "Активно воспроизводимый трек защищён от удаления",
            storage_confirm_clear_stream_title: "Очистить кэш потоков?",
            storage_confirm_clear_stream_body: "Временные сегменты потокового воспроизведения будут удалены. Активно воспроизводимый трек останется защищённым.",
            storage_confirm_clear_artwork_title: "Очистить кэш обложек?",
            storage_confirm_clear_artwork_body: "Кэшированные обложки будут удалены и загружены заново при необходимости. Офлайн-библиотека и загрузки сохранятся.",
            storage_confirm_clear_downloads_title: "Удалить все загрузки?",
            storage_confirm_delete_selected_title: "Удалить выбранные загрузки?",
            storage_confirm_btn: "Удалить",
            storage_cancel_btn: "Отмена",
            library_tab_downloads: "Загрузки",
            downloads_title: "Загрузки",
            downloads_empty_title: "Нет загрузок",
            downloads_empty_body: "Скачивайте треки, альбомы и плейлисты для офлайн-прослушивания.",
            downloads_section_active: "Активные",
            downloads_section_queued: "В очереди",
            downloads_section_failed: "Ошибки",
            downloads_section_completed: "Офлайн / Скачано",
            downloads_waiting_wifi_banner: "Загрузки приостановлены — ожидание Wi-Fi. Очередь сохранена и продолжится автоматически.",
            downloads_waiting_wifi_badge: "Ожидание Wi-Fi",
            downloads_retry_all: "Повторить все",
            downloads_cancel_all: "Отменить очередь",
            downloads_open_btn: "Открыть загрузки",
            album_download: "Скачать альбом",
            playlist_download: "Скачать плейлист",
            batch_download_title: "Качество загрузки",
            batch_download_start_btn: "Начать загрузку",
            batch_download_cancel_btn: "Отменить",
            download_redownload_action: "Перезагрузить в выбранном качестве",
            settings_download_over_mobile: "Загрузка по мобильной сети",
            settings_download_wifi_only_note: "По умолчанию только по Wi-Fi. На мобильной сети очередь сохраняется и продолжится на Wi-Fi.",
        },
        Locale::En => UiStrings {
            app_title: "Harmonia",
            nav_home: "Home",
            nav_search: "Search",
            nav_library: "Library",
            nav_devices: "Devices",
            nav_settings: "Settings",
            home_title: "Home",
            home_recently_played: "Recently Played",
            home_recent_albums: "Recently Added Albums",
            home_recent_tracks: "Recently Added Tracks",
            home_artists: "Artists",
            home_connect_cta: "Connect to Desktop",
            home_empty_title: "Connect Your Harmonia Server",
            home_empty_body: "Discover your server automatically, enter its address, or scan a Harmonia Desktop QR code.",
            search_title: "Search",
            search_placeholder: "Tracks, albums, artists...",
            search_loading: "Searching library...",
            search_empty_title: "No Matches Found",
            search_empty_body: "Try a different query or refresh your library.",
            search_songs: "Songs",
            search_albums: "Albums",
            search_artists: "Artists",
            search_best_result: "Best Result",
            search_type_artist: "Artist",
            search_type_album: "Album",
            search_type_track: "Track",
            library_title: "Library",
            library_tab_albums: "Albums",
            library_tab_artists: "Artists",
            library_tab_tracks: "Tracks",
            library_tab_playlists: "Playlists",
            playlists_new_btn: "New Playlist",
            playlists_empty_title: "No playlists yet",
            playlists_empty_body: "Create a playlist or tap + on any track.",
            playlist_play: "Play",
            playlist_add_queue: "Queue",
            playlist_rename_btn: "Rename",
            playlist_cover_btn: "Cover",
            playlist_delete_btn: "Delete",
            playlist_delete_title: "Delete playlist?",
            playlist_delete_confirm: "The playlist and its cover will be deleted across all synchronized devices.",
            playlist_unavailable_badge: "Unavailable",
            playlist_empty_tracks_title: "No tracks in this playlist",
            playlist_empty_tracks_hint: "Tap + on any track or use the track menu to add songs here.",
            playlist_move_up: "Move up",
            playlist_move_down: "Move down",
            playlist_remove_track: "Remove from playlist",
            playlist_create_title: "Create Playlist",
            playlist_rename_title: "Rename Playlist",
            playlist_name_placeholder: "Playlist name",
            playlist_desc_placeholder: "Description (optional)",
            playlist_save_btn: "Save",
            playlist_add_popup_title: "Add to Playlist",
            playlist_add_action_label: "Add to Playlist...",
            playlist_quick_create_placeholder: "New playlist...",
            playlist_quick_create_btn: "Create",
            playlist_cover_crop_title: "Playlist Cover",
            playlist_choose_image_btn: "Choose Photo",
            playlist_crop_pos_x: "X",
            playlist_crop_pos_y: "Y",
            playlist_crop_zoom: "Zoom",
            playlist_crop_upload_btn: "Save Cover",
            sort_default: "Default",
            sort_title: "Title",
            sort_year: "Year",
            sort_recent: "Recently Added",
            album_play: "Play",
            album_shuffle: "Shuffle",
            album_add_queue: "Queue",
            artist_play: "Play All",
            artist_albums: "Albums",
            artist_tracks: "Tracks",
            artist_additional_tracks: "Additional Tracks",
            tracks_empty_title: "Library Is Empty",
            tracks_empty_body: "No indexed tracks were found on this server.",
            player_nothing_playing: "Nothing Playing",
            player_select_track: "Select a track from your library",
            player_now_playing: "Now Playing",
            player_up_next: "Up Next",
            player_shuffle: "Shuffle",
            player_repeat: "Repeat",
            player_prev: "Previous track",
            player_next: "Next track",
            queue_title: "Queue",
            queue_empty: "Playback queue is empty",
            queue_clear: "Clear",
            queue_move_up: "Move up",
            queue_move_down: "Move down",
            queue_remove: "Remove from queue",
            queue_clear_confirm_title: "Clear playback queue?",
            queue_clear_confirm_body: "All queued tracks will be removed.",
            confirm: "Clear",
            cancel: "Cancel",
            devices_title: "Devices",
            devices_connect_desktop: "Connect to Desktop",
            devices_empty: "No registered devices yet",
            devices_refresh: "Refresh",
            devices_revoked: "Revoked",
            devices_active: "Active",
            devices_this_device: "This device",
            devices_delete_revoked: "Delete revoked device",
            devices_delete_all_revoked: "Delete all revoked",
            devices_delete_confirm_title: "Delete Revoked Device?",
            devices_delete_confirm_body: "This revoked device will be permanently deleted from the server.",
            devices_delete_all_confirm_title: "Delete All Revoked Devices?",
            devices_delete_all_confirm_body: "All revoked devices will be permanently deleted from the server. Active devices will remain.",
            devices_delete_btn: "Delete",
            pairing_title: "Device Pairing",
            pairing_discover_btn: "Discover LAN Servers",
            pairing_server_url_label: "Server Address (LAN / Tailscale)",
            pairing_server_url_hint: "uwupc.tailnet.ts.net / 100.x.y.z:8083",
            pairing_connect_direct_btn: "Request Pairing",
            pairing_or_qr_label: "Or scan QR code (optional)",
            pairing_waiting_hint: "Approve this device on Harmonia Desktop — credentials will arrive automatically.",
            pairing_scan_btn: "Scan QR Code",
            pairing_paste_qr_label: "QR Link / JSON (optional)",
            pairing_paste_qr_hint: "harmonia://pair?payload=...",
            pairing_submit_qr_btn: "Submit via QR",
            pairing_capability_label: "Legacy v2.1 Delivery Capability (optional)",
            pairing_capability_hint: "Only needed for older v2.1 servers",
            pairing_poll_btn: "Receive Credentials",
            pairing_retry_btn: "Check Status",
            pairing_device_name_label: "Device Name",
            settings_title: "Settings",
            settings_server_label: "Server URL",
            settings_server_identity_prefix: "Server: ",
            settings_token_saved: "Token sealed in Android Keystore",
            settings_token_missing: "No stored token",
            settings_language: "Language",
            settings_lang_ru: "Русский",
            settings_lang_en: "English",
            settings_theme: "Theme",
            settings_theme_val: "Black Graphite · Soft Blue · Liquid Glass",
            appearance_section_title: "Appearance",
            appearance_mode_label: "Appearance Mode",
            appearance_dark: "Dark",
            appearance_light: "Light",
            appearance_system: "System",
            appearance_presets_label: "Themes",
            motion_reduced_label: "Reduce Motion",
            motion_system: "System",
            motion_on: "On",
            motion_off: "Off",
            theme_section_title: "Theme & Color Customization",
            theme_target_accent: "Accent",
            theme_target_bg: "Background",
            theme_hex_label: "HEX (#RRGGBB)",
            theme_save_btn: "Save",
            theme_cancel_preview_btn: "Cancel",
            theme_reset_btn: "Reset Theme",
            theme_reset_slot_btn: "Reset Color",
            theme_rename_palette_btn: "Rename",
            theme_duplicate_palette_btn: "Duplicate",
            theme_preview_suggestion_btn: "Preview",
            theme_apply_suggestion_btn: "Apply Fix",
            theme_keep_colors_btn: "Keep My Colors",
            theme_slots_label: "Color Role",
            theme_preview_notice: "Live preview active (not saved yet)",
            theme_palettes_label: "Saved Palettes",
            theme_palette_name_placeholder: "Palette name",
            theme_save_palette_btn: "Save Palette",
            settings_audio_cache: "Local Artwork & Metadata Cache",
            settings_clear_cache: "Clear Cache",
            settings_version: "App Version",
            settings_disconnect: "Disconnect & Clear Token",
            settings_connect_btn: "Test Connection",
            lite_music_folder_title: "Music Folder",
            lite_choose_folder: "Choose Folder",
            lite_rescan_folder: "Rescan Folder",
            lite_no_folder_selected: "No music folder selected",
            lite_empty_library_title: "Choose Your Music Folder",
            lite_empty_library_body: "Select a folder on your device containing audio files for offline playback.",
            unknown_artist: "Unknown Artist",
            back: "Back",
            add_to_queue: "Add to Queue",
            play_now: "Play",
            offline_banner: "Offline mode: showing cached metadata",
            download_action: "Download",
            download_cancel: "Cancel Download",
            download_retry: "Retry Download",
            download_remove: "Remove Download",
            download_state_queued: "Queued",
            download_state_downloading: "Downloading",
            download_state_downloaded: "Downloaded",
            download_state_failed: "Download Failed",
            download_quality_override_label: "Track Quality",
            download_quality_default: "Default",
            settings_downloads_title: "Offline Downloads",
            settings_download_quality: "Default Download Quality",
            settings_downloads_clear: "Remove All Downloads",
            settings_streaming_title: "Streaming Quality",
            settings_stream_auto_network: "Automatic Network Quality",
            settings_stream_quality_global: "Streaming Quality",
            settings_stream_quality_wifi: "Wi-Fi Streaming Quality",
            settings_stream_quality_mobile: "Mobile Data Streaming Quality",
            stream_active_network_label: "Network",
            stream_active_quality_label: "Active Stream",
            stream_local_download_note: "Playing offline permanent download",
            storage_section_title: "Storage Management",
            storage_total_label: "Total Managed Storage",
            storage_downloads_label: "Permanent Downloads",
            storage_stream_cache_label: "Temporary Stream Cache",
            storage_stream_cache_limit_label: "Stream Cache Size Limit",
            storage_artwork_cache_label: "Artwork Cache",
            storage_clear_stream_cache_btn: "Clear Stream Cache",
            storage_clear_artwork_cache_btn: "Clear Artwork Cache",
            storage_reconcile_btn: "Reconcile Storage",
            storage_downloaded_tracks_title: "Downloaded Tracks",
            storage_downloaded_tracks_empty: "No downloaded tracks",
            storage_delete_selected_btn: "Delete Selected",
            storage_delete_all_downloads_btn: "Clear All Downloads",
            storage_track_delete_btn: "Remove",
            storage_active_playing_badge: "Playing",
            storage_active_protected_note: "Currently playing track is protected from deletion",
            storage_confirm_clear_stream_title: "Clear Stream Cache?",
            storage_confirm_clear_stream_body: "Temporary streaming cache blocks will be deleted. The currently playing track stays protected.",
            storage_confirm_clear_artwork_title: "Clear Artwork Cache?",
            storage_confirm_clear_artwork_body: "Cached artwork thumbnails will be deleted and re-fetched when needed. Offline library metadata and downloads are preserved.",
            storage_confirm_clear_downloads_title: "Clear All Downloads?",
            storage_confirm_delete_selected_title: "Delete Selected Downloads?",
            storage_confirm_btn: "Delete",
            storage_cancel_btn: "Cancel",
            library_tab_downloads: "Downloads",
            downloads_title: "Downloads",
            downloads_empty_title: "No Downloads Yet",
            downloads_empty_body: "Download tracks, albums, and playlists for offline listening.",
            downloads_section_active: "Active",
            downloads_section_queued: "Queued",
            downloads_section_failed: "Failed",
            downloads_section_completed: "Completed / Offline",
            downloads_waiting_wifi_banner: "Downloads paused — waiting for Wi-Fi. Queue is preserved and will auto-resume on Wi-Fi.",
            downloads_waiting_wifi_badge: "Waiting for Wi-Fi",
            downloads_retry_all: "Retry All",
            downloads_cancel_all: "Cancel Queue",
            downloads_open_btn: "Open Downloads",
            album_download: "Download Album",
            playlist_download: "Download Playlist",
            batch_download_title: "Download Quality",
            batch_download_start_btn: "Start Download",
            batch_download_cancel_btn: "Cancel",
            download_redownload_action: "Re-download in Selected Quality",
            settings_download_over_mobile: "Download over mobile data",
            settings_download_wifi_only_note: "Wi-Fi only by default. On cellular, queued downloads pause safely and auto-resume on Wi-Fi.",
        },
    }
}

pub fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

pub fn format_downloads_summary(locale: Locale, track_count: usize, total_bytes: u64) -> String {
    let mb = total_bytes as f64 / (1024.0 * 1024.0);
    match locale {
        Locale::Ru => format!("Скачано треков: {} · {:.1} МБ", track_count, mb),
        Locale::En => format!("Downloaded tracks: {} · {:.1} MB", track_count, mb),
    }
}

pub fn format_speed_human(bytes_per_sec: u64) -> String {
    if bytes_per_sec == 0 {
        return String::new();
    }
    format!("{}/s", format_bytes_human(bytes_per_sec))
}

pub fn format_eta_human(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn format_storage_downloads_summary(
    locale: Locale,
    total_bytes: u64,
    completed_count: usize,
    active_and_queued_count: usize,
    failed_count: usize,
) -> String {
    let size = format_bytes_human(total_bytes);
    match locale {
        Locale::Ru => format!(
            "{size} · скачано: {completed_count} · в очереди: {active_and_queued_count} · ошибок: {failed_count}"
        ),
        Locale::En => format!(
            "{size} · {completed_count} completed · {active_and_queued_count} active/queued · {failed_count} failed"
        ),
    }
}
