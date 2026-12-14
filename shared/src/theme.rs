//! Shared theme customization, color validation (HEX / RGB / HSV), contrast safety,
//! appearance modes, material styles, and palette token derivation for Desktop and Android.

use serde::{Deserialize, Serialize};

use crate::motion::resolve_reduced_motion;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub const fn to_rgba_u32(self, alpha: u8) -> u32 {
        ((alpha as u32) << 24) | ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }
}

/// Polarity of a theme preset or custom configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeTone {
    #[default]
    Dark,
    Light,
}

impl ThemeTone {
    pub const fn is_light(self) -> bool {
        matches!(self, Self::Light)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("light") {
            Self::Light
        } else {
            Self::Dark
        }
    }
}

/// User-selected appearance mode (defaults to `Dark` for full backwards compatibility).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceMode {
    #[default]
    Dark,
    Light,
    System,
}

impl AppearanceMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "system" | "auto" => Self::System,
            _ => Self::Dark,
        }
    }
}

/// Surface material style controlling translucency, hairline strength, and backdrop blur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMaterial {
    #[default]
    Glass,
    Crisp,
    Soft,
}

impl ThemeMaterial {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Glass => "glass",
            Self::Crisp => "crisp",
            Self::Soft => "soft",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "crisp" => Self::Crisp,
            "soft" => Self::Soft,
            _ => Self::Glass,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomThemeConfig {
    pub id: String,
    pub name: String,
    pub accent: RgbColor,
    pub background: RgbColor,
    #[serde(default)]
    pub tone: ThemeTone,
    #[serde(default)]
    pub material: ThemeMaterial,
}

impl Default for CustomThemeConfig {
    fn default() -> Self {
        default_harmonia_theme()
    }
}

/// Default dark Harmonia theme: near-black graphite with restrained Soft Blue accent.
pub fn default_harmonia_theme() -> CustomThemeConfig {
    CustomThemeConfig {
        id: "default".to_string(),
        name: "Graphite Dark".to_string(),
        accent: RgbColor::new(0x78, 0xBF, 0xE8),
        background: RgbColor::new(0x07, 0x09, 0x0C),
        tone: ThemeTone::Dark,
        material: ThemeMaterial::Glass,
    }
}

/// Default light Harmonia theme: Pure White Crisp with deep slate-navy accent.
pub fn default_light_theme() -> CustomThemeConfig {
    CustomThemeConfig {
        id: "pure_white".to_string(),
        name: "Pure White".to_string(),
        accent: RgbColor::new(0x18, 0x22, 0x30),
        background: RgbColor::new(0xFF, 0xFF, 0xFF),
        tone: ThemeTone::Light,
        material: ThemeMaterial::Crisp,
    }
}

pub fn builtin_theme_presets() -> Vec<CustomThemeConfig> {
    vec![
        default_harmonia_theme(),
        default_light_theme(),
        CustomThemeConfig {
            id: "soft_light".to_string(),
            name: "Soft Light".to_string(),
            accent: RgbColor::new(0x22, 0x2B, 0x38),
            background: RgbColor::new(0xF7, 0xF8, 0xFA),
            tone: ThemeTone::Light,
            material: ThemeMaterial::Soft,
        },
        CustomThemeConfig {
            id: "light_glass".to_string(),
            name: "Light Glass".to_string(),
            accent: RgbColor::new(0x1C, 0x26, 0x36),
            background: RgbColor::new(0xF2, 0xF4, 0xF8),
            tone: ThemeTone::Light,
            material: ThemeMaterial::Glass,
        },
        // Legacy dark presets preserved for backwards compatibility
        CustomThemeConfig {
            id: "midnight_slate".to_string(),
            name: "Midnight Slate".to_string(),
            accent: RgbColor::new(0x6C, 0xAE, 0xE0),
            background: RgbColor::new(0x0A, 0x0D, 0x12),
            tone: ThemeTone::Dark,
            material: ThemeMaterial::Glass,
        },
        CustomThemeConfig {
            id: "obsidian_steel".to_string(),
            name: "Obsidian Steel".to_string(),
            accent: RgbColor::new(0x8E, 0xC5, 0xE8),
            background: RgbColor::new(0x07, 0x09, 0x0B),
            tone: ThemeTone::Dark,
            material: ThemeMaterial::Glass,
        },
    ]
}

fn default_dark_preset_id() -> String {
    "default".to_string()
}

fn default_light_preset_id() -> String {
    "pure_white".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePreferences {
    #[serde(default)]
    pub active: CustomThemeConfig,
    #[serde(default)]
    pub saved_palettes: Vec<CustomThemeConfig>,
    #[serde(default)]
    pub appearance_mode: AppearanceMode,
    #[serde(default = "default_dark_preset_id")]
    pub preferred_dark_preset_id: String,
    #[serde(default = "default_light_preset_id")]
    pub preferred_light_preset_id: String,
    #[serde(default)]
    pub reduced_motion_override: Option<bool>,
}

impl Default for ThemePreferences {
    fn default() -> Self {
        Self {
            active: default_harmonia_theme(),
            saved_palettes: Vec::new(),
            appearance_mode: AppearanceMode::Dark,
            preferred_dark_preset_id: default_dark_preset_id(),
            preferred_light_preset_id: default_light_preset_id(),
            reduced_motion_override: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeValidationError {
    InvalidHex,
    InvalidRgbChannel,
    BackgroundTooBright,
    InsufficientContrast,
}

impl std::fmt::Display for ThemeValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidHex => write!(f, "Expected 6-digit hex color (#RRGGBB)"),
            Self::InvalidRgbChannel => write!(f, "RGB channels must be integers between 0 and 255"),
            Self::BackgroundTooBright => {
                write!(f, "Background must remain dark to preserve readability")
            }
            Self::InsufficientContrast => {
                write!(f, "Selected color does not provide sufficient contrast")
            }
        }
    }
}

impl std::error::Error for ThemeValidationError {}

/// Parses `#RRGGBB` or `RRGGBB` safely. Rejects empty, short, alpha-suffixed, or non-hex inputs.
pub fn parse_hex_color(raw: &str) -> Result<RgbColor, ThemeValidationError> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ThemeValidationError::InvalidHex);
    }
    let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| ThemeValidationError::InvalidHex)?;
    let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| ThemeValidationError::InvalidHex)?;
    let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| ThemeValidationError::InvalidHex)?;
    Ok(RgbColor::new(r, g, b))
}

