use harmonia_shared::i18n::{
    find_supported_language, resolve_language_code, resolve_translation_with_fallback,
};
use harmonia_shared::theme::{
    default_harmonia_theme, validate_theme_config, ThemePreferences, ThemeValidationError,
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
pub enum StatusState {
    Offline,
    Connecting,
    Connected,
    LiveSync(i64),
    WsReconnecting,
    UnsupportedTls,
    BlockedNonLoopback,
    ServerIdentityMismatch,
    ConnectionFailed,
    AuthError(String),
    SearchOfflineFallback(String),
    FileError(String),
    DecodeError(String),
    UnsupportedCodec(String),
    AudioError(String),
    StreamError(String),
    #[cfg(feature = "embedded-server")]
    EmbeddedServerError(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingState {
    None,
    NotConnected,
    UnsupportedTls,
    LoopbackQrBlocked,
    ServerError(String),
    QrError(String),
    PairingError(String),
    ApprovalFailed(String),
    ApprovalExpired,
    ApprovedAuto {
        device_id: String,
    },
    Approved {
        device_id: String,
        remaining_secs: i64,
    },
    Active {
        code: String,
        expires_at: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibraryCounts {
    pub albums: usize,
    pub tracks: usize,
    pub artists: usize,
    pub include_artists: bool,
}

/// Resolves the desktop preferences JSON path without requiring external directory crates.
pub fn default_prefs_path() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("HARMONIA_PREFS_PATH") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }

    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))
            .map(PathBuf::from)
            .map(|dir| dir.join("Harmonia").join("preferences.json"))
    }

    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|dir| dir.join("harmonia").join("preferences.json"))
    }
}

/// Loads saved locale from JSON preferences; defaults to Russian (`Locale::Ru`) when missing/invalid.
pub fn load_persisted_locale(path: Option<&Path>) -> Locale {
    let Some(p) = path else {
        return Locale::Ru;
    };
    let Ok(raw) = std::fs::read_to_string(p) else {
        return Locale::Ru;
    };
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
        if let Some(code) = val.get("locale").and_then(|v| v.as_str()) {
            if let Some(locale) = Locale::from_code(code) {
                return locale;
            }
        }
    }
    Locale::Ru
}

/// Persists selected locale JSON into the given preferences file.
pub fn save_persisted_locale(path: &Path, locale: Locale) -> Result<(), String> {
    update_prefs_json(path, |obj| {
        obj.insert(
            "locale".to_string(),
            serde_json::Value::String(locale.code().to_string()),
        );
    })
}

/// Loads up to `limit` recently played track ID strings from local preferences.
pub fn load_recent_track_ids(path: Option<&Path>) -> Vec<String> {
    let Some(p) = path else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(p) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    val.get("recent_track_ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .take(8)
                .collect()
        })
        .unwrap_or_default()
}

/// Persists recently played track IDs into the preferences file without overwriting locale.
pub fn save_recent_track_ids(path: &Path, ids: &[String]) -> Result<(), String> {
    update_prefs_json(path, |obj| {
        let items = ids
            .iter()
            .take(8)
            .map(|id| serde_json::Value::String(id.clone()))
            .collect();
        obj.insert(
            "recent_track_ids".to_string(),
            serde_json::Value::Array(items),
        );
    })
}

/// Loads persisted shuffle/repeat playback preferences.
pub fn load_playback_prefs(path: Option<&Path>) -> (bool, super::RepeatMode) {
    use super::RepeatMode;
    let Some(p) = path else {
        return (false, RepeatMode::Off);
    };
    let Ok(raw) = std::fs::read_to_string(p) else {
        return (false, RepeatMode::Off);
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (false, RepeatMode::Off);
    };
    let shuffle = val
        .get("shuffle")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mode = val
        .get("repeat_mode")
        .and_then(|v| v.as_str())
        .map(|m| match m {
            "track" => RepeatMode::Track,
            "album" => RepeatMode::Album,
            _ => RepeatMode::Off,
        })
        .unwrap_or(RepeatMode::Off);
    (shuffle, mode)
}

/// Persists shuffle/repeat playback preferences without touching other keys.
pub fn save_playback_prefs(
    path: &Path,
    shuffle: bool,
    mode: super::RepeatMode,
) -> Result<(), String> {
    use super::RepeatMode;
    update_prefs_json(path, |obj| {
        obj.insert("shuffle".to_string(), serde_json::Value::Bool(shuffle));
        obj.insert(
            "repeat_mode".to_string(),
            serde_json::Value::String(match mode {
                RepeatMode::Off => "off".to_string(),
                RepeatMode::Track => "track".to_string(),
                RepeatMode::Album => "album".to_string(),
            }),
        );
    })
}

/// Loads persisted non-secret Desktop server URL from preferences.json.
pub fn load_server_url(path: Option<&Path>) -> Option<String> {
    load_prefs_string(path, "server_url")
}

/// Persists non-secret Desktop server URL (never credentials, tokens, or pairing secrets).
pub fn save_server_url(path: &Path, server_url: &str) -> Result<(), String> {
    update_prefs_json(path, |obj| {
        let trimmed = server_url.trim();
        if trimmed.is_empty() {
            obj.remove("server_url");
        } else {
            obj.insert(
                "server_url".to_string(),
                serde_json::Value::String(trimmed.to_string()),
            );
        }
    })
}

/// Loads persisted non-secret advertised server URL for QR pairing payloads.
pub fn load_pairing_server_url(path: Option<&Path>) -> Option<String> {
    load_prefs_string(path, "pairing_server_url")
}

/// Persists non-secret advertised server URL used in Pairing QR codes.
pub fn save_pairing_server_url(path: &Path, advertised_url: &str) -> Result<(), String> {
    update_prefs_json(path, |obj| {
        let trimmed = advertised_url.trim();
        if trimmed.is_empty() {
            obj.remove("pairing_server_url");
        } else {
            obj.insert(
                "pairing_server_url".to_string(),
                serde_json::Value::String(trimmed.to_string()),
            );
        }
    })
}

/// Loads persisted non-secret `server_id` binding from preferences.json.
pub fn load_server_id(path: Option<&Path>) -> Option<String> {
    load_prefs_string(path, "server_id")
}

/// Persists non-secret `server_id` binding for seamless LAN <-> Tailscale endpoint switching.
pub fn save_server_id(path: &Path, server_id: &str) -> Result<(), String> {
    update_prefs_json(path, |obj| {
        let trimmed = server_id.trim();
        if trimmed.is_empty() {
            obj.remove("server_id");
        } else {
            obj.insert(
                "server_id".to_string(),
                serde_json::Value::String(trimmed.to_string()),
            );
        }
    })
}

/// Loads persisted non-secret endpoint URLs associated with the bound server.
pub fn load_endpoint_urls(path: Option<&Path>) -> Vec<String> {
    let Some(p) = path else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(p) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    val.get("endpoint_urls")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Persists non-secret endpoint URLs (never bearer tokens or secrets).
pub fn save_endpoint_urls(path: &Path, endpoints: &[String]) -> Result<(), String> {
    update_prefs_json(path, |obj| {
        let items = endpoints
            .iter()
            .map(|u| serde_json::Value::String(u.clone()))
            .collect();
        obj.insert("endpoint_urls".to_string(), serde_json::Value::Array(items));
    })
}

/// Loads persisted user-selected local music library folder path separately from connection settings.
pub fn load_library_folder_path(path: Option<&Path>) -> Option<String> {
    load_prefs_string(path, "library_folder_path")
}

/// Persists user-selected music library folder path independently of devices, playlists, or URL.
pub fn save_library_folder_path(path: &Path, folder: &str) -> Result<(), String> {
    let trimmed = folder.trim();
    update_prefs_json(path, |obj| {
        if trimmed.is_empty() {
            obj.remove("library_folder_path");
        } else {
            obj.insert(
                "library_folder_path".to_string(),
                serde_json::Value::String(trimmed.to_string()),
            );
        }
    })
}

/// Loads persisted Desktop theme configuration & saved palettes, falling back cleanly to default theme if corrupt.
pub fn load_theme_prefs(path: Option<&Path>) -> ThemePreferences {
    let Some(p) = path else {
        return ThemePreferences::default();
    };
    let Ok(raw) = std::fs::read_to_string(p) else {
        return ThemePreferences::default();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return ThemePreferences::default();
    };
    if let Some(theme_val) = val.get("theme") {
        if let Ok(mut parsed) = serde_json::from_value::<ThemePreferences>(theme_val.clone()) {
            if validate_theme_config(&parsed.active).is_err() {
                parsed.active = default_harmonia_theme();
            }
            parsed
                .saved_palettes
                .retain(|c| validate_theme_config(c).is_ok());
            return parsed;
        }
    }
    ThemePreferences::default()
}

/// Persists active theme palette and user-saved custom palettes without clobbering other preference keys.
pub fn save_theme_prefs(path: &Path, theme: &ThemePreferences) -> Result<(), String> {
    let serialized = serde_json::to_value(theme).map_err(|e| e.to_string())?;
    update_prefs_json(path, |obj| {
        obj.insert("theme".to_string(), serialized);
    })
}

/// Formats theme input validation errors in the active Desktop language.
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
            "Значения HSL: оттенок 0–360°, насыщенность и светлота 0–100%."
        }
        (Locale::En, ThemeValidationError::InvalidHslChannel) => {
            "HSL values: hue 0–360°, saturation and lightness 0–100%."
        }
        (Locale::Ru, ThemeValidationError::BackgroundTooBright) => {
            "Светлая тема активна — при необходимости проверьте контраст текста ниже."
        }
        (Locale::En, ThemeValidationError::BackgroundTooBright) => {
            "Light background active — review text contrast suggestions below if needed."
        }
        (Locale::Ru, ThemeValidationError::InsufficientContrast) => {
            "Выбранный цвет имеет сниженный контраст. Вы можете оставить его или применить подсказку."
        }
        (Locale::En, ThemeValidationError::InsufficientContrast) => {
            "Selected color has reduced contrast. You can keep it or apply a suggestion."
        }
    }
}