/// Parses trimmed R/G/B strings `[0..=255]` strictly.
pub fn parse_rgb_channels(r_raw: &str, g_raw: &str, b_raw: &str) -> Result<RgbColor, ThemeValidationError> {
    fn parse_u8(s: &str) -> Result<u8, ThemeValidationError> {
        let t = s.trim();
        if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit()) {
            return Err(ThemeValidationError::InvalidRgbChannel);
        }
        let val: i32 = t.parse().map_err(|_| ThemeValidationError::InvalidRgbChannel)?;
        if !(0..=255).contains(&val) {
            return Err(ThemeValidationError::InvalidRgbChannel);
        }
        Ok(val as u8)
    }
    Ok(RgbColor::new(
        parse_u8(r_raw)?,
        parse_u8(g_raw)?,
        parse_u8(b_raw)?,
    ))
}

pub fn rgb_to_hsv(c: RgbColor) -> (f32, f32, f32) {
    let r = c.r as f32 / 255.0;
    let g = c.g as f32 / 255.0;
    let b = c.b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let s = if max <= 1e-6 { 0.0 } else { delta / max };
    (h.clamp(0.0, 360.0), s.clamp(0.0, 1.0), max.clamp(0.0, 1.0))
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> RgbColor {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    RgbColor::new(
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn srgb_to_linear(channel: u8) -> f32 {
    let c = channel as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(c: RgbColor) -> f32 {
    0.2126 * srgb_to_linear(c.r) + 0.7152 * srgb_to_linear(c.g) + 0.0722 * srgb_to_linear(c.b)
}

pub fn contrast_ratio(a: RgbColor, b: RgbColor) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

pub fn validate_theme_config(cfg: &CustomThemeConfig) -> Result<(), ThemeValidationError> {
    match cfg.tone {
        ThemeTone::Dark => {
            // Keep background dark graphite/black (luminance <= 0.07 keeps WCAG AAA for #F2F6F8 text).
            if relative_luminance(cfg.background) > 0.07 {
                return Err(ThemeValidationError::BackgroundTooBright);
            }
            if contrast_ratio(RgbColor::new(0xF2, 0xF6, 0xF8), cfg.background) < 7.0 {
                return Err(ThemeValidationError::InsufficientContrast);
            }
            let bright_check = mix_rgb(cfg.accent, RgbColor::new(255, 255, 255), 0.18);
            if contrast_ratio(bright_check, cfg.background) < 3.0 {
                return Err(ThemeValidationError::InsufficientContrast);
            }
        }
        ThemeTone::Light => {
            // Keep light background bright & legible (luminance >= 0.72) with strong #111418 ink contrast.
            if relative_luminance(cfg.background) < 0.72 {
                return Err(ThemeValidationError::InsufficientContrast);
            }
            if contrast_ratio(RgbColor::new(0x11, 0x14, 0x18), cfg.background) < 7.0 {
                return Err(ThemeValidationError::InsufficientContrast);
            }
            if contrast_ratio(cfg.accent, cfg.background) < 4.5 {
                return Err(ThemeValidationError::InsufficientContrast);
            }
        }
    }
    Ok(())
}

pub fn mix_rgb(a: RgbColor, b: RgbColor, t: f32) -> RgbColor {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    RgbColor::new(
        (a.r as f32 * inv + b.r as f32 * t).round().clamp(0.0, 255.0) as u8,
        (a.g as f32 * inv + b.g as f32 * t).round().clamp(0.0, 255.0) as u8,
        (a.b as f32 * inv + b.b as f32 * t).round().clamp(0.0, 255.0) as u8,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedThemeTokens {
    pub is_light: bool,
    pub material: ThemeMaterial,

    pub bg_main: RgbColor,
    pub bg_sidebar: RgbColor,
    pub bg_secondary: RgbColor,
    pub bg_stage: RgbColor,

    pub surface_card: RgbColor,
    pub surface_secondary: RgbColor,
    pub surface_elevated: RgbColor,
    pub surface_hover: RgbColor,

    pub border_subtle: RgbColor,
    pub border_standard: RgbColor,
    pub border_elevated: RgbColor,
    pub border_highlight: RgbColor,
    pub divider: RgbColor,

    pub border_base: RgbColor,
    pub border_alpha_subtle: u8,
    pub border_alpha_standard: u8,
    pub border_alpha_elevated: u8,
    pub border_alpha_highlight: u8,

    pub accent_primary: RgbColor,
    pub accent_bright: RgbColor,
    pub accent_deep: RgbColor,
    pub accent_subtle_alpha: u8,
    pub accent_hover_alpha: u8,
    pub accent_border_alpha: u8,

    pub text_primary: RgbColor,
    pub text_secondary: RgbColor,
    pub text_muted: RgbColor,
    pub text_disabled: RgbColor,
    pub text_on_accent: RgbColor,

    pub icon_primary: RgbColor,
    pub icon_secondary: RgbColor,

    pub player_background: RgbColor,
    pub player_controls: RgbColor,
    pub selection_background: RgbColor,

    pub status_error: RgbColor,
    pub status_warning: RgbColor,
    pub status_success: RgbColor,

    pub rim_color: RgbColor,
    pub rim_alpha_top: u8,
    pub rim_alpha_modal: u8,
    pub rim_alpha_tail: u8,

    pub sheen_color: RgbColor,
    pub sheen_alpha_card: u8,
    pub sheen_alpha_floating: u8,

    pub shadow_color: RgbColor,
    pub shadow_alpha_card: u8,
    pub shadow_alpha_floating: u8,
    pub shadow_alpha_modal: u8,

    pub scrim_color: RgbColor,
    pub scrim_alpha: u8,

    pub glass_surface_alpha: u8,
    pub glass_floating_alpha: u8,
    pub glass_modal_alpha: u8,

    pub enable_blur: bool,
}

/// Derives all cohesive light/dark surface, ink, border, overlay, and accent UI tokens
/// from a `CustomThemeConfig`.
pub fn derive_theme_tokens(cfg: &CustomThemeConfig) -> DerivedThemeTokens {
    if cfg.tone.is_light() {
        derive_light_tokens(cfg)
    } else {
        derive_dark_tokens(cfg)
    }
}

fn derive_dark_tokens(cfg: &CustomThemeConfig) -> DerivedThemeTokens {
    let base = if relative_luminance(cfg.background) <= 0.07 {
        cfg.background
    } else {
        default_harmonia_theme().background
    };
    let surface_lift = RgbColor::new(0x1C, 0x26, 0x30);
    let white = RgbColor::new(0xFF, 0xFF, 0xFF);
    let black = RgbColor::new(0x00, 0x00, 0x00);

    let bg_main = base;
    let bg_sidebar = mix_rgb(base, surface_lift, 0.22);
    let bg_secondary = bg_sidebar;
    let bg_stage = mix_rgb(base, surface_lift, 0.42);
    let surface_secondary = mix_rgb(base, surface_lift, 0.34);
    let surface_card = mix_rgb(base, surface_lift, 0.56);
    let surface_elevated = mix_rgb(base, surface_lift, 0.72);
    let surface_hover = mix_rgb(base, RgbColor::new(0x2A, 0x36, 0x42), 0.78);

    let (
        border_alpha_subtle,
        border_alpha_standard,
        border_alpha_elevated,
        border_alpha_highlight,
        rim_alpha_top,
        rim_alpha_modal,
        rim_alpha_tail,
        sheen_alpha_card,
        sheen_alpha_floating,
        glass_surface_alpha,
        glass_floating_alpha,
        glass_modal_alpha,
        enable_blur,
    ) = match cfg.material {
        ThemeMaterial::Glass => (
            0x0C, 0x14, 0x1E, 0x2C, 0x2E, 0x3C, 0x09, 0x0B, 0x12, 0x99, 0xB5, 0xD6, true,
        ),
        ThemeMaterial::Crisp => (
            0x10, 0x1A, 0x24, 0x32, 0x18, 0x24, 0x06, 0x00, 0x00, 0xFA, 0xFC, 0xFE, false,
        ),
        ThemeMaterial::Soft => (
            0x0A, 0x10, 0x18, 0x22, 0x1C, 0x28, 0x07, 0x06, 0x0A, 0xEB, 0xF2, 0xF7, true,
        ),
    };

    let border_subtle = mix_rgb(bg_stage, white, 0.06);
    let border_standard = mix_rgb(surface_card, white, 0.12);
    let border_elevated = mix_rgb(surface_elevated, white, 0.16);
    let border_highlight = mix_rgb(surface_elevated, white, 0.24);
    let divider = mix_rgb(bg_stage, white, 0.08);

    // Keep text-bearing accent bright enough on dark graphite (>= 4.5:1 for accent_bright)
    let mut accent_primary = cfg.accent;
    if contrast_ratio(accent_primary, surface_elevated) < 3.6 {
        accent_primary = mix_rgb(accent_primary, white, 0.28);
    }
    let mut accent_bright = mix_rgb(accent_primary, white, 0.22);
    for _ in 0..4 {
        if contrast_ratio(accent_bright, surface_elevated) >= 4.5 {
            break;
        }
        accent_bright = mix_rgb(accent_bright, white, 0.22);
    }
    let accent_deep = mix_rgb(accent_primary, black, 0.28);

    let dark_ink = RgbColor::new(0x07, 0x10, 0x18);
    let light_ink = RgbColor::new(0xF2, 0xF6, 0xF8);
    let text_on_accent =
        if contrast_ratio(dark_ink, accent_primary) >= contrast_ratio(light_ink, accent_primary) {
            dark_ink
        } else {
            light_ink
        };

    let text_primary = RgbColor::new(0xF2, 0xF6, 0xF8);
    let text_secondary = RgbColor::new(0xB0, 0xBA, 0xC5);
    let text_muted = RgbColor::new(0x8F, 0x9A, 0xA6);
    let text_disabled = RgbColor::new(0x5B, 0x66, 0x72);

    DerivedThemeTokens {
        is_light: false,
        material: cfg.material,
        bg_main,
        bg_sidebar,
        bg_secondary,
        bg_stage,
        surface_card,
        surface_secondary,
        surface_elevated,
        surface_hover,
        border_subtle,
        border_standard,
        border_elevated,
        border_highlight,
        divider,
        border_base: white,
        border_alpha_subtle,
        border_alpha_standard,
        border_alpha_elevated,
        border_alpha_highlight,
        accent_primary,
        accent_bright,
        accent_deep,
        accent_subtle_alpha: 0x18,
        accent_hover_alpha: 0x26,
        accent_border_alpha: 0x52,
        text_primary,
        text_secondary,
        text_muted,
        text_disabled,
        text_on_accent,
        icon_primary: text_primary,
        icon_secondary: text_secondary,
        player_background: bg_sidebar,
        player_controls: text_primary,
        selection_background: mix_rgb(surface_card, accent_primary, 0.16),
        status_error: RgbColor::new(0xE0, 0x7A, 0x7A),
        status_warning: RgbColor::new(0xD6, 0xA4, 0x56),
        status_success: RgbColor::new(0x78, 0xBF, 0xE8),
        rim_color: white,
        rim_alpha_top,
        rim_alpha_modal,
        rim_alpha_tail,
        sheen_color: white,
        sheen_alpha_card,
        sheen_alpha_floating,
        shadow_color: black,
        shadow_alpha_card: 0x4A,
        shadow_alpha_floating: 0x74,
        shadow_alpha_modal: 0x8E,
        scrim_color: RgbColor::new(0x04, 0x06, 0x09),
        scrim_alpha: 0x7A,
        glass_surface_alpha,
        glass_floating_alpha,
        glass_modal_alpha,
        enable_blur,
    }
}

fn derive_light_tokens(cfg: &CustomThemeConfig) -> DerivedThemeTokens {
    let base = if relative_luminance(cfg.background) >= 0.72 {
        cfg.background
    } else {
        default_light_theme().background
    };
    let white = RgbColor::new(0xFF, 0xFF, 0xFF);
    let black = RgbColor::new(0x00, 0x00, 0x00);
    let slate_shadow = RgbColor::new(0x0F, 0x17, 0x22);
    let border_base = RgbColor::new(0x11, 0x18, 0x24);

    let (
        bg_sidebar,
        bg_stage,
        surface_card,
        surface_secondary,
        surface_elevated,
        surface_hover,
        border_alpha_subtle,
        border_alpha_standard,
        border_alpha_elevated,
        border_alpha_highlight,
        rim_alpha_top,
        rim_alpha_modal,
        rim_alpha_tail,
        sheen_alpha_card,
        sheen_alpha_floating,
        shadow_alpha_card,
        shadow_alpha_floating,
        shadow_alpha_modal,
        glass_surface_alpha,
        glass_floating_alpha,
        glass_modal_alpha,
        enable_blur,
    ) = match cfg.material {
        ThemeMaterial::Crisp => (
            mix_rgb(base, RgbColor::new(0xEA, 0xEF, 0xF6), 0.55),
            mix_rgb(base, RgbColor::new(0xF3, 0xF6, 0xFA), 0.50),
            white,
            mix_rgb(base, RgbColor::new(0xEA, 0xEF, 0xF6), 0.65),
            mix_rgb(base, RgbColor::new(0xE6, 0xEC, 0xF4), 0.72),
            mix_rgb(base, RgbColor::new(0xDB, 0xE3, 0xEE), 0.76),
            0x12,
            0x1C,
            0x26,
            0x34,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0x10,
            0x1E,
            0x2C,
            0xFF,
            0xFF,
            0xFF,
            false,
        ),
        ThemeMaterial::Soft => (
            mix_rgb(base, RgbColor::new(0xE5, 0xEA, 0xF1), 0.45),
            mix_rgb(base, white, 0.45),
            white,
            mix_rgb(base, RgbColor::new(0xE4, 0xE9, 0xF1), 0.50),
            mix_rgb(base, RgbColor::new(0xDC, 0xE3, 0xEC), 0.50),
            mix_rgb(base, RgbColor::new(0xD2, 0xDB, 0xE6), 0.55),
            0x0E,
            0x14,
            0x1C,
            0x28,
            0x90,
            0xA0,
            0x20,
            0x30,
            0x40,
            0x12,
            0x20,
            0x2E,
            0xF2,
            0xF6,
            0xFA,
            true,
        ),
        ThemeMaterial::Glass => (
            mix_rgb(base, RgbColor::new(0xE2, 0xE7, 0xF0), 0.48),
            mix_rgb(base, white, 0.55),
            mix_rgb(base, white, 0.85),
            mix_rgb(base, RgbColor::new(0xE0, 0xE6, 0xF0), 0.52),
            mix_rgb(base, RgbColor::new(0xD7, 0xE0, 0xEC), 0.55),
            mix_rgb(base, RgbColor::new(0xCC, 0xD6, 0xE5), 0.60),
            0x10,
            0x18,
            0x22,
            0x2E,
            0xC0,
            0xD8,
            0x38,
            0x55,
            0x70,
            0x16,
            0x24,
            0x34,
            0xC2,
            0xD4,
            0xEB,
            true,
        ),
    };

    let bg_main = base;
    let bg_secondary = bg_sidebar;

    let border_subtle = mix_rgb(bg_stage, border_base, border_alpha_subtle as f32 / 255.0);
    let border_standard = mix_rgb(surface_card, border_base, border_alpha_standard as f32 / 255.0);
    let border_elevated = mix_rgb(surface_elevated, border_base, border_alpha_elevated as f32 / 255.0);
    let border_highlight = mix_rgb(surface_elevated, border_base, border_alpha_highlight as f32 / 255.0);
    let divider = mix_rgb(bg_stage, border_base, 0x14 as f32 / 255.0);

    // Ensure accent maintains >= 4.5:1 WCAG AA contrast across light surfaces including hover.
    let dark_anchor = RgbColor::new(0x0B, 0x10, 0x17);
    let mut accent_primary = cfg.accent;
    for _ in 0..5 {
        if contrast_ratio(accent_primary, surface_hover) >= 4.5
            && contrast_ratio(accent_primary, bg_main) >= 4.5
        {
            break;
        }
        accent_primary = mix_rgb(accent_primary, dark_anchor, 0.25);
    }

    let hover_candidate = mix_rgb(accent_primary, RgbColor::new(0x3B, 0x6E, 0x9C), 0.20);
    let accent_bright = if contrast_ratio(hover_candidate, surface_hover) >= 4.5 {
        hover_candidate
    } else {
        mix_rgb(accent_primary, white, 0.08)
    };
    let accent_deep = mix_rgb(accent_primary, black, 0.25);

    let dark_ink = RgbColor::new(0x07, 0x10, 0x18);
    let light_ink = RgbColor::new(0xF2, 0xF6, 0xF8);
    let text_on_accent =
        if contrast_ratio(dark_ink, accent_primary) >= contrast_ratio(light_ink, accent_primary) {
            dark_ink
        } else {
            light_ink
        };

    // Cool neutral slate inks: strict WCAG AA even on elevated/hover light surfaces.
    let text_primary = RgbColor::new(0x11, 0x14, 0x18);
    let text_secondary = RgbColor::new(0x43, 0x4D, 0x5B);
    let text_muted = RgbColor::new(0x56, 0x61, 0x70);
    let text_disabled = RgbColor::new(0x8E, 0x99, 0xA7);

    DerivedThemeTokens {
        is_light: true,
        material: cfg.material,
        bg_main,
        bg_sidebar,
        bg_secondary,
        bg_stage,
        surface_card,
        surface_secondary,
        surface_elevated,
        surface_hover,
        border_subtle,
        border_standard,
        border_elevated,
        border_highlight,
        divider,
        border_base,
        border_alpha_subtle,
        border_alpha_standard,
        border_alpha_elevated,
        border_alpha_highlight,
        accent_primary,
        accent_bright,
        accent_deep,
        accent_subtle_alpha: 0x14,
        accent_hover_alpha: 0x20,
        accent_border_alpha: 0x48,
        text_primary,
        text_secondary,
        text_muted,
        text_disabled,
        text_on_accent,
        icon_primary: text_primary,
        icon_secondary: text_secondary,
        player_background: bg_sidebar,
        player_controls: text_primary,
        selection_background: mix_rgb(surface_card, accent_primary, 0.12),
        status_error: RgbColor::new(0xB8, 0x38, 0x3B),
        status_warning: RgbColor::new(0x9A, 0x63, 0x12),
        status_success: RgbColor::new(0x1E, 0x4D, 0x72),
        rim_color: white,
        rim_alpha_top,
        rim_alpha_modal,
        rim_alpha_tail,
        sheen_color: white,
        sheen_alpha_card,
        sheen_alpha_floating,
        shadow_color: slate_shadow,
        shadow_alpha_card,
        shadow_alpha_floating,
        shadow_alpha_modal,
        scrim_color: slate_shadow,
        scrim_alpha: 0x48,
        glass_surface_alpha,
        glass_floating_alpha,
        glass_modal_alpha,
        enable_blur,
    }
}

fn find_valid_theme_by_id(prefs: &ThemePreferences, id: &str, expected_tone: ThemeTone) -> Option<CustomThemeConfig> {
    builtin_theme_presets()
        .into_iter()
        .chain(prefs.saved_palettes.iter().cloned())
        .find(|p| p.id == id && p.tone == expected_tone && validate_theme_config(p).is_ok())
}

/// Resolves the effective active `CustomThemeConfig` from `ThemePreferences` and the OS
/// color-scheme preference (`Some(true)` = OS prefers dark, `Some(false)` = OS prefers light,
/// `None` = unknown, defaults to dark).
pub fn resolve_effective_theme(
    prefs: &ThemePreferences,
    os_prefers_dark: Option<bool>,
) -> CustomThemeConfig {
    let target_tone = match prefs.appearance_mode {
        AppearanceMode::Dark => ThemeTone::Dark,
        AppearanceMode::Light => ThemeTone::Light,
        AppearanceMode::System => match os_prefers_dark {
            Some(false) => ThemeTone::Light,
            Some(true) | None => ThemeTone::Dark,
        },
    };

    if prefs.active.tone == target_tone && validate_theme_config(&prefs.active).is_ok() {
        return prefs.active.clone();
    }

    match target_tone {
        ThemeTone::Dark => find_valid_theme_by_id(prefs, &prefs.preferred_dark_preset_id, ThemeTone::Dark)
            .unwrap_or_else(default_harmonia_theme),
        ThemeTone::Light => find_valid_theme_by_id(prefs, &prefs.preferred_light_preset_id, ThemeTone::Light)
            .unwrap_or_else(default_light_theme),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeColorTarget {
    Accent,
    Background,
}

impl ThemeColorTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accent => "accent",
            Self::Background => "background",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("background") {
            Self::Background
        } else {
            Self::Accent
        }
    }
}

#[derive(Debug, Clone)]
pub struct ThemeEditorState {
    pub prefs: ThemePreferences,
    pub preview: CustomThemeConfig,
    pub target: ThemeColorTarget,
    pub dirty: bool,
}

impl Default for ThemeEditorState {
    fn default() -> Self {
        Self::new(ThemePreferences::default())
    }
}

impl ThemeEditorState {
    pub fn new(mut prefs: ThemePreferences) -> Self {
        if validate_theme_config(&prefs.active).is_err() {
            prefs.active = default_harmonia_theme();
        }
        prefs
            .saved_palettes
            .retain(|p| validate_theme_config(p).is_ok());
        let preview = prefs.active.clone();
        Self {
            prefs,
            preview,
            target: ThemeColorTarget::Accent,
            dirty: false,
        }
    }

    pub fn active_color(&self) -> RgbColor {
        match self.target {
            ThemeColorTarget::Accent => self.preview.accent,
            ThemeColorTarget::Background => self.preview.background,
        }
    }

    fn apply_candidate_color(&mut self, color: RgbColor) -> Result<(), ThemeValidationError> {
        let mut candidate = self.preview.clone();
        match self.target {
            ThemeColorTarget::Accent => candidate.accent = color,
            ThemeColorTarget::Background => candidate.background = color,
        }
        validate_theme_config(&candidate)?;
        candidate.id = "custom_preview".to_string();
        self.preview = candidate;
        self.dirty = self.preview.accent != self.prefs.active.accent
            || self.preview.background != self.prefs.active.background
            || self.preview.tone != self.prefs.active.tone
            || self.preview.material != self.prefs.active.material;
        Ok(())
    }

    pub fn apply_hsv(&mut self, h: f32, s: f32, v: f32) -> Result<(), ThemeValidationError> {
        let color = hsv_to_rgb(h, s, v);
        self.apply_candidate_color(color)
    }

    pub fn apply_hex(&mut self, raw_hex: &str) -> Result<(), ThemeValidationError> {
        let color = parse_hex_color(raw_hex)?;
        self.apply_candidate_color(color)
    }

    pub fn apply_rgb(
        &mut self,
        r_raw: &str,
        g_raw: &str,
        b_raw: &str,
    ) -> Result<(), ThemeValidationError> {
        let color = parse_rgb_channels(r_raw, g_raw, b_raw)?;
        self.apply_candidate_color(color)
    }

    pub fn commit_preview(&mut self) -> Result<ThemePreferences, ThemeValidationError> {
        validate_theme_config(&self.preview)?;
        self.prefs.active = self.preview.clone();
        if self.prefs.active.id.trim().is_empty() || self.prefs.active.id == "custom_preview" {
            self.prefs.active.id = "custom".to_string();
        }
        self.preview = self.prefs.active.clone();
        self.dirty = false;
        Ok(self.prefs.clone())
    }

    pub fn cancel_preview(&mut self) {
        self.preview = self.prefs.active.clone();
        self.dirty = false;
    }

    pub fn reset_default(&mut self) -> ThemePreferences {
        let def = default_harmonia_theme();
        self.prefs.appearance_mode = AppearanceMode::Dark;
        self.prefs.preferred_dark_preset_id = default_dark_preset_id();
        self.prefs.active = def.clone();
        self.preview = def;
        self.dirty = false;
        self.prefs.clone()
    }

    pub fn all_palettes(&self) -> Vec<(CustomThemeConfig, bool)> {
        let mut out = Vec::new();
        for p in builtin_theme_presets() {
            out.push((p, true));
        }
        for p in &self.prefs.saved_palettes {
            out.push((p.clone(), false));
        }
        out
    }

    pub fn select_palette(&mut self, id: &str) -> Option<ThemePreferences> {
        let found = builtin_theme_presets()
            .into_iter()
            .chain(self.prefs.saved_palettes.iter().cloned())
            .find(|p| p.id == id)?;
        if validate_theme_config(&found).is_err() {
            return None;
        }
        match found.tone {
            ThemeTone::Dark => {
                self.prefs.preferred_dark_preset_id = found.id.clone();
                if self.prefs.appearance_mode == AppearanceMode::Light {
                    self.prefs.appearance_mode = AppearanceMode::Dark;
                }
            }
            ThemeTone::Light => {
                self.prefs.preferred_light_preset_id = found.id.clone();
                if self.prefs.appearance_mode == AppearanceMode::Dark {
                    self.prefs.appearance_mode = AppearanceMode::Light;
                }
            }
        }
        self.prefs.active = found.clone();
        self.preview = found;
        self.dirty = false;
        Some(self.prefs.clone())
    }

    pub fn set_appearance_mode(
        &mut self,
        mode: AppearanceMode,
        os_prefers_dark: Option<bool>,
    ) -> ThemePreferences {
        if validate_theme_config(&self.prefs.active).is_ok() {
            let active_id = &self.prefs.active.id;
            let is_known_id = builtin_theme_presets().iter().any(|p| &p.id == active_id)
                || self.prefs.saved_palettes.iter().any(|p| &p.id == active_id);
            if is_known_id {
                match self.prefs.active.tone {
                    ThemeTone::Dark => self.prefs.preferred_dark_preset_id = active_id.clone(),
                    ThemeTone::Light => self.prefs.preferred_light_preset_id = active_id.clone(),
                }
            }
        }
        self.prefs.appearance_mode = mode;
        let resolved = resolve_effective_theme(&self.prefs, os_prefers_dark);
        self.prefs.active = resolved.clone();
        self.preview = resolved;
        self.dirty = false;
        self.prefs.clone()
    }

    pub fn effective_theme(&self, os_prefers_dark: Option<bool>) -> CustomThemeConfig {
        resolve_effective_theme(&self.prefs, os_prefers_dark)
    }

    pub fn set_reduced_motion_override(&mut self, override_val: Option<bool>) -> ThemePreferences {
        self.prefs.reduced_motion_override = override_val;
        self.prefs.clone()
    }

    pub fn effective_reduced_motion(&self, os_reduced_motion: bool) -> bool {
        resolve_reduced_motion(self.prefs.reduced_motion_override, os_reduced_motion)
    }

    pub fn save_custom_palette(
        &mut self,
        raw_name: &str,
    ) -> Result<ThemePreferences, ThemeValidationError> {
        validate_theme_config(&self.preview)?;
        let trimmed = raw_name.trim();
        let name = if trimmed.is_empty() {
            format!("Palette {}", self.preview.accent.to_hex())
        } else {
            trimmed.chars().take(32).collect()
        };
        let mut idx = self.prefs.saved_palettes.len() + 1;
        let id = loop {
            let candidate_id = format!(
                "custom_{}_{}",
                self.preview.accent.to_hex().trim_start_matches('#'),
                idx
            );
            if !self.prefs.saved_palettes.iter().any(|p| p.id == candidate_id) {
                break candidate_id;
            }
            idx += 1;
        };
        let mut cfg = self.preview.clone();
        cfg.id = id;
        cfg.name = name;
        match cfg.tone {
            ThemeTone::Dark => self.prefs.preferred_dark_preset_id = cfg.id.clone(),
            ThemeTone::Light => self.prefs.preferred_light_preset_id = cfg.id.clone(),
        }
        self.prefs.saved_palettes.push(cfg.clone());
        self.prefs.active = cfg.clone();
        self.preview = cfg;
        self.dirty = false;
        Ok(self.prefs.clone())
    }

    pub fn delete_custom_palette(&mut self, id: &str) -> ThemePreferences {
        self.prefs.saved_palettes.retain(|p| p.id != id);
        if self.prefs.preferred_dark_preset_id == id {
            self.prefs.preferred_dark_preset_id = default_dark_preset_id();
        }
        if self.prefs.preferred_light_preset_id == id {
            self.prefs.preferred_light_preset_id = default_light_preset_id();
        }
        self.prefs.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_rgb_validation_rejects_invalid_and_parses_valid() {
        assert_eq!(parse_hex_color("#78BFE8").unwrap(), RgbColor::new(0x78, 0xBF, 0xE8));
        assert_eq!(parse_hex_color("55c7f2").unwrap(), RgbColor::new(0x55, 0xC7, 0xF2));
        assert!(parse_hex_color("#78BF").is_err());
        assert!(parse_hex_color("ZZZZZZ").is_err());
        assert!(parse_hex_color("").is_err());

        assert_eq!(parse_rgb_channels("120", "191", "232").unwrap(), RgbColor::new(120, 191, 232));
        assert!(parse_rgb_channels("256", "0", "0").is_err());
        assert!(parse_rgb_channels("-1", "0", "0").is_err());
        assert!(parse_rgb_channels("12a", "0", "0").is_err());
    }

    #[test]
    fn hsv_roundtrip_and_contrast_safety_hold() {
        let base = default_harmonia_theme();
        assert!(validate_theme_config(&base).is_ok());

        let (h, s, v) = rgb_to_hsv(base.accent);
        let rt = hsv_to_rgb(h, s, v);
        assert!((rt.r as i16 - base.accent.r as i16).abs() <= 2);
        assert!((rt.g as i16 - base.accent.g as i16).abs() <= 2);
        assert!((rt.b as i16 - base.accent.b as i16).abs() <= 2);

        let too_bright = CustomThemeConfig {
            id: "bad".into(),
            name: "Bad".into(),
            accent: base.accent,
            background: RgbColor::new(235, 240, 245),
            tone: ThemeTone::Dark,
            material: ThemeMaterial::Glass,
        };
        assert_eq!(
            validate_theme_config(&too_bright),
            Err(ThemeValidationError::BackgroundTooBright)
        );

        let tokens = derive_theme_tokens(&base);
        assert!(!tokens.is_light);
        assert!(contrast_ratio(tokens.text_primary, tokens.bg_stage) >= 10.0);
        assert!(contrast_ratio(tokens.accent_bright, tokens.surface_elevated) >= 4.5);
        assert!(contrast_ratio(tokens.text_on_accent, tokens.accent_primary) >= 4.5);
    }

    #[test]
    fn all_builtin_presets_validate_and_pass_wcag_contrast_and_zero_green() {
        let presets = builtin_theme_presets();
        let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            &ids[0..4],
            &["default", "pure_white", "soft_light", "light_glass"]
        );
        assert!(ids.contains(&"midnight_slate"));
        assert!(ids.contains(&"obsidian_steel"));

        for preset in &presets {
            assert!(
                validate_theme_config(preset).is_ok(),
                "preset {} should validate",
                preset.id
            );
            let t = derive_theme_tokens(preset);
            assert_eq!(t.is_light, preset.tone == ThemeTone::Light);
            assert_eq!(t.material, preset.material);

            // Check WCAG AA across main stage, card, elevated, and hover surfaces
            for surf in [t.bg_main, t.bg_sidebar, t.bg_stage, t.surface_card, t.surface_elevated, t.surface_hover] {
                assert!(
                    contrast_ratio(t.text_primary, surf) >= 7.0,
                    "text_primary contrast too low on {} ({})",
                    preset.id,
                    surf.to_hex()
                );
                assert!(
                    contrast_ratio(t.text_secondary, surf) >= 4.5,
                    "text_secondary contrast too low on {} ({})",
                    preset.id,
                    surf.to_hex()
                );
                assert!(
                    contrast_ratio(t.text_muted, surf) >= 4.5,
                    "text_muted contrast too low on {} ({})",
                    preset.id,
                    surf.to_hex()
                );
            }

            assert!(contrast_ratio(t.text_on_accent, t.accent_primary) >= 4.5);
            assert!(contrast_ratio(t.status_error, t.surface_card) >= 4.5);
            assert!(contrast_ratio(t.status_warning, t.surface_card) >= 4.5);
            assert!(contrast_ratio(t.status_success, t.surface_card) >= 4.5);

            // Zero Green rule: status_success must stay cool blue/slate (b >= g)
            assert!(t.status_success.b >= t.status_success.g);

            if t.is_light {
                // Zero yellow/beige cast on light presets (b >= r and g >= r - 1)
                assert!(preset.background.b >= preset.background.r);
                assert!(contrast_ratio(t.accent_primary, t.surface_hover) >= 4.5);
                assert_eq!(t.border_base, RgbColor::new(0x11, 0x18, 0x24));
            } else {
                assert_eq!(t.border_base, RgbColor::new(0xFF, 0xFF, 0xFF));
            }
        }
    }

    #[test]
    fn light_theme_validation_rejects_dark_bg_and_low_contrast_accent() {
        let dark_bg_light_tone = CustomThemeConfig {
            id: "bad_light_bg".into(),
            name: "Bad Light".into(),
            accent: RgbColor::new(0x18, 0x22, 0x30),
            background: RgbColor::new(0x20, 0x24, 0x2A),
            tone: ThemeTone::Light,
            material: ThemeMaterial::Crisp,
        };
        assert_eq!(
            validate_theme_config(&dark_bg_light_tone),
            Err(ThemeValidationError::InsufficientContrast)
        );

        let pale_accent_light_tone = CustomThemeConfig {
            id: "bad_light_accent".into(),
            name: "Pale Accent".into(),
            accent: RgbColor::new(0xD0, 0xD8, 0xE2),
            background: RgbColor::new(0xFF, 0xFF, 0xFF),
            tone: ThemeTone::Light,
            material: ThemeMaterial::Crisp,
        };
        assert_eq!(
            validate_theme_config(&pale_accent_light_tone),
            Err(ThemeValidationError::InsufficientContrast)
        );
    }

    #[test]
    fn legacy_json_deserializes_with_safe_dark_defaults() {
        let legacy_json = r#"{
            "active": {
                "id": "default",
                "name": "Harmonia Graphite",
                "accent": {"r": 120, "g": 191, "b": 232},
                "background": {"r": 8, "g": 10, "b": 12}
            },
            "saved_palettes": [
                {
                    "id": "custom_1",
                    "name": "My Blue",
                    "accent": {"r": 100, "g": 181, "b": 246},
                    "background": {"r": 7, "g": 9, "b": 12}
                }
            ]
        }"#;

        let prefs: ThemePreferences = serde_json::from_str(legacy_json).expect("legacy prefs parse");
        assert_eq!(prefs.appearance_mode, AppearanceMode::Dark);
        assert_eq!(prefs.preferred_dark_preset_id, "default");
        assert_eq!(prefs.preferred_light_preset_id, "pure_white");
        assert_eq!(prefs.reduced_motion_override, None);
        assert_eq!(prefs.active.tone, ThemeTone::Dark);
        assert_eq!(prefs.active.material, ThemeMaterial::Glass);
        assert_eq!(prefs.saved_palettes.len(), 1);
        assert_eq!(prefs.saved_palettes[0].tone, ThemeTone::Dark);
        assert!(validate_theme_config(&prefs.active).is_ok());

        let resolved = resolve_effective_theme(&prefs, Some(false));
        assert_eq!(resolved.tone, ThemeTone::Dark);
        assert_eq!(resolved.accent, RgbColor::new(120, 191, 232));
    }

    #[test]
    fn appearance_mode_and_system_resolution_and_reduced_motion_work() {
        let mut ed = ThemeEditorState::default();
        assert_eq!(ed.prefs.appearance_mode, AppearanceMode::Dark);
        assert_eq!(ed.effective_theme(Some(false)).id, "default");

        // Select Soft Light -> switches to Light and remembers preferred_light_preset_id
        ed.select_palette("soft_light").unwrap();
        assert_eq!(ed.prefs.appearance_mode, AppearanceMode::Light);
        assert_eq!(ed.prefs.preferred_light_preset_id, "soft_light");
        assert_eq!(ed.effective_theme(Some(true)).id, "soft_light");

        // Switch to System mode -> follows OS preference while respecting remembered light/dark presets
        ed.set_appearance_mode(AppearanceMode::System, Some(true));
        assert_eq!(ed.effective_theme(Some(true)).id, "default");
        assert_eq!(ed.effective_theme(Some(false)).id, "soft_light");
        assert_eq!(ed.effective_theme(None).id, "default");

        // AppearanceMode string roundtrips
        assert_eq!(AppearanceMode::from_str_lossy("system"), AppearanceMode::System);
        assert_eq!(AppearanceMode::from_str_lossy("LIGHT"), AppearanceMode::Light);
        assert_eq!(AppearanceMode::from_str_lossy("unknown"), AppearanceMode::Dark);
        assert_eq!(AppearanceMode::System.as_str(), "system");

        // Reduced motion override precedence
        assert!(!ed.effective_reduced_motion(false));
        assert!(ed.effective_reduced_motion(true));
        ed.set_reduced_motion_override(Some(false));
        assert!(!ed.effective_reduced_motion(true));
        ed.set_reduced_motion_override(Some(true));
        assert!(ed.effective_reduced_motion(false));
        ed.set_reduced_motion_override(None);
        assert!(ed.effective_reduced_motion(true));
    }

    #[test]
    fn material_blur_and_alpha_tokens_differentiate_crisp_soft_glass() {
        let glass = derive_theme_tokens(&builtin_theme_presets().into_iter().find(|p| p.id == "light_glass").unwrap());
        let crisp = derive_theme_tokens(&builtin_theme_presets().into_iter().find(|p| p.id == "pure_white").unwrap());
        let soft = derive_theme_tokens(&builtin_theme_presets().into_iter().find(|p| p.id == "soft_light").unwrap());

        assert!(glass.enable_blur);
        assert!(!crisp.enable_blur);
        assert!(soft.enable_blur);
        assert_eq!(crisp.glass_surface_alpha, 0xFF);
        assert!(glass.glass_surface_alpha < soft.glass_surface_alpha);
        assert_eq!(crisp.sheen_alpha_card, 0x00);
        assert!(glass.sheen_alpha_card > soft.sheen_alpha_card);
    }
}