/// Returns a human-readable localized label for each of the 21 customizable theme color slots.
pub fn theme_slot_label(
    locale: Locale,
    slot: harmonia_shared::theme::ThemeColorSlot,
) -> &'static str {
    use harmonia_shared::theme::ThemeColorSlot as S;
    match (locale, slot) {
        (Locale::Ru, S::BgMain) => "Основной фон",
        (Locale::En, S::BgMain) => "Main Background",
        (Locale::Ru, S::BgSecondary) => "Вторичный фон",
        (Locale::En, S::BgSecondary) => "Secondary Background",
        (Locale::Ru, S::SurfacePrimary) => "Поверхность",
        (Locale::En, S::SurfacePrimary) => "Primary Surface",
        (Locale::Ru, S::SurfaceSecondary) => "Вторичная поверхность",
        (Locale::En, S::SurfaceSecondary) => "Secondary Surface",
        (Locale::Ru, S::SurfaceElevated) => "Приподнятая поверхность",
        (Locale::En, S::SurfaceElevated) => "Elevated Surface",
        (Locale::Ru, S::TextPrimary) => "Основной текст",
        (Locale::En, S::TextPrimary) => "Primary Text",
        (Locale::Ru, S::TextSecondary) => "Вторичный текст",
        (Locale::En, S::TextSecondary) => "Secondary Text",
        (Locale::Ru, S::TextMuted) => "Приглушённый текст",
        (Locale::En, S::TextMuted) => "Muted Text",
        (Locale::Ru, S::AccentPrimary) => "Основной акцент",
        (Locale::En, S::AccentPrimary) => "Primary Accent",
        (Locale::Ru, S::AccentSecondary) => "Вторичный акцент",
        (Locale::En, S::AccentSecondary) => "Secondary Accent",
        (Locale::Ru, S::ButtonBg) => "Фон кнопок",
        (Locale::En, S::ButtonBg) => "Button Background",
        (Locale::Ru, S::ButtonFg) => "Текст кнопок",
        (Locale::En, S::ButtonFg) => "Button Text",
        (Locale::Ru, S::IconPrimary) => "Основные иконки",
        (Locale::En, S::IconPrimary) => "Primary Icons",
        (Locale::Ru, S::IconSecondary) => "Вторичные иконки",
        (Locale::En, S::IconSecondary) => "Secondary Icons",
        (Locale::Ru, S::Border) => "Границы",
        (Locale::En, S::Border) => "Borders",
        (Locale::Ru, S::Divider) => "Разделители",
        (Locale::En, S::Divider) => "Dividers",
        (Locale::Ru, S::PlayerBackground) => "Фон плеера",
        (Locale::En, S::PlayerBackground) => "Player Background",
        (Locale::Ru, S::PlayerControls) => "Контролы плеера",
        (Locale::En, S::PlayerControls) => "Player Controls",
        (Locale::Ru, S::SelectionHover) => "Выделение / наведение",
        (Locale::En, S::SelectionHover) => "Selection / Hover",
        (Locale::Ru, S::NavBackground) => "Фон навигации",
        (Locale::En, S::NavBackground) => "Navigation Background",
        (Locale::Ru, S::CardBackground) => "Фон карточек",
        (Locale::En, S::CardBackground) => "Card Background",
    }
}

/// Resolves localized text with automatic fallback when empty.
pub fn localize_or_fallback<'a>(localized: &'a str, fallback: &'a str) -> &'a str {
    resolve_translation_with_fallback(localized, fallback)
}

/// Formats local folder validation errors in the active Desktop language.
pub fn format_folder_validation_error(
    locale: Locale,
    err: &crate::folder_picker::FolderValidationError,
) -> String {
    use crate::folder_picker::FolderValidationError;
    match (locale, err) {
        (Locale::Ru, FolderValidationError::Empty) => {
            "Путь к папке с музыкой не может быть пустым.".to_string()
        }
        (Locale::En, FolderValidationError::Empty) => {
            "Music library folder path cannot be empty.".to_string()
        }
        (Locale::Ru, FolderValidationError::NotFound(p)) => {
            format!("Выбранная папка не существует: {p}")
        }
        (Locale::En, FolderValidationError::NotFound(p)) => {
            format!("Selected folder does not exist: {p}")
        }
        (Locale::Ru, FolderValidationError::NotADirectory(p)) => {
            format!("Указанный путь не является папкой: {p}")
        }
        (Locale::En, FolderValidationError::NotADirectory(p)) => {
            format!("Selected path is not a directory: {p}")
        }
        (Locale::Ru, FolderValidationError::Unreadable(p, reason)) => {
            format!("Нет доступа к папке «{p}»: {reason}")
        }
        (Locale::En, FolderValidationError::Unreadable(p, reason)) => {
            format!("Cannot read selected folder \"{p}\": {reason}")
        }
        (Locale::Ru, FolderValidationError::SystemOrRoot(p)) => {
            format!("Корневые или системные каталоги ОС нельзя использовать как медиатеку: {p}")
        }
        (Locale::En, FolderValidationError::SystemOrRoot(p)) => {
            format!("Drive roots and OS system directories cannot be used as a music library: {p}")
        }
        (Locale::Ru, FolderValidationError::InternalAppDir(p)) => {
            format!("Служебный каталог Harmonia нельзя выбрать как папку с музыкой: {p}")
        }
        (Locale::En, FolderValidationError::InternalAppDir(p)) => {
            format!(
                "Harmonia internal data/cache directory cannot be used as the music library: {p}"
            )
        }
    }
}

fn load_prefs_string(path: Option<&Path>, key: &str) -> Option<String> {
    let p = path?;
    let raw = std::fs::read_to_string(p).ok()?;
    let val = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
    val.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn update_prefs_json(
    path: &Path,
    mutate: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
) -> Result<(), String> {
    static PREFS_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    let _guard = PREFS_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut obj = if let Ok(existing) = std::fs::read_to_string(path) {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&existing)
            .unwrap_or_default()
    } else {
        serde_json::Map::new()
    };
    mutate(&mut obj);
    let json = serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

/// Resolves startup locale:
/// 1. `HARMONIA_LOCALE` override (when valid `"ru"` or `"en"`) without modifying saved preferences.
/// 2. Persisted preferences JSON (skipped only if `prefs_path` is `None`).
/// 3. Default `Locale::Ru`.
pub fn resolve_initial_locale(prefs_path: Option<&Path>) -> Locale {
    if let Ok(env_locale) = std::env::var("HARMONIA_LOCALE") {
        if let Some(parsed) = Locale::from_code(&env_locale) {
            return parsed;
        }
    }
    load_persisted_locale(prefs_path)
}

/// Russian 3-form plural selector:
/// - 1, 21, 31... (excluding 11) -> `one`
/// - 2..4, 22..24... (excluding 12..14) -> `few`
/// - 0, 5..20, 25..30... -> `many`
pub fn plural_ru(
    count: usize,
    one: &'static str,
    few: &'static str,
    many: &'static str,
) -> &'static str {
    let mod100 = count % 100;
    let mod10 = count % 10;
    if mod10 == 1 && mod100 != 11 {
        one
    } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
        few
    } else {
        many
    }
}

pub fn format_tracks_count(locale: Locale, count: usize) -> String {
    match locale {
        Locale::Ru => format!("{} {}", count, plural_ru(count, "трек", "трека", "треков")),
        Locale::En => format!("{} {}", count, if count == 1 { "track" } else { "tracks" }),
    }
}

pub fn format_albums_count(locale: Locale, count: usize) -> String {
    match locale {
        Locale::Ru => format!(
            "{} {}",
            count,
            plural_ru(count, "альбом", "альбома", "альбомов")
        ),
        Locale::En => format!("{} {}", count, if count == 1 { "album" } else { "albums" }),
    }
}

pub fn format_artists_count(locale: Locale, count: usize) -> String {
    match locale {
        Locale::Ru => format!(
            "{} {}",
            count,
            plural_ru(count, "исполнитель", "исполнителя", "исполнителей")
        ),
        Locale::En => format!(
            "{} {}",
            count,
            if count == 1 { "artist" } else { "artists" }
        ),
    }
}

/// Real non-fabricated status line for background scan progress stages (Task 7).
pub fn format_scan_status_line(locale: Locale, st: &harmonia_shared::ScanProgressStatus) -> String {
    let stage = st.stage.trim();
    if stage.is_empty() || (stage == "idle" && !st.active) {
        return String::new();
    }
    match (locale, stage) {
        (Locale::Ru, "discovering") => "Поиск аудиофайлов в папке...".to_string(),
        (Locale::En, "discovering") => "Discovering audio files in folder...".to_string(),
        (Locale::Ru, "reconciling") => {
            if st.files_discovered > 0 {
                format!(
                    "Синхронизация перемещений и удалений (найдено {})...",
                    st.files_discovered
                )
            } else {
                "Синхронизация перемещений и удалений...".to_string()
            }
        }
        (Locale::En, "reconciling") => {
            if st.files_discovered > 0 {
                format!(
                    "Reconciling moves & deletions ({} discovered)...",
                    st.files_discovered
                )
            } else {
                "Reconciling moves & deletions...".to_string()
            }
        }
        (Locale::Ru, "reading_metadata") => {
            format!(
                "Чтение метаданных: {} из {}",
                st.files_processed, st.files_discovered
            )
        }
        (Locale::En, "reading_metadata") => {
            format!(
                "Reading metadata: {} of {}",
                st.files_processed, st.files_discovered
            )
        }
        (Locale::Ru, "completed") => {
            let mut msg = format!(
                "Сканирование завершено: +{} добавлено, ~{} обновлено, -{} удалено (всего {})",
                st.tracks_added, st.tracks_updated, st.tracks_removed, st.files_discovered
            );
            if st.skipped_files > 0 {
                msg.push_str(&format!(", пропущено: {}", st.skipped_files));
            }
            msg
        }
        (Locale::En, "completed") => {
            let mut msg = format!(
                "Scan complete: +{} added, ~{} updated, -{} removed ({} discovered)",
                st.tracks_added, st.tracks_updated, st.tracks_removed, st.files_discovered
            );
            if st.skipped_files > 0 {
                msg.push_str(&format!(", skipped: {}", st.skipped_files));
            }
            msg
        }
        (Locale::Ru, "cancelled") => format!(
            "Сканирование отменено (обработано {} из {}).",
            st.files_processed, st.files_discovered
        ),
        (Locale::En, "cancelled") => format!(
            "Scan cancelled (processed {} of {}).",
            st.files_processed, st.files_discovered
        ),
        (Locale::Ru, "error") => format!(
            "Ошибка сканирования (каталог сохранён): {}",
            st.message.as_deref().unwrap_or("неизвестная ошибка")
        ),
        (Locale::En, "error") => format!(
            "Scan error (previous catalog preserved): {}",
            st.message.as_deref().unwrap_or("unknown error")
        ),
        (_, other) => other.to_string(),
    }
}

pub fn format_scan_errors_summary(locale: Locale, errors: &[String]) -> String {
    if errors.is_empty() {
        return String::new();
    }
    let shown: Vec<&str> = errors.iter().take(3).map(String::as_str).collect();
    let extra = errors.len().saturating_sub(shown.len());
    match (locale, extra) {
        (Locale::Ru, 0) => format!("Пропуски / предупреждения:\n{}", shown.join("\n")),
        (Locale::Ru, n) => format!(
            "Пропуски / предупреждения (+ ещё {}):\n{}",
            n,
            shown.join("\n")
        ),
        (Locale::En, 0) => format!("Skipped files / warnings:\n{}", shown.join("\n")),
        (Locale::En, n) => format!(
            "Skipped files / warnings (+{} more):\n{}",
            n,
            shown.join("\n")
        ),
    }
}

pub fn format_devices_count(locale: Locale, count: usize) -> String {
    match locale {
        Locale::Ru => format!(
            "{} {}",
            count,
            plural_ru(
                count,
                "зарегистрированное устройство",
                "зарегистрированных устройства",
                "зарегистрированных устройств"
            )
        ),
        Locale::En => format!(
            "{} {}",
            count,
            if count == 1 {
                "registered device"
            } else {
                "registered devices"
            }
        ),
    }
}

pub fn format_library_summary(locale: Locale, counts: LibraryCounts) -> String {
    if counts.include_artists {
        format!(
            "{} · {} · {}",
            format_albums_count(locale, counts.albums),
            format_tracks_count(locale, counts.tracks),
            format_artists_count(locale, counts.artists)
        )
    } else {
        format!(
            "{} · {}",
            format_albums_count(locale, counts.albums),
            format_tracks_count(locale, counts.tracks)
        )
    }
}

pub fn format_albums_subtitle(locale: Locale, connected: bool, count: usize) -> String {
    if count == 0 {
        return match (locale, connected) {
            (Locale::Ru, true) => "В медиатеке нет альбомов".to_string(),
            (Locale::Ru, false) => {
                "Подключитесь к серверу Harmonia для просмотра альбомов".to_string()
            }
            (Locale::En, true) => "No albums found in library".to_string(),
            (Locale::En, false) => "Connect to a Harmonia server to explore albums".to_string(),
        };
    }
    match locale {
        Locale::Ru => format!("{} в медиатеке", format_albums_count(locale, count)),
        Locale::En => format!("{} in library", format_albums_count(locale, count)),
    }
}

pub fn format_tracks_subtitle(locale: Locale, query: &str, count: usize) -> String {
    let q = query.trim();
    if !q.is_empty() {
        return match locale {
            Locale::Ru => format!(
                "{} {} по запросу «{}»",
                count,
                plural_ru(count, "совпадение", "совпадения", "совпадений"),
                q
            ),
            Locale::En => format!(
                "{} {} for \"{}\"",
                count,
                if count == 1 { "match" } else { "matches" },
                q
            ),
        };
    }
    match locale {
        Locale::Ru => format!("{} в медиатеке", format_tracks_count(locale, count)),
        Locale::En => format!("{} in library", format_tracks_count(locale, count)),
    }
}

pub fn format_artists_subtitle(locale: Locale, count: usize) -> String {
    match locale {
        Locale::Ru => format!("{} в медиатеке", format_artists_count(locale, count)),
        Locale::En => format!("{} in library", format_artists_count(locale, count)),
    }
}

pub fn format_artist_stats(locale: Locale, albums: usize, tracks: usize) -> String {
    format!(
        "{} · {}",
        format_albums_count(locale, albums),
        format_tracks_count(locale, tracks)
    )
}

pub fn format_search_subtitle(
    locale: Locale,
    query: &str,
    tracks: usize,
    albums: usize,
    artists: usize,
) -> String {
    let q = query.trim();
    if q.is_empty() {
        return ui_copy(locale).search_subtitle_idle.to_string();
    }
    let total = tracks + albums + artists;
    match locale {
        Locale::Ru => format!(
            "По запросу «{}»: {} {}",
            q,
            total,
            plural_ru(total, "результат", "результата", "результатов")
        ),
        Locale::En => format!(
            "{} {} for \"{}\"",
            total,
            if total == 1 { "result" } else { "results" },
            q
        ),
    }
}

pub fn format_status_text(locale: Locale, status: &StatusState) -> String {
    match (locale, status) {
        (Locale::Ru, StatusState::Offline) => "Не в сети".to_string(),
        (Locale::Ru, StatusState::Connecting) => "Подключение...".to_string(),
        (Locale::Ru, StatusState::Connected) => "Подключено".to_string(),
        (Locale::Ru, StatusState::LiveSync(rev)) => {
            format!("Подключено · live (rev {})", rev)
        }
        (Locale::Ru, StatusState::WsReconnecting) => {
            "Подключено · переподключение синхронизации...".to_string()
        }
        (Locale::Ru, StatusState::UnsupportedTls) => format_unsupported_tls_error(locale),
        (Locale::Ru, StatusState::BlockedNonLoopback) => {
            "Заблокирован не-loopback адрес".to_string()
        }
        (Locale::Ru, StatusState::ServerIdentityMismatch) => {
            "По указанному адресу отвечает другой сервер Harmonia (ID не совпадает)".to_string()
        }
        (Locale::Ru, StatusState::ConnectionFailed) => "Ошибка подключения".to_string(),
        (Locale::Ru, StatusState::AuthError(msg)) => format!("Ошибка авторизации: {}", msg),
        (Locale::Ru, StatusState::SearchOfflineFallback(_)) => {
            "Сервер недоступен — показаны совпадения из локального кэша".to_string()
        }
        (Locale::Ru, StatusState::FileError(msg)) => format!("Ошибка файла: {}", msg),
        (Locale::Ru, StatusState::DecodeError(msg)) => format!("Ошибка декодирования: {}", msg),
        (Locale::Ru, StatusState::UnsupportedCodec(fmt)) => format!(
            "Формат «{}» не поддерживается на Desktop (поддерживаются: FLAC, MP3, M4A/AAC, OGG, WAV)",
            fmt
        ),
        (Locale::Ru, StatusState::AudioError(msg)) => format!("Ошибка аудио: {}", msg),
        (Locale::Ru, StatusState::StreamError(msg)) => format!("Ошибка потока: {}", msg),
        #[cfg(feature = "embedded-server")]
        (Locale::Ru, StatusState::EmbeddedServerError(msg)) => {
            format!("Ошибка встроенного сервера: {}", msg)
        }

        (Locale::En, StatusState::Offline) => "Offline".to_string(),
        (Locale::En, StatusState::Connecting) => "Connecting...".to_string(),
        (Locale::En, StatusState::Connected) => "Connected".to_string(),
        (Locale::En, StatusState::LiveSync(rev)) => {
            format!("Connected · live sync (rev {})", rev)
        }
        (Locale::En, StatusState::WsReconnecting) => {
            "Connected · live sync reconnecting...".to_string()
        }
        (Locale::En, StatusState::UnsupportedTls) => format_unsupported_tls_error(locale),
        (Locale::En, StatusState::BlockedNonLoopback) => "Blocked non-loopback URL".to_string(),
        (Locale::En, StatusState::ServerIdentityMismatch) => {
            "Another Harmonia server responded at that URL (server_id mismatch)".to_string()
        }
        (Locale::En, StatusState::ConnectionFailed) => "Connection Failed".to_string(),
        (Locale::En, StatusState::AuthError(msg)) => format!("Auth Error: {}", msg),
        (Locale::En, StatusState::SearchOfflineFallback(_)) => {
            "Server unreachable — showing cached library matches".to_string()
        }
        (Locale::En, StatusState::FileError(msg)) => format!("File error: {}", msg),
        (Locale::En, StatusState::DecodeError(msg)) => format!("Decode error: {}", msg),
        (Locale::En, StatusState::UnsupportedCodec(fmt)) => format!(
            "Format \"{}\" is not supported on Desktop (supported: FLAC, MP3, M4A/AAC, OGG, WAV)",
            fmt
        ),
        (Locale::En, StatusState::AudioError(msg)) => format!("Audio error: {}", msg),
        (Locale::En, StatusState::StreamError(msg)) => format!("Stream error: {}", msg),
        #[cfg(feature = "embedded-server")]
        (Locale::En, StatusState::EmbeddedServerError(msg)) => {
            format!("Embedded server error: {}", msg)
        }
    }
}

pub fn format_pairing_status(locale: Locale, pairing: &PairingState) -> String {
    match (locale, pairing) {
        (_, PairingState::None) => String::new(),
        (Locale::Ru, PairingState::NotConnected) => "Нет подключения к серверу".to_string(),
        (Locale::Ru, PairingState::UnsupportedTls) => format_unsupported_tls_error(locale),
        (Locale::Ru, PairingState::LoopbackQrBlocked) => format_loopback_qr_error(locale),
        (Locale::Ru, PairingState::ServerError(msg)) => format!("Ошибка сервера: {}", msg),
        (Locale::Ru, PairingState::QrError(msg)) => format!("Ошибка QR: {}", msg),
        (Locale::Ru, PairingState::PairingError(msg)) => format!("Ошибка сопряжения: {}", msg),
        (Locale::Ru, PairingState::ApprovalFailed(msg)) => {
            format!("Не удалось подтвердить сопряжение: {}", msg)
        }
        (Locale::Ru, PairingState::ApprovalExpired) => {
            "Временный ключ доставки истёк и был очищен. Запросите новое сопряжение.".to_string()
        }
        (Locale::Ru, PairingState::ApprovedAuto { device_id }) => format!(
            "Устройство {} одобрено — учётные данные переданы автоматически.",
            device_id
        ),
        (
            Locale::Ru,
            PairingState::Approved {
                device_id,
                remaining_secs,
            },
        ) => format!(
            "Устройство {} одобрено. Введите одноразовый ключ на Android (осталось {} с).",
            device_id, remaining_secs
        ),
        (Locale::Ru, PairingState::Active { code, expires_at }) => {
            format!("Код: {}  ·  Истекает: {}", code, expires_at)
        }

        (Locale::En, PairingState::NotConnected) => "Not connected".to_string(),
        (Locale::En, PairingState::UnsupportedTls) => format_unsupported_tls_error(locale),
        (Locale::En, PairingState::LoopbackQrBlocked) => format_loopback_qr_error(locale),
        (Locale::En, PairingState::ServerError(msg)) => format!("Server error: {}", msg),
        (Locale::En, PairingState::QrError(msg)) => format!("QR error: {}", msg),
        (Locale::En, PairingState::PairingError(msg)) => format!("Pairing error: {}", msg),
        (Locale::En, PairingState::ApprovalFailed(msg)) => {
            format!("Failed to approve pairing: {}", msg)
        }
        (Locale::En, PairingState::ApprovalExpired) => {
            "Temporary delivery capability expired and was cleared. Request a new pairing."
                .to_string()
        }
        (Locale::En, PairingState::ApprovedAuto { device_id }) => format!(
            "Device {} approved — encrypted credentials delivered automatically.",
            device_id
        ),
        (
            Locale::En,
            PairingState::Approved {
                device_id,
                remaining_secs,
            },
        ) => format!(
            "Device {} approved. Enter the one-time capability on Android ({}s left).",
            device_id, remaining_secs
        ),
        (Locale::En, PairingState::Active { code, expires_at }) => {
            format!("Code: {}  ·  Expires: {}", code, expires_at)
        }
    }
}

pub fn format_capability_countdown(
    locale: Locale,
    remaining_secs: i64,
    expires_at: &str,
) -> String {
    let mins = remaining_secs.max(0) / 60;
    let secs = remaining_secs.max(0) % 60;
    match locale {
        Locale::Ru => format!("Истекает через {:02}:{:02} ({})", mins, secs, expires_at),
        Locale::En => format!("Expires in {:02}:{:02} ({})", mins, secs, expires_at),
    }
}

pub fn format_empty_url_error(locale: Locale) -> String {
    match locale {
        Locale::Ru => "Укажите адрес сервера (http://...)".to_string(),
        Locale::En => "Enter a server URL (http://...)".to_string(),
    }
}

pub fn format_unsupported_tls_error(locale: Locale) -> String {
    match locale {
        Locale::Ru => "Протоколы https:// и wss:// не поддерживаются без настроенной проверки TLS-сертификатов. Используйте plain http:// (например, через Tailscale).".to_string(),
        Locale::En => "HTTPS and WSS are not supported without verified TLS certificate configuration. Use plain http:// (for example, over Tailscale).".to_string(),
    }
}

pub fn format_unsupported_scheme_error(locale: Locale, scheme: &str) -> String {
    match locale {
        Locale::Ru => format!(
            "Неподдерживаемая схема адреса «{}». Используйте http://.",
            scheme
        ),
        Locale::En => format!("Unsupported URL scheme \"{}\". Use http://.", scheme),
    }
}

pub fn format_loopback_qr_error(locale: Locale) -> String {
    match locale {
        Locale::Ru => "QR-код заблокирован: локальный адрес (localhost / 127.0.0.1 / ::1) недоступен с Android. Введите внешний LAN или Tailscale адрес сервера.".to_string(),
        Locale::En => "QR generation blocked: localhost / loopback addresses (127.0.0.1 / ::1) are unreachable from Android. Enter a reachable LAN or Tailscale server URL.".to_string(),
    }
}

pub fn format_search_offline_subtitle(
    locale: Locale,
    query: &str,
    tracks: usize,
    albums: usize,
    artists: usize,
) -> String {
    let q = query.trim();
    let total = tracks + albums + artists;
    match locale {
        Locale::Ru => format!(
            "Поиск на сервере недоступен · локально найдено {} {} по запросу «{}»",
            total,
            plural_ru(total, "совпадение", "совпадения", "совпадений"),
            q
        ),
        Locale::En => format!(
            "Server search unavailable · {} local {} for \"{}\"",
            total,
            if total == 1 { "match" } else { "matches" },
            q
        ),
    }
}

pub fn format_last_seen(locale: Locale, raw: Option<&str>) -> String {
    match raw {
        Some(v) if !v.trim().is_empty() => v.to_string(),
        _ => match locale {
            Locale::Ru => "никогда".to_string(),
            Locale::En => "never".to_string(),
        },
    }
}

pub fn format_playlists_subtitle(locale: Locale, connected: bool, count: usize) -> String {
    if !connected && count == 0 {
        return match locale {
            Locale::Ru => "Подключитесь к серверу для синхронизации плейлистов".to_string(),
            Locale::En => "Connect to your server to synchronize playlists".to_string(),
        };
    }
    match locale {
        Locale::Ru => format!("Пользовательских плейлистов: {}", count),
        Locale::En => {
            format!(
                "{} user {}",
                count,
                if count == 1 { "playlist" } else { "playlists" }
            )
        }
    }
}

pub fn format_playlist_added(locale: Locale, playlist_name: &str) -> String {
    match locale {
        Locale::Ru => format!("Добавлено в плейлист «{}»", playlist_name),
        Locale::En => format!("Added to playlist \"{}\"", playlist_name),
    }
}

pub fn format_playlist_duplicate(locale: Locale, playlist_name: &str) -> String {
    match locale {
        Locale::Ru => format!("Трек уже есть в плейлисте «{}»", playlist_name),
        Locale::En => format!("Track is already in \"{}\"", playlist_name),
    }
}

pub fn format_playlist_conflict_refreshed(locale: Locale) -> &'static str {
    match locale {
        Locale::Ru => "Плейлист был обновлён на другом устройстве — список синхронизирован.",
        Locale::En => "Playlist was updated on another device — view refreshed.",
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
            "Image exceeds the 10 MiB upload limit.".to_string()
        }
        (Locale::Ru, ArtworkValidationError::UnsupportedFormat) => {
            "Поддерживаются только изображения PNG, JPEG и WebP.".to_string()
        }
        (Locale::En, ArtworkValidationError::UnsupportedFormat) => {
            "Only PNG, JPEG, and WebP image files are supported.".to_string()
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

pub struct UiCopy {
    pub app_title: &'static str,
    pub nav_home: &'static str,
    pub nav_search: &'static str,
    pub sidebar_subtitle: &'static str,
    pub sidebar_library_heading: &'static str,
    pub sidebar_quick_picks: &'static str,
    pub nav_albums: &'static str,
    pub nav_tracks: &'static str,
    pub nav_artists: &'static str,
    pub nav_playlists: &'static str,
    pub nav_devices: &'static str,
    pub nav_settings: &'static str,
    pub nav_skia_poc: &'static str,
    pub sidebar_server_online: &'static str,
    pub sidebar_server_offline: &'static str,
    pub sidebar_connect_prompt: &'static str,

    pub top_page_albums: &'static str,
    pub top_page_tracks: &'static str,
    pub top_page_search: &'static str,
    pub top_page_artists: &'static str,
    pub top_page_playlists: &'static str,
    pub top_page_devices: &'static str,
    pub top_page_settings: &'static str,
    pub top_back_to_albums: &'static str,
    pub top_search_placeholder: &'static str,
    pub top_refresh_library: &'static str,
    pub top_connect: &'static str,

    pub home_title: &'static str,
    pub home_recent_played: &'static str,
    pub home_quick_access: &'static str,
    pub home_recent_albums: &'static str,
    pub home_artists_title: &'static str,
    pub home_open_albums: &'static str,
    pub home_open_tracks: &'static str,
    pub home_empty_title: &'static str,
    pub home_empty_body: &'static str,

    pub search_title: &'static str,
    pub search_subtitle_idle: &'static str,
    pub search_top_result: &'static str,
    pub search_type_artist: &'static str,
    pub search_type_album: &'static str,
    pub search_type_track: &'static str,
    pub search_songs_title: &'static str,
    pub search_albums_title: &'static str,
    pub search_artists_title: &'static str,
    pub search_browse_hint: &'static str,

    pub input_default_placeholder: &'static str,
    pub unknown_artist: &'static str,
    pub connect_to_server_cta: &'static str,
    pub lite_empty_library_title: &'static str,
    pub lite_empty_library_body: &'static str,
    pub lite_select_folder_cta: &'static str,
    pub lite_library_subtitle: &'static str,

    pub albums_title: &'static str,
    pub albums_sort_label: &'static str,
    pub albums_sort_year: &'static str,
    pub albums_sort_artist: &'static str,
    pub albums_sort_title: &'static str,
    pub albums_sort_year_by_artist: &'static str,
    pub albums_dir_asc: &'static str,
    pub albums_dir_desc: &'static str,
    pub albums_group_toggle: &'static str,
    pub albums_unknown_year: &'static str,
    pub albums_various_artists: &'static str,
    pub albums_empty_connected_title: &'static str,
    pub albums_empty_disconnected_title: &'static str,
    pub albums_empty_connected_body: &'static str,
    pub albums_empty_disconnected_body: &'static str,
    pub albums_all_back: &'static str,
    pub album_kicker: &'static str,
    pub album_play: &'static str,
    pub album_play_short: &'static str,
    pub album_add_queue: &'static str,
    pub track_queue_label: &'static str,
    pub track_add_playlist_label: &'static str,
    pub track_actions_label: &'static str,

    pub tracks_title: &'static str,
    pub tracks_search_title: &'static str,
    pub tracks_empty_search_title: &'static str,
    pub tracks_empty_library_title: &'static str,
    pub tracks_empty_disconnected_title: &'static str,
    pub tracks_empty_connected_body: &'static str,
    pub tracks_empty_disconnected_body: &'static str,
    pub tracks_col_index: &'static str,
    pub tracks_col_title: &'static str,
    pub tracks_col_album: &'static str,
    pub tracks_col_format: &'static str,
    pub tracks_col_time: &'static str,
    pub tracks_empty_album_fallback: &'static str,

    pub artists_title: &'static str,
    pub artists_empty_connected_title: &'static str,
    pub artists_empty_disconnected_title: &'static str,
    pub artists_all_back: &'static str,
    pub artist_kicker: &'static str,
    pub artist_play_all: &'static str,
    pub artist_add_queue: &'static str,
    pub artist_albums_section: &'static str,
    pub artist_tracks_section: &'static str,
    pub artist_empty_tracks: &'static str,

    pub devices_title: &'static str,
    pub devices_subtitle_desc: &'static str,
    pub devices_pair_title: &'static str,
    pub devices_pair_desc: &'static str,
    pub devices_regenerate_qr: &'static str,
    pub devices_start_pairing: &'static str,
    pub devices_qr_connected_hint: &'static str,
    pub devices_qr_disconnected_hint: &'static str,
    pub devices_pending_title: &'static str,
    pub devices_approve_label: &'static str,
    pub devices_reject_label: &'static str,
    pub devices_pairing_url_label: &'static str,
    pub devices_pairing_url_placeholder: &'static str,
    pub devices_capability_title: &'static str,
    pub devices_capability_hint: &'static str,
    pub devices_capability_copy: &'static str,
    pub devices_capability_copied: &'static str,
    pub devices_capability_dismiss: &'static str,
    pub devices_capability_device_prefix: &'static str,
    pub devices_authorized_title: &'static str,
    pub devices_refresh: &'static str,
    pub devices_empty_title: &'static str,
    pub devices_last_seen_prefix: &'static str,
    pub devices_rename: &'static str,
    pub devices_revoke_label: &'static str,
    pub devices_status_active: &'static str,
    pub devices_status_revoked: &'static str,
    pub devices_delete_revoked_label: &'static str,
    pub devices_delete_all_revoked: &'static str,
    pub devices_delete_confirm_title: &'static str,
    pub devices_delete_confirm_body: &'static str,
    pub devices_delete_all_confirm_title: &'static str,
    pub devices_delete_all_confirm_body: &'static str,
    pub devices_delete_btn: &'static str,

    pub settings_title: &'static str,
    pub settings_subtitle: &'static str,
    pub settings_conn_title: &'static str,
    pub settings_server_url_label: &'static str,
    pub settings_api_token_label: &'static str,
    pub settings_api_token_placeholder: &'static str,
    pub settings_status_prefix: &'static str,
    pub settings_status_ready: &'static str,
    pub settings_reconnect: &'static str,
    pub settings_save_connect: &'static str,
    pub settings_discover_btn: &'static str,
    pub tailscale_title: &'static str,
    pub tailscale_refresh: &'static str,
    pub tailscale_copy: &'static str,
    pub tailscale_connected_label: &'static str,
    pub tailscale_disconnected_label: &'static str,
    pub tailscale_not_installed_label: &'static str,
    pub tailscale_needs_login_label: &'static str,
    pub tailscale_action_connect: &'static str,
    pub tailscale_action_install: &'static str,
    pub tailscale_hint_devices: &'static str,
    pub settings_disconnect_btn: &'static str,
    pub settings_server_identity_prefix: &'static str,
    pub settings_library_title: &'static str,
    pub settings_library_placeholder: &'static str,
    pub settings_scan_library: &'static str,
    pub settings_scan_running: &'static str,
    pub settings_scan_cancel: &'static str,
    pub settings_scan_cancelling: &'static str,
    pub settings_folder_title: &'static str,
    pub settings_folder_indexed_label: &'static str,
    pub settings_folder_selected_label: &'static str,
    pub settings_folder_not_indexed: &'static str,
    pub settings_folder_not_selected: &'static str,
    pub settings_folder_browse_btn: &'static str,
    pub settings_folder_apply_scan_btn: &'static str,
    pub settings_folder_save_only_btn: &'static str,
    pub settings_folder_revert_btn: &'static str,
    pub settings_folder_pending_notice: &'static str,
    pub settings_folder_synced_notice: &'static str,
    pub settings_folder_picker_title: &'static str,
    pub settings_language_label: &'static str,
    pub settings_lang_ru: &'static str,
    pub settings_lang_en: &'static str,
    pub settings_theme_label: &'static str,
    pub settings_theme_value: &'static str,
    pub settings_version_label: &'static str,
    pub theme_section_title: &'static str,
    pub appearance_mode_label: &'static str,
    pub appearance_mode_dark: &'static str,
    pub appearance_mode_light: &'static str,
    pub appearance_mode_system: &'static str,
    pub appearance_reduced_motion_label: &'static str,
    pub appearance_motion_system: &'static str,
    pub appearance_motion_on: &'static str,
    pub appearance_motion_off: &'static str,
    pub appearance_presets_label: &'static str,
    pub appearance_custom_palettes_label: &'static str,
    pub theme_preset_default_name: &'static str,
    pub theme_preset_default_desc: &'static str,
    pub theme_preset_soft_white_name: &'static str,
    pub theme_preset_soft_white_desc: &'static str,
    pub theme_preset_pearl_name: &'static str,
    pub theme_preset_pearl_desc: &'static str,
    pub theme_preset_pure_white_name: &'static str,
    pub theme_preset_pure_white_desc: &'static str,
    pub theme_preset_soft_light_name: &'static str,
    pub theme_preset_soft_light_desc: &'static str,
    pub theme_preset_light_glass_name: &'static str,
    pub theme_preset_light_glass_desc: &'static str,
    pub theme_target_accent: &'static str,
    pub theme_target_bg: &'static str,
    pub theme_slots_label: &'static str,
    pub theme_hex_label: &'static str,
    pub theme_hsl_label: &'static str,
    pub theme_reset_slot_btn: &'static str,
    pub theme_save_btn: &'static str,
    pub theme_cancel_preview_btn: &'static str,
    pub theme_reset_btn: &'static str,
    pub theme_preview_notice: &'static str,
    pub theme_palettes_label: &'static str,
    pub theme_palette_name_placeholder: &'static str,
    pub theme_save_palette_btn: &'static str,
    pub theme_rename_palette_btn: &'static str,
    pub theme_duplicate_palette_btn: &'static str,
    pub theme_contrast_label: &'static str,
    pub theme_contrast_preview_btn: &'static str,
    pub theme_contrast_apply_btn: &'static str,
    pub theme_contrast_keep_btn: &'static str,
    pub theme_contrast_ok: &'static str,
    pub window_minimize: &'static str,
    pub window_maximize: &'static str,
    pub window_restore: &'static str,
    pub window_close: &'static str,

    pub queue_title: &'static str,
    pub queue_now_playing: &'static str,
    pub queue_next_up: &'static str,
    pub queue_clear: &'static str,
    pub queue_close_label: &'static str,
    pub queue_remove_label: &'static str,
    pub queue_empty_title: &'static str,
    pub queue_empty_hint: &'static str,

    pub player_nothing_playing: &'static str,
    pub player_select_hint: &'static str,
    pub player_library_fallback: &'static str,
    pub player_prev_label: &'static str,
    pub player_play_label: &'static str,
    pub player_pause_label: &'static str,
    pub player_next_label: &'static str,
    pub player_shuffle_label: &'static str,
    pub player_repeat_off_label: &'static str,
    pub player_repeat_track_label: &'static str,
    pub player_repeat_album_label: &'static str,
    pub player_stop_label: &'static str,
    pub player_queue_label: &'static str,
    pub player_mute_label: &'static str,
    pub player_unmute_label: &'static str,

    pub ctx_play_now: &'static str,
    pub ctx_add_queue: &'static str,
    pub ctx_add_playlist: &'static str,
    pub ctx_view_album: &'static str,
    pub ctx_view_artist: &'static str,
    pub ctx_edit_metadata: &'static str,

    pub playlists_title: &'static str,
    pub playlists_new_btn: &'static str,
    pub playlists_empty_title: &'static str,
    pub playlists_empty_body: &'static str,
    pub playlists_all_back: &'static str,
    pub playlist_kicker: &'static str,
    pub playlist_play: &'static str,
    pub playlist_add_queue: &'static str,
    pub playlist_rename_btn: &'static str,
    pub playlist_cover_btn: &'static str,
    pub playlist_delete_btn: &'static str,
    pub playlist_empty_tracks_title: &'static str,
    pub playlist_empty_tracks_hint: &'static str,
    pub playlist_unavailable_badge: &'static str,
    pub playlist_move_up: &'static str,
    pub playlist_move_down: &'static str,
    pub playlist_remove_track: &'static str,
    pub playlist_create_title: &'static str,
    pub playlist_rename_title: &'static str,
    pub playlist_name_placeholder: &'static str,
    pub playlist_desc_placeholder: &'static str,
    pub playlist_delete_title: &'static str,
    pub playlist_delete_confirm: &'static str,
    pub playlist_add_popup_title: &'static str,
    pub playlist_quick_create_placeholder: &'static str,
    pub playlist_quick_create_btn: &'static str,
    pub playlist_cover_crop_title: &'static str,
    pub playlist_choose_image_btn: &'static str,
    pub playlist_crop_pos_x: &'static str,
    pub playlist_crop_pos_y: &'static str,
    pub playlist_crop_zoom: &'static str,
    pub playlist_crop_upload_btn: &'static str,

    pub dialog_close_label: &'static str,
    pub dialog_connect_title: &'static str,
    pub dialog_connect_desc: &'static str,
    pub dialog_connect_server_url: &'static str,
    pub dialog_connect_api_token: &'static str,
    pub dialog_connect_token_placeholder: &'static str,
    pub dialog_cancel: &'static str,
    pub dialog_connect_btn: &'static str,
    pub dialog_rename_title: &'static str,
    pub dialog_rename_placeholder: &'static str,
    pub dialog_save: &'static str,
    pub dialog_meta_title: &'static str,
    pub dialog_meta_track_title: &'static str,
    pub dialog_meta_artists: &'static str,
    pub dialog_meta_artists_placeholder: &'static str,
    pub dialog_meta_album: &'static str,
    pub dialog_meta_year: &'static str,
    pub dialog_meta_genre: &'static str,
    pub dialog_meta_save_db: &'static str,
    pub dialog_meta_write_file_step: &'static str,
    pub dialog_meta_confirm_prompt: &'static str,
    pub dialog_meta_confirm_write_btn: &'static str,
    pub dialog_meta_saving: &'static str,
    pub dialog_meta_back: &'static str,
}

const RU_COPY: UiCopy = UiCopy {
    app_title: "Harmonia",
    nav_home: "Главная",
    nav_search: "Поиск",
    sidebar_subtitle: "Аудиоплеер",
    sidebar_library_heading: "Медиатека",
    sidebar_quick_picks: "Недавно добавлено",
    nav_albums: "Альбомы",
    nav_tracks: "Треки",
    nav_artists: "Исполнители",
    nav_playlists: "Плейлисты",
    nav_devices: "Устройства",
    nav_settings: "Настройки",
    nav_skia_poc: "Тест Liquid Glass",
    sidebar_server_online: "Сервер в сети",
    sidebar_server_offline: "Не в сети",
    sidebar_connect_prompt: "Подключитесь для просмотра",

    top_page_albums: "Альбомы",
    top_page_tracks: "Треки",
    top_page_search: "Поиск",
    top_page_artists: "Исполнители",
    top_page_playlists: "Плейлисты",
    top_page_devices: "Устройства и сопряжение",
    top_page_settings: "Настройки",
    top_back_to_albums: "Назад",
    top_search_placeholder: "Поиск треков, альбомов, исполнителей...",
    top_refresh_library: "Обновить медиатеку",
    top_connect: "Подключить",

    home_title: "Главная",
    home_recent_played: "Недавно прослушано",
    home_quick_access: "Быстрый доступ",
    home_recent_albums: "Недавно добавленные альбомы",
    home_artists_title: "Исполнители",
    home_open_albums: "Все альбомы",
    home_open_tracks: "Все треки",
    home_empty_title: "Подключите медиатеку Harmonia",
    home_empty_body: "Подключитесь к серверу Harmonia для просмотра альбомов, исполнителей, треков и воспроизведения музыки.",

    search_title: "Поиск",
    search_subtitle_idle: "Ищите треки, альбомы и исполнителей в вашей медиатеке Harmonia.",
    search_top_result: "Лучшее совпадение",
    search_type_artist: "Исполнитель",
    search_type_album: "Альбом",
    search_type_track: "Трек",
    search_songs_title: "Треки",
    search_albums_title: "Альбомы",
    search_artists_title: "Исполнители",
    search_browse_hint: "Разделы медиатеки",

    input_default_placeholder: "Поиск...",
    unknown_artist: "Неизвестный исполнитель",
    connect_to_server_cta: "Подключиться к серверу",
    lite_empty_library_title: "Локальная медиатека пуста",
    lite_empty_library_body: "Выберите папку с музыкой в Настройках, чтобы просканировать и слушать аудиофайлы.",
    lite_select_folder_cta: "Выбрать папку с музыкой",
    lite_library_subtitle: "Выберите папку с музыкой для индексации локальных файлов.",

    albums_title: "Альбомы",
    albums_sort_label: "Сортировка:",
    albums_sort_year: "По году",
    albums_sort_artist: "По исполнителю",
    albums_sort_title: "По названию",
    albums_sort_year_by_artist: "Годы по исполнителям",
    albums_dir_asc: "↑ По возрастанию",
    albums_dir_desc: "↓ По убыванию",
    albums_group_toggle: "Группировать",
    albums_unknown_year: "Год не указан",
    albums_various_artists: "Разные исполнители",
    albums_empty_connected_title: "Медиатека альбомов пуста",
    albums_empty_disconnected_title: "Нет подключения к серверу",
    albums_empty_connected_body: "Запустите сканирование в Настройках или добавьте аудиофайлы на сервер.",
    albums_empty_disconnected_body: "Подключитесь к серверу Harmonia для просмотра альбомов, обложек и воспроизведения.",
    albums_all_back: "Все альбомы",
    album_kicker: "Альбом",
    album_play: "Слушать альбом",
    album_play_short: "Слушать",
    album_add_queue: "В очередь",
    track_queue_label: "Добавить в очередь",
    track_add_playlist_label: "Добавить в плейлист",
    track_actions_label: "Действия с треком",

    tracks_title: "Треки",
    tracks_search_title: "Результаты поиска",
    tracks_empty_search_title: "Совпадений не найдено",
    tracks_empty_library_title: "В медиатеке нет треков",
    tracks_empty_disconnected_title: "Нет подключения к серверу",
    tracks_empty_connected_body: "Попробуйте другой запрос или просканируйте папку с музыкой.",
    tracks_empty_disconnected_body: "Подключитесь к серверу Harmonia для поиска и воспроизведения треков.",
    tracks_col_index: "#",
    tracks_col_title: "Название",
    tracks_col_album: "Альбом",
    tracks_col_format: "Формат",
    tracks_col_time: "Время",
    tracks_empty_album_fallback: "-",

    artists_title: "Исполнители",
    artists_empty_connected_title: "Исполнители пока не найдены",
    artists_empty_disconnected_title: "Нет подключения к серверу",
    artists_all_back: "Все исполнители",
    artist_kicker: "Исполнитель",
    artist_play_all: "Слушать",
    artist_add_queue: "В очередь",
    artist_albums_section: "Дискография",
    artist_tracks_section: "Треки",
    artist_empty_tracks: "Для этого исполнителя пока нет индексированных треков.",

    devices_title: "Устройства и сопряжение",
    devices_subtitle_desc: "Подключение устройств (обнаружение в сети, ручной ввод адреса или QR) с E2EE-шифрованием (Pairing v3).",
    devices_pair_title: "Новое устройство",
    devices_pair_desc: "Опциональный QR-код (либо выберите сервер прямо на устройстве)",
    devices_regenerate_qr: "Обновить QR",
    devices_start_pairing: "Создать QR-код",
    devices_qr_connected_hint: "Нажмите «Создать QR-код» для начала короткой сессии сопряжения.",
    devices_qr_disconnected_hint: "Сначала подключитесь к серверу для начала сопряжения.",
    devices_pending_title: "Ожидающие запросы",
    devices_approve_label: "Подтвердить сопряжение",
    devices_reject_label: "Отклонить сопряжение",
    devices_pairing_url_label: "Публичный адрес сервера для QR (LAN / Tailscale)",
    devices_pairing_url_placeholder: "Например: http://100.64.0.10:8083",
    devices_capability_title: "Ключ доставки (одноразовый)",
    devices_capability_hint: "Временное одноразовое значение авторизации. Введите этот 64-символьный ключ в поток сопряжения на Android.",
    devices_capability_copy: "Копировать ключ",
    devices_capability_copied: "Скопировано",
    devices_capability_dismiss: "Скрыть",
    devices_capability_device_prefix: "Устройство: ",
    devices_authorized_title: "Авторизованные устройства",
    devices_refresh: "Обновить",
    devices_empty_title: "Сопряжённых устройств пока нет",
    devices_last_seen_prefix: " · Активность: ",
    devices_rename: "Переименовать",
    devices_revoke_label: "Отозвать устройство",
    devices_status_active: "Активно",
    devices_status_revoked: "Отозвано",
    devices_delete_revoked_label: "Удалить отозванное устройство",
    devices_delete_all_revoked: "Удалить все отозванные",
    devices_delete_confirm_title: "Удалить устройство?",
    devices_delete_confirm_body: "Отозванное устройство будет окончательно удалено с сервера.",
    devices_delete_all_confirm_title: "Удалить все отозванные устройства?",
    devices_delete_all_confirm_body: "Все отозванные устройства будут окончательно удалены с сервера. Активные устройства останутся.",
    devices_delete_btn: "Удалить",

    settings_title: "Настройки",
    settings_subtitle: "Адрес сервера Harmonia, учётные данные, язык и синхронизация медиатеки.",
    settings_conn_title: "Подключение к серверу",
    settings_server_url_label: "Адрес сервера",
    settings_api_token_label: "Токен API (хранится в связке ключей ОС)",
    settings_api_token_placeholder: "Введите Bearer-токен или оставьте пустым для сохранённого токена",
    settings_status_prefix: "Статус: ",
    settings_status_ready: "Готово",
    settings_reconnect: "Переподключить",
    settings_save_connect: "Сохранить и подключить",
    settings_discover_btn: "Найти (LAN / Tailscale)",
    tailscale_title: "Tailscale",
    tailscale_refresh: "Обновить",
    tailscale_copy: "Копировать",
    tailscale_connected_label: "Подключён",
    tailscale_disconnected_label: "Отключён",
    tailscale_not_installed_label: "Не установлен",
    tailscale_needs_login_label: "Требуется вход",
    tailscale_action_connect: "Подключить",
    tailscale_action_install: "Установить",
    tailscale_hint_devices: "Доступ через Tailscale для удалённого сопряжения",
    settings_disconnect_btn: "Сбросить токен",
    settings_server_identity_prefix: "Сервер: ",
    settings_library_title: "Медиатека и воспроизведение",
    settings_library_placeholder: "Подключитесь для просмотра статистики медиатеки",
    settings_scan_library: "Сканировать медиатеку",
    settings_scan_running: "Сканирование...",
    settings_scan_cancel: "Отменить",
    settings_scan_cancelling: "Остановка...",
    settings_folder_title: "Папка с музыкой",
    settings_folder_indexed_label: "Индексированная папка",
    settings_folder_selected_label: "Выбранная папка",
    settings_folder_not_indexed: "Ещё не индексировалась",
    settings_folder_not_selected: "Не выбрана",
    settings_folder_browse_btn: "Выбрать папку...",
    settings_folder_apply_scan_btn: "Применить и просканировать",
    settings_folder_save_only_btn: "Сохранить путь",
    settings_folder_revert_btn: "Сбросить выбор",
    settings_folder_pending_notice: "Выбрана новая папка. Существующая медиатека, плейлисты и устройства сохраняются до подтверждения сканирования.",
    settings_folder_synced_notice: "Выбранная папка синхронизирована с индексированной медиатекой.",
    settings_folder_picker_title: "Выберите папку с музыкальной медиатекой",
    settings_language_label: "Язык интерфейса",
    settings_lang_ru: "Русский",
    settings_lang_en: "English",
    settings_theme_label: "Тема оформления",
    settings_theme_value: "Графит, светлые темы, жидкое стекло",
    settings_version_label: "Версия клиента",
    theme_section_title: "Оформление и цветовая палитра",
    appearance_mode_label: "Режим оформления",
    appearance_mode_dark: "Тёмная",
    appearance_mode_light: "Светлая",
    appearance_mode_system: "Системная",
    appearance_reduced_motion_label: "Уменьшение движения",
    appearance_motion_system: "Системная",
    appearance_motion_on: "Вкл",
    appearance_motion_off: "Выкл",
    appearance_presets_label: "Готовые темы",
    appearance_custom_palettes_label: "Пользовательские палитры",
    theme_preset_default_name: "Графит (тёмная)",
    theme_preset_default_desc: "Тёмный графит с матовым стеклом и мягким синим акцентом",
    theme_preset_soft_white_name: "Мягкий белый",
    theme_preset_soft_white_desc: "Рекомендуемая светлая тема без резкой яркости",
    theme_preset_pearl_name: "Жемчуг",
    theme_preset_pearl_desc: "Прохладные жемчужно-серые слои и мягкие тени",
    theme_preset_pure_white_name: "Чисто белая",
    theme_preset_pure_white_desc: "Контрастная белая поверхность без размытия",
    theme_preset_soft_light_name: "Мягкий свет",
    theme_preset_soft_light_desc: "Холодный светлый фон с мягкой глубиной",
    theme_preset_light_glass_name: "Светлое стекло",
    theme_preset_light_glass_desc: "Полупрозрачное холодное стекло на светлой базе",
    theme_target_accent: "Акцент",
    theme_target_bg: "Фон",
    theme_slots_label: "Цветовые слоты (21)",
    theme_hex_label: "HEX (#RRGGBB)",
    theme_hsl_label: "HSL",
    theme_reset_slot_btn: "Сбросить цвет",
    theme_save_btn: "Сохранить тему",
    theme_cancel_preview_btn: "Отменить",
    theme_reset_btn: "Сбросить тему",
    theme_preview_notice: "Предпросмотр активен (изменения не сохранены)",
    theme_palettes_label: "Сохранённые палитры",
    theme_palette_name_placeholder: "Название пользовательской палитры",
    theme_save_palette_btn: "Сохранить палитру",
    theme_rename_palette_btn: "Переименовать",
    theme_duplicate_palette_btn: "Дублировать",
    theme_contrast_label: "Контрастность (WCAG)",
    theme_contrast_preview_btn: "Предпросмотр",
    theme_contrast_apply_btn: "Применить",
    theme_contrast_keep_btn: "Оставить мои цвета",
    theme_contrast_ok: "Контраст соответствует рекомендациям WCAG AA.",
    window_minimize: "Свернуть",
    window_maximize: "Развернуть",
    window_restore: "Восстановить",
    window_close: "Закрыть",

    queue_title: "Очередь",
    queue_now_playing: "Сейчас играет",
    queue_next_up: "Далее в очереди",
    queue_clear: "Очистить",
    queue_close_label: "Закрыть очередь",
    queue_remove_label: "Удалить из очереди",
    queue_empty_title: "Очередь пуста",
    queue_empty_hint: "Включите трек или альбом, чтобы начать прослушивание.",

    player_nothing_playing: "Ничего не воспроизводится",
    player_select_hint: "Выберите трек или альбом",
    player_library_fallback: "Медиатека Harmonia",
    player_prev_label: "Предыдущий трек",
    player_play_label: "Воспроизвести",
    player_pause_label: "Пауза",
    player_next_label: "Следующий трек",
    player_shuffle_label: "Перемешать",
    player_repeat_off_label: "Повтор выключен",
    player_repeat_track_label: "Повтор трека",
    player_repeat_album_label: "Повтор альбома",
    player_stop_label: "Остановить воспроизведение",
    player_queue_label: "Показать или скрыть очередь",
    player_mute_label: "Выключить звук",
    player_unmute_label: "Включить звук",

    ctx_play_now: "Слушать сейчас",
    ctx_add_queue: "Добавить в очередь",
    ctx_add_playlist: "Добавить в плейлист...",
    ctx_view_album: "Открыть альбом",
    ctx_view_artist: "Открыть исполнителя",
    ctx_edit_metadata: "Редактировать метаданные",

    playlists_title: "Плейлисты",
    playlists_new_btn: "Новый плейлист",
    playlists_empty_title: "Плейлистов пока нет",
    playlists_empty_body: "Создайте плейлист или добавьте трек кнопкой + на любой строке.",
    playlists_all_back: "Все плейлисты",
    playlist_kicker: "ПЛЕЙЛИСТ",
    playlist_play: "Слушать",
    playlist_add_queue: "В очередь",
    playlist_rename_btn: "Переименовать",
    playlist_cover_btn: "Обложка",
    playlist_delete_btn: "Удалить",
    playlist_empty_tracks_title: "В плейлисте пока нет треков",
    playlist_empty_tracks_hint: "Нажмите + на любом треке в медиатеке, чтобы добавить его сюда.",
    playlist_unavailable_badge: "Недоступен",
    playlist_move_up: "Переместить вверх",
    playlist_move_down: "Переместить вниз",
    playlist_remove_track: "Убрать из плейлиста",
    playlist_create_title: "Создать плейлист",
    playlist_rename_title: "Переименовать плейлист",
    playlist_name_placeholder: "Название плейлиста",
    playlist_desc_placeholder: "Описание (необязательно)",
    playlist_delete_title: "Удалить плейлист?",
    playlist_delete_confirm: "Плейлист и его обложка будут удалены на всех синхронизированных устройствах. Сами аудиофайлы не затрагиваются.",
    playlist_add_popup_title: "Добавить в плейлист",
    playlist_quick_create_placeholder: "Новый плейлист...",
    playlist_quick_create_btn: "Создать и добавить",
    playlist_cover_crop_title: "Обложка плейлиста",
    playlist_choose_image_btn: "Выбрать изображение...",
    playlist_crop_pos_x: "Смещение X",
    playlist_crop_pos_y: "Смещение Y",
    playlist_crop_zoom: "Масштаб",
    playlist_crop_upload_btn: "Сохранить обложку",

    dialog_close_label: "Закрыть окно",
    dialog_connect_title: "Подключение к серверу Harmonia",
    dialog_connect_desc: "Введите адрес сервера Harmonia и токен доступа. Токены надёжно хранятся в системном хранилище ключей.",
    dialog_connect_server_url: "Адрес сервера",
    dialog_connect_api_token: "Токен API",
    dialog_connect_token_placeholder: "Оставьте пустым для сохранённого токена",
    dialog_cancel: "Отмена",
    dialog_connect_btn: "Подключить",
    dialog_rename_title: "Переименовать устройство",
    dialog_rename_placeholder: "Название устройства",
    dialog_save: "Сохранить",
    dialog_meta_title: "Редактирование метаданных трека",
    dialog_meta_track_title: "Название трека",
    dialog_meta_artists: "Исполнители (через запятую или «;»)",
    dialog_meta_artists_placeholder: "Например: Исполнитель 1, Исполнитель 2",
    dialog_meta_album: "Альбом",
    dialog_meta_year: "Год релиза",
    dialog_meta_genre: "Жанр",
    dialog_meta_save_db: "Сохранить только в библиотеке",
    dialog_meta_write_file_step: "Записать в теги файла...",
    dialog_meta_confirm_prompt: "Записать изменения напрямую в аудиофайл на сервере? Перед записью будет создана резервная копия оригинала.",
    dialog_meta_confirm_write_btn: "Подтвердить запись в файл",
    dialog_meta_saving: "Сохранение...",
    dialog_meta_back: "Назад",
};

const EN_COPY: UiCopy = UiCopy {
    app_title: "Harmonia",
    nav_home: "Home",
    nav_search: "Search",
    sidebar_subtitle: "Desktop Audio",
    sidebar_library_heading: "Your Library",
    sidebar_quick_picks: "Recently Added",
    nav_albums: "Albums",
    nav_tracks: "Tracks",
    nav_artists: "Artists",
    nav_playlists: "Playlists",
    nav_devices: "Devices",
    nav_settings: "Settings",
    nav_skia_poc: "Liquid Glass POC",
    sidebar_server_online: "Server Online",
    sidebar_server_offline: "Offline",
    sidebar_connect_prompt: "Connect to browse library",

    top_page_albums: "Albums",
    top_page_tracks: "Tracks",
    top_page_search: "Search",
    top_page_artists: "Artists",
    top_page_playlists: "Playlists",
    top_page_devices: "Devices & Pairing",
    top_page_settings: "Settings",
    top_back_to_albums: "Back",
    top_search_placeholder: "Search tracks, albums, artists...",
    top_refresh_library: "Refresh library",
    top_connect: "Connect",

    home_title: "Home",
    home_recent_played: "Recently Played",
    home_quick_access: "Quick Access",
    home_recent_albums: "Recently Added Albums",
    home_artists_title: "Artists",
    home_open_albums: "Browse Albums",
    home_open_tracks: "All Tracks",
    home_empty_title: "Connect your Harmonia library",
    home_empty_body: "Connect to your Harmonia server to browse albums, artists, tracks, and stream audio.",

    search_title: "Search",
    search_subtitle_idle: "Search tracks, albums, and artists across your Harmonia library.",
    search_top_result: "Top Result",
    search_type_artist: "Artist",
    search_type_album: "Album",
    search_type_track: "Track",
    search_songs_title: "Songs",
    search_albums_title: "Albums",
    search_artists_title: "Artists",
    search_browse_hint: "Browse Library",

    input_default_placeholder: "Search...",
    unknown_artist: "Unknown Artist",
    connect_to_server_cta: "Connect to Server",
    lite_empty_library_title: "Your local library is empty",
    lite_empty_library_body: "Select a music folder in Settings to scan and play your local audio files.",
    lite_select_folder_cta: "Select Music Folder",
    lite_library_subtitle: "Select a music folder to index your local audio files.",

    albums_title: "Albums",
    albums_sort_label: "Sort:",
    albums_sort_year: "Release Year",
    albums_sort_artist: "Artist",
    albums_sort_title: "Title",
    albums_sort_year_by_artist: "Year by Artist",
    albums_dir_asc: "↑ Ascending",
    albums_dir_desc: "↓ Descending",
    albums_group_toggle: "Grouped",
    albums_unknown_year: "Unknown Year",
    albums_various_artists: "Various Artists",
    albums_empty_connected_title: "Your album library is empty",
    albums_empty_disconnected_title: "Not Connected to Server",
    albums_empty_connected_body: "Run a library scan from Settings or add audio files to your server.",
    albums_empty_disconnected_body: "Connect to your Harmonia server to browse albums, artwork, and stream audio.",
    albums_all_back: "All Albums",
    album_kicker: "Album",
    album_play: "Play Album",
    album_play_short: "Play",
    album_add_queue: "Add to Queue",
    track_queue_label: "Add to Queue",
    track_add_playlist_label: "Add to Playlist",
    track_actions_label: "Track actions",

    tracks_title: "Tracks",
    tracks_search_title: "Search Results",
    tracks_empty_search_title: "No matching tracks",
    tracks_empty_library_title: "No tracks in library",
    tracks_empty_disconnected_title: "Not Connected to Server",
    tracks_empty_connected_body: "Try another search query or scan your music directory.",
    tracks_empty_disconnected_body: "Connect to your Harmonia server to search and play tracks.",
    tracks_col_index: "#",
    tracks_col_title: "Title",
    tracks_col_album: "Album",
    tracks_col_format: "Format",
    tracks_col_time: "Time",
    tracks_empty_album_fallback: "-",

    artists_title: "Artists",
    artists_empty_connected_title: "No artists indexed yet",
    artists_empty_disconnected_title: "Not Connected to Server",
    artists_all_back: "All Artists",
    artist_kicker: "Artist",
    artist_play_all: "Play",
    artist_add_queue: "Add to Queue",
    artist_albums_section: "Discography",
    artist_tracks_section: "Songs",
    artist_empty_tracks: "No indexed tracks for this artist yet.",

    devices_title: "Devices & Pairing",
    devices_subtitle_desc: "Pair devices via LAN discovery, manual URL, or optional QR with E2EE delivery (Pairing v3).",
    devices_pair_title: "Pair a Device",
    devices_pair_desc: "Optional one-time QR session",
    devices_regenerate_qr: "Regenerate QR",
    devices_start_pairing: "Start Pairing",
    devices_qr_connected_hint: "Click Start Pairing to create a short-lived QR session.",
    devices_qr_disconnected_hint: "Connect to server first to start pairing.",
    devices_pending_title: "Pending Requests",
    devices_approve_label: "Approve pairing request",
    devices_reject_label: "Reject pairing request",
    devices_pairing_url_label: "Advertised Server URL for QR (LAN / Tailscale)",
    devices_pairing_url_placeholder: "Example: http://100.64.0.10:8083",
    devices_capability_title: "Delivery Capability (One-Time)",
    devices_capability_hint: "Temporary one-time authorization value. Enter this 64-character hex value into the Android pairing flow.",
    devices_capability_copy: "Copy Key",
    devices_capability_copied: "Copied",
    devices_capability_dismiss: "Dismiss",
    devices_capability_device_prefix: "Device: ",
    devices_authorized_title: "Authorized Devices",
    devices_refresh: "Refresh",
    devices_empty_title: "No paired devices yet",
    devices_last_seen_prefix: " · Last seen: ",
    devices_rename: "Rename",
    devices_revoke_label: "Revoke device",
    devices_status_active: "Active",
    devices_status_revoked: "Revoked",
    devices_delete_revoked_label: "Delete revoked device",
    devices_delete_all_revoked: "Delete all revoked",
    devices_delete_confirm_title: "Delete Revoked Device?",
    devices_delete_confirm_body: "This revoked device will be permanently deleted from the server.",
    devices_delete_all_confirm_title: "Delete All Revoked Devices?",
    devices_delete_all_confirm_body: "All revoked devices will be permanently deleted from the server. Active devices will remain.",
    devices_delete_btn: "Delete",

    settings_title: "Settings",
    settings_subtitle: "Configure your Harmonia server endpoint, credentials, language, and library synchronization.",
    settings_conn_title: "Server Connection",
    settings_server_url_label: "Server URL",
    settings_api_token_label: "API Token (saved to OS Keyring)",
    settings_api_token_placeholder: "Enter Bearer token or leave blank to use stored keyring token",
    settings_status_prefix: "Status: ",
    settings_status_ready: "Ready",
    settings_reconnect: "Reconnect",
    settings_save_connect: "Save & Connect",
    settings_discover_btn: "Discover (LAN / Tailscale)",
    tailscale_title: "Tailscale",
    tailscale_refresh: "Refresh",
    tailscale_copy: "Copy",
    tailscale_connected_label: "Connected",
    tailscale_disconnected_label: "Disconnected",
    tailscale_not_installed_label: "Not installed",
    tailscale_needs_login_label: "Sign in required",
    tailscale_action_connect: "Connect",
    tailscale_action_install: "Install",
    tailscale_hint_devices: "Tailscale address for remote pairing",
    settings_disconnect_btn: "Clear Token",
    settings_server_identity_prefix: "Server: ",
    settings_library_title: "Library & Playback",
    settings_library_placeholder: "Connect to inspect library statistics",
    settings_scan_library: "Scan Library",
    settings_scan_running: "Scanning...",
    settings_scan_cancel: "Cancel Scan",
    settings_scan_cancelling: "Stopping...",
    settings_folder_title: "Music Library Folder",
    settings_folder_indexed_label: "Indexed Folder",
    settings_folder_selected_label: "Selected Folder",
    settings_folder_not_indexed: "Not indexed yet",
    settings_folder_not_selected: "Not selected",
    settings_folder_browse_btn: "Choose Folder...",
    settings_folder_apply_scan_btn: "Apply & Rescan",
    settings_folder_save_only_btn: "Save Path Only",
    settings_folder_revert_btn: "Revert",
    settings_folder_pending_notice: "A new folder is selected. Existing catalog, playlists, and devices stay untouched until rescan is confirmed.",
    settings_folder_synced_notice: "Selected folder matches the indexed server library.",
    settings_folder_picker_title: "Choose Music Library Folder",
    settings_language_label: "Interface Language",
    settings_lang_ru: "Русский",
    settings_lang_en: "English",
    settings_theme_label: "Visual Theme",
    settings_theme_value: "Graphite, Pure White, Soft Light & Glass",
    settings_version_label: "Client Version",
    theme_section_title: "Appearance & Color Palette",
    appearance_mode_label: "Appearance",
    appearance_mode_dark: "Dark",
    appearance_mode_light: "Light",
    appearance_mode_system: "System",
    appearance_reduced_motion_label: "Reduce Motion",
    appearance_motion_system: "System",
    appearance_motion_on: "On",
    appearance_motion_off: "Off",
    appearance_presets_label: "Theme Presets",
    appearance_custom_palettes_label: "Custom Palettes",
    theme_preset_default_name: "Graphite Dark",
    theme_preset_default_desc: "Near-black graphite glass with matte Soft Blue",
    theme_preset_soft_white_name: "Soft White",
    theme_preset_soft_white_desc: "Recommended soft neutral light theme",
    theme_preset_pearl_name: "Pearl",
    theme_preset_pearl_desc: "Cool pearl-gray layered surfaces",
    theme_preset_pure_white_name: "Pure White",
    theme_preset_pure_white_desc: "Crisp high-clarity white without heavy blur",
    theme_preset_soft_light_name: "Soft Light",
    theme_preset_soft_light_desc: "Cool neutral light surface with gentle frost",
    theme_preset_light_glass_name: "Light Glass",
    theme_preset_light_glass_desc: "Translucent cool light glass with specular rim",
    theme_target_accent: "Accent",
    theme_target_bg: "Background",
    theme_slots_label: "Color Slots (21)",
    theme_hex_label: "HEX (#RRGGBB)",
    theme_hsl_label: "HSL",
    theme_reset_slot_btn: "Reset Color",
    theme_save_btn: "Save Theme",
    theme_cancel_preview_btn: "Cancel",
    theme_reset_btn: "Reset Theme",
    theme_preview_notice: "Live preview active (not saved yet)",
    theme_palettes_label: "Saved Palettes",
    theme_palette_name_placeholder: "Custom palette name",
    theme_save_palette_btn: "Save Palette",
    theme_rename_palette_btn: "Rename",
    theme_duplicate_palette_btn: "Duplicate",
    theme_contrast_label: "Contrast (WCAG)",
    theme_contrast_preview_btn: "Preview Suggestion",
    theme_contrast_apply_btn: "Apply Suggestion",
    theme_contrast_keep_btn: "Keep My Colors",
    theme_contrast_ok: "Contrast meets WCAG AA guidelines.",
    window_minimize: "Minimize",
    window_maximize: "Maximize",
    window_restore: "Restore",
    window_close: "Close",

    queue_title: "Queue",
    queue_now_playing: "Now Playing",
    queue_next_up: "Next in Queue",
    queue_clear: "Clear",
    queue_close_label: "Close queue",
    queue_remove_label: "Remove from queue",
    queue_empty_title: "Queue is empty",
    queue_empty_hint: "Click play on a track or album to start listening.",

    player_nothing_playing: "Nothing Playing",
    player_select_hint: "Select a track or album",
    player_library_fallback: "Harmonia Library",
    player_prev_label: "Previous track",
    player_play_label: "Play",
    player_pause_label: "Pause",
    player_next_label: "Next track",
    player_shuffle_label: "Shuffle",
    player_repeat_off_label: "Repeat off",
    player_repeat_track_label: "Repeat track",
    player_repeat_album_label: "Repeat album",
    player_stop_label: "Stop playback",
    player_queue_label: "Toggle queue",
    player_mute_label: "Mute",
    player_unmute_label: "Unmute",

    ctx_play_now: "Play Now",
    ctx_add_queue: "Add to Queue",
    ctx_add_playlist: "Add to Playlist...",
    ctx_view_album: "View Album",
    ctx_view_artist: "Go to Artist",
    ctx_edit_metadata: "Edit Metadata",

    playlists_title: "Playlists",
    playlists_new_btn: "New Playlist",
    playlists_empty_title: "No playlists yet",
    playlists_empty_body: "Create a playlist or press + on any track to add it to a collection.",
    playlists_all_back: "All Playlists",
    playlist_kicker: "PLAYLIST",
    playlist_play: "Play",
    playlist_add_queue: "Add to Queue",
    playlist_rename_btn: "Rename",
    playlist_cover_btn: "Cover Art",
    playlist_delete_btn: "Delete",
    playlist_empty_tracks_title: "This playlist has no tracks",
    playlist_empty_tracks_hint: "Use + on any track in your library to add songs here.",
    playlist_unavailable_badge: "Unavailable",
    playlist_move_up: "Move up",
    playlist_move_down: "Move down",
    playlist_remove_track: "Remove from playlist",
    playlist_create_title: "Create Playlist",
    playlist_rename_title: "Rename Playlist",
    playlist_name_placeholder: "Playlist name",
    playlist_desc_placeholder: "Description (optional)",
    playlist_delete_title: "Delete Playlist?",
    playlist_delete_confirm: "This playlist and its uploaded cover art will be removed across all synchronized devices. Audio files remain untouched.",
    playlist_add_popup_title: "Add to Playlist",
    playlist_quick_create_placeholder: "New playlist name...",
    playlist_quick_create_btn: "Create & Add",
    playlist_cover_crop_title: "Playlist Cover Art",
    playlist_choose_image_btn: "Choose Image...",
    playlist_crop_pos_x: "Horizontal Offset",
    playlist_crop_pos_y: "Vertical Offset",
    playlist_crop_zoom: "Crop Scale",
    playlist_crop_upload_btn: "Save Cover",

    dialog_close_label: "Close dialog",
    dialog_connect_title: "Connect to Harmonia Server",
    dialog_connect_desc: "Enter your Harmonia server address and authentication token. Tokens are stored securely in your OS keyring.",
    dialog_connect_server_url: "Server URL",
    dialog_connect_api_token: "API Token",
    dialog_connect_token_placeholder: "Leave blank to use saved keyring token",
    dialog_cancel: "Cancel",
    dialog_connect_btn: "Connect",
    dialog_rename_title: "Rename Device",
    dialog_rename_placeholder: "Device name",
    dialog_save: "Save",
    dialog_meta_title: "Edit Track Metadata",
    dialog_meta_track_title: "Track Title",
    dialog_meta_artists: "Artists (comma or semicolon separated)",
    dialog_meta_artists_placeholder: "Example: Artist One, Artist Two",
    dialog_meta_album: "Album",
    dialog_meta_year: "Release Year",
    dialog_meta_genre: "Genre",
    dialog_meta_save_db: "Save in Library Only",
    dialog_meta_write_file_step: "Write to File Tags...",
    dialog_meta_confirm_prompt: "Write these edits into the source audio file on the server? A backup copy of the original file will be created before modifying it.",
    dialog_meta_confirm_write_btn: "Confirm Write to File",
    dialog_meta_saving: "Saving...",
    dialog_meta_back: "Back",
};

pub fn ui_copy(locale: Locale) -> &'static UiCopy {
    match locale {
        Locale::Ru => &RU_COPY,
        Locale::En => &EN_COPY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn russian_pluralization_forms_are_exact() {
        // Tracks
        assert_eq!(format_tracks_count(Locale::Ru, 0), "0 треков");
        assert_eq!(format_tracks_count(Locale::Ru, 1), "1 трек");
        assert_eq!(format_tracks_count(Locale::Ru, 2), "2 трека");
        assert_eq!(format_tracks_count(Locale::Ru, 4), "4 трека");
        assert_eq!(format_tracks_count(Locale::Ru, 5), "5 треков");
        assert_eq!(format_tracks_count(Locale::Ru, 11), "11 треков");
        assert_eq!(format_tracks_count(Locale::Ru, 12), "12 треков");
        assert_eq!(format_tracks_count(Locale::Ru, 14), "14 треков");
        assert_eq!(format_tracks_count(Locale::Ru, 21), "21 трек");
        assert_eq!(format_tracks_count(Locale::Ru, 22), "22 трека");
        assert_eq!(format_tracks_count(Locale::Ru, 25), "25 треков");
        assert_eq!(format_tracks_count(Locale::Ru, 101), "101 трек");
        assert_eq!(format_tracks_count(Locale::Ru, 111), "111 треков");

        // Albums
        assert_eq!(format_albums_count(Locale::Ru, 1), "1 альбом");
        assert_eq!(format_albums_count(Locale::Ru, 2), "2 альбома");
        assert_eq!(format_albums_count(Locale::Ru, 5), "5 альбомов");
        assert_eq!(format_albums_count(Locale::Ru, 11), "11 альбомов");
        assert_eq!(format_albums_count(Locale::Ru, 21), "21 альбом");

        // Artists
        assert_eq!(format_artists_count(Locale::Ru, 1), "1 исполнитель");
        assert_eq!(format_artists_count(Locale::Ru, 2), "2 исполнителя");
        assert_eq!(format_artists_count(Locale::Ru, 5), "5 исполнителей");
        assert_eq!(format_artists_count(Locale::Ru, 12), "12 исполнителей");
        assert_eq!(format_artists_count(Locale::Ru, 24), "24 исполнителя");

        // Library summary composite
        let sum = format_library_summary(
            Locale::Ru,
            LibraryCounts {
                albums: 1,
                tracks: 1,
                artists: 2,
                include_artists: true,
            },
        );
        assert_eq!(sum, "1 альбом · 1 трек · 2 исполнителя");
    }

    #[test]
    fn default_locale_is_ru_and_preferences_persist() {
        let dir = std::env::temp_dir().join(format!(
            "harmonia_i18n_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let prefs = dir.join("preferences.json");

        // Missing file -> defaults cleanly to Russian
        assert_eq!(load_persisted_locale(Some(&prefs)), Locale::Ru);

        // Save English -> reload gives English
        save_persisted_locale(&prefs, Locale::En).unwrap();
        assert_eq!(load_persisted_locale(Some(&prefs)), Locale::En);

        // Save Russian -> reload gives Russian
        save_persisted_locale(&prefs, Locale::Ru).unwrap();
        assert_eq!(load_persisted_locale(Some(&prefs)), Locale::Ru);

        // Save recent track IDs without clobbering locale
        save_recent_track_ids(&prefs, &["t1".into(), "t2".into()]).unwrap();
        assert_eq!(load_persisted_locale(Some(&prefs)), Locale::Ru);
        assert_eq!(load_recent_track_ids(Some(&prefs)), vec!["t1", "t2"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn playback_prefs_roundtrip_preserves_other_keys() {
        use super::super::RepeatMode;
        let dir = std::env::temp_dir().join(format!(
            "harmonia_playback_prefs_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let prefs = dir.join("preferences.json");

        assert_eq!(load_playback_prefs(Some(&prefs)), (false, RepeatMode::Off));

        save_persisted_locale(&prefs, Locale::En).unwrap();
        save_playback_prefs(&prefs, true, RepeatMode::Album).unwrap();
        assert_eq!(load_playback_prefs(Some(&prefs)), (true, RepeatMode::Album));
        assert_eq!(load_persisted_locale(Some(&prefs)), Locale::En);

        save_playback_prefs(&prefs, false, RepeatMode::Track).unwrap();
        assert_eq!(
            load_playback_prefs(Some(&prefs)),
            (false, RepeatMode::Track)
        );
        assert_eq!(load_persisted_locale(Some(&prefs)), Locale::En);

        // Concurrent writers must never corrupt JSON or clobber unrelated preference keys.
        std::thread::scope(|scope| {
            let p1 = prefs.clone();
            let p2 = prefs.clone();
            let p3 = prefs.clone();
            scope.spawn(move || {
                save_persisted_locale(&p1, Locale::Ru).unwrap();
            });
            scope.spawn(move || {
                save_recent_track_ids(&p2, &["t-1".into(), "t-2".into()]).unwrap();
            });
            scope.spawn(move || {
                save_playback_prefs(&p3, true, RepeatMode::Album).unwrap();
            });
        });
        assert_eq!(load_playback_prefs(Some(&prefs)), (true, RepeatMode::Album));
        assert_eq!(load_persisted_locale(Some(&prefs)), Locale::Ru);
        assert_eq!(
            load_recent_track_ids(Some(&prefs)),
            vec!["t-1".to_string(), "t-2".to_string()]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn english_pluralization_is_exact() {
        assert_eq!(format_albums_count(Locale::En, 1), "1 album");
        assert_eq!(format_albums_count(Locale::En, 2), "2 albums");
        assert_eq!(format_tracks_count(Locale::En, 1), "1 track");
        assert_eq!(format_tracks_count(Locale::En, 3), "3 tracks");
        assert_eq!(format_artists_count(Locale::En, 1), "1 artist");
        assert_eq!(format_artists_count(Locale::En, 2), "2 artists");
    }
}
