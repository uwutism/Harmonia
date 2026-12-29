//! Shared theme customization, color validation (HEX / RGB / HSL / HSV), non-blocking WCAG
//! contrast analysis, appearance modes, material styles, 21-slot overrides, and palette token
//! derivation for Desktop and Android.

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

/// All 21 customizable semantic color slots in the Harmonia theme editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeColorSlot {
    BgMain,
    BgSecondary,
    SurfacePrimary,
    SurfaceSecondary,
    SurfaceElevated,
    TextPrimary,
    TextSecondary,
    TextMuted,
    AccentPrimary,
    AccentSecondary,
    ButtonBg,
    ButtonFg,
    IconPrimary,
    IconSecondary,
    Border,
    Divider,
    PlayerBackground,
    PlayerControls,
    SelectionHover,
    NavBackground,
    CardBackground,
}

impl ThemeColorSlot {
    pub const ALL: [Self; 21] = [
        Self::BgMain,
        Self::BgSecondary,
        Self::SurfacePrimary,
        Self::SurfaceSecondary,
        Self::SurfaceElevated,
        Self::TextPrimary,
        Self::TextSecondary,
        Self::TextMuted,
        Self::AccentPrimary,
        Self::AccentSecondary,
        Self::ButtonBg,
        Self::ButtonFg,
        Self::IconPrimary,
        Self::IconSecondary,
        Self::Border,
        Self::Divider,
        Self::PlayerBackground,
        Self::PlayerControls,
        Self::SelectionHover,
        Self::NavBackground,
        Self::CardBackground,
    ];

    pub const fn all() -> &'static [Self] {
        &Self::ALL
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BgMain => "bg_main",
            Self::BgSecondary => "bg_secondary",
            Self::SurfacePrimary => "surface_primary",
            Self::SurfaceSecondary => "surface_secondary",
            Self::SurfaceElevated => "surface_elevated",
            Self::TextPrimary => "text_primary",
            Self::TextSecondary => "text_secondary",
            Self::TextMuted => "text_muted",
            Self::AccentPrimary => "accent_primary",
            Self::AccentSecondary => "accent_secondary",
            Self::ButtonBg => "button_bg",
            Self::ButtonFg => "button_fg",
            Self::IconPrimary => "icon_primary",
            Self::IconSecondary => "icon_secondary",
            Self::Border => "border",
            Self::Divider => "divider",
            Self::PlayerBackground => "player_background",
            Self::PlayerControls => "player_controls",
            Self::SelectionHover => "selection_hover",
            Self::NavBackground => "nav_background",
            Self::CardBackground => "card_background",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bg_main" | "background" => Self::BgMain,
            "bg_secondary" => Self::BgSecondary,
            "surface_primary" => Self::SurfacePrimary,
            "surface_secondary" => Self::SurfaceSecondary,
            "surface_elevated" => Self::SurfaceElevated,
            "text_primary" => Self::TextPrimary,
            "text_secondary" => Self::TextSecondary,
            "text_muted" => Self::TextMuted,
            "accent_primary" | "accent" => Self::AccentPrimary,
            "accent_secondary" => Self::AccentSecondary,
            "button_bg" => Self::ButtonBg,
            "button_fg" => Self::ButtonFg,
            "icon_primary" => Self::IconPrimary,
            "icon_secondary" => Self::IconSecondary,
            "border" => Self::Border,
            "divider" => Self::Divider,
            "player_background" => Self::PlayerBackground,
            "player_controls" => Self::PlayerControls,
            "selection_hover" => Self::SelectionHover,
            "nav_background" => Self::NavBackground,
            "card_background" => Self::CardBackground,
            _ => Self::AccentPrimary,
        }
    }
}

/// Optional per-token color overrides attached to a `CustomThemeConfig`.
/// When `None`, the token is derived cohesively from the theme base and polarity.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeColorOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_main: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_secondary: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_primary: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_secondary: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_elevated: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_primary: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_secondary: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_muted: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_primary: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_secondary: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button_bg: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button_fg: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_primary: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_secondary: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divider: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_background: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_controls: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_hover: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav_background: Option<RgbColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_background: Option<RgbColor>,
}

impl ThemeColorOverrides {
    pub fn get(&self, slot: ThemeColorSlot) -> Option<RgbColor> {
        match slot {
            ThemeColorSlot::BgMain => self.bg_main,
            ThemeColorSlot::BgSecondary => self.bg_secondary,
            ThemeColorSlot::SurfacePrimary => self.surface_primary,
            ThemeColorSlot::SurfaceSecondary => self.surface_secondary,
            ThemeColorSlot::SurfaceElevated => self.surface_elevated,
            ThemeColorSlot::TextPrimary => self.text_primary,
            ThemeColorSlot::TextSecondary => self.text_secondary,
            ThemeColorSlot::TextMuted => self.text_muted,
            ThemeColorSlot::AccentPrimary => self.accent_primary,
            ThemeColorSlot::AccentSecondary => self.accent_secondary,
            ThemeColorSlot::ButtonBg => self.button_bg,
            ThemeColorSlot::ButtonFg => self.button_fg,
            ThemeColorSlot::IconPrimary => self.icon_primary,
            ThemeColorSlot::IconSecondary => self.icon_secondary,
            ThemeColorSlot::Border => self.border,
            ThemeColorSlot::Divider => self.divider,
            ThemeColorSlot::PlayerBackground => self.player_background,
            ThemeColorSlot::PlayerControls => self.player_controls,
            ThemeColorSlot::SelectionHover => self.selection_hover,
            ThemeColorSlot::NavBackground => self.nav_background,
            ThemeColorSlot::CardBackground => self.card_background,
        }
    }

    pub fn set(&mut self, slot: ThemeColorSlot, color: Option<RgbColor>) {
        match slot {
            ThemeColorSlot::BgMain => self.bg_main = color,
            ThemeColorSlot::BgSecondary => self.bg_secondary = color,
            ThemeColorSlot::SurfacePrimary => self.surface_primary = color,
            ThemeColorSlot::SurfaceSecondary => self.surface_secondary = color,
            ThemeColorSlot::SurfaceElevated => self.surface_elevated = color,
            ThemeColorSlot::TextPrimary => self.text_primary = color,
            ThemeColorSlot::TextSecondary => self.text_secondary = color,
            ThemeColorSlot::TextMuted => self.text_muted = color,
            ThemeColorSlot::AccentPrimary => self.accent_primary = color,
            ThemeColorSlot::AccentSecondary => self.accent_secondary = color,
            ThemeColorSlot::ButtonBg => self.button_bg = color,
            ThemeColorSlot::ButtonFg => self.button_fg = color,
            ThemeColorSlot::IconPrimary => self.icon_primary = color,
            ThemeColorSlot::IconSecondary => self.icon_secondary = color,
            ThemeColorSlot::Border => self.border = color,
            ThemeColorSlot::Divider => self.divider = color,
            ThemeColorSlot::PlayerBackground => self.player_background = color,
            ThemeColorSlot::PlayerControls => self.player_controls = color,
            ThemeColorSlot::SelectionHover => self.selection_hover = color,
            ThemeColorSlot::NavBackground => self.nav_background = color,
            ThemeColorSlot::CardBackground => self.card_background = color,
        }
    }

    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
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
    #[serde(default)]
    pub overrides: ThemeColorOverrides,
    #[serde(default)]
    pub allow_low_contrast: bool,
}

impl Default for CustomThemeConfig {
    fn default() -> Self {
        default_harmonia_theme()
    }
}

/// Transparently migrates legacy preset identifiers (e.g. `"soft_light"` -> `"soft_white"`).
pub fn migrate_preset_id(id: &str) -> &str {
    match id.trim() {
        "soft_light" => "soft_white",
        other => other,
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
        overrides: ThemeColorOverrides::default(),
        allow_low_contrast: false,
    }
}

/// Default light Harmonia theme: Soft White (recommended neutral daylight canvas).
pub fn default_light_theme() -> CustomThemeConfig {
    CustomThemeConfig {
        id: "soft_white".to_string(),
        name: "Soft White".to_string(),
        accent: RgbColor::new(0x25, 0x32, 0x44),
        background: RgbColor::new(0xF5, 0xF6, 0xF8),
        tone: ThemeTone::Light,
        material: ThemeMaterial::Soft,
        overrides: ThemeColorOverrides::default(),
        allow_low_contrast: false,
    }
}

pub fn builtin_theme_presets() -> Vec<CustomThemeConfig> {
    vec![
        default_harmonia_theme(),
        default_light_theme(),
        CustomThemeConfig {
            id: "pearl".to_string(),
            name: "Pearl".to_string(),
            accent: RgbColor::new(0x2E, 0x3D, 0x52),
            background: RgbColor::new(0xEF, 0xF2, 0xF6),
            tone: ThemeTone::Light,
            material: ThemeMaterial::Soft,
            overrides: ThemeColorOverrides::default(),
            allow_low_contrast: false,
        },
        CustomThemeConfig {
            id: "pure_white".to_string(),
            name: "Pure White".to_string(),
            accent: RgbColor::new(0x18, 0x22, 0x30),
            background: RgbColor::new(0xFF, 0xFF, 0xFF),
            tone: ThemeTone::Light,
            material: ThemeMaterial::Crisp,
            overrides: ThemeColorOverrides::default(),
            allow_low_contrast: false,
        },
        CustomThemeConfig {
            id: "light_glass".to_string(),
            name: "Light Glass".to_string(),
            accent: RgbColor::new(0x1F, 0x2B, 0x3D),
            background: RgbColor::new(0xEE, 0xF1, 0xF6),
            tone: ThemeTone::Light,
            material: ThemeMaterial::Glass,
            overrides: ThemeColorOverrides::default(),
            allow_low_contrast: false,
        },
        // Legacy dark presets preserved for backwards compatibility
        CustomThemeConfig {
            id: "midnight_slate".to_string(),
            name: "Midnight Slate".to_string(),
            accent: RgbColor::new(0x6C, 0xAE, 0xE0),
            background: RgbColor::new(0x0A, 0x0D, 0x12),
            tone: ThemeTone::Dark,
            material: ThemeMaterial::Glass,
            overrides: ThemeColorOverrides::default(),
            allow_low_contrast: false,
        },
        CustomThemeConfig {
            id: "obsidian_steel".to_string(),
            name: "Obsidian Steel".to_string(),
            accent: RgbColor::new(0x8E, 0xC5, 0xE8),
            background: RgbColor::new(0x07, 0x09, 0x0B),
            tone: ThemeTone::Dark,
            material: ThemeMaterial::Glass,
            overrides: ThemeColorOverrides::default(),
            allow_low_contrast: false,
        },
    ]
}

fn default_dark_preset_id() -> String {
    "default".to_string()
}

fn default_light_preset_id() -> String {
    "soft_white".to_string()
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
    InvalidHslChannel,
    BackgroundTooBright,
    InsufficientContrast,
}

impl std::fmt::Display for ThemeValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidHex => write!(f, "Expected 6-digit hex color (#RRGGBB)"),
            Self::InvalidRgbChannel => write!(f, "RGB channels must be integers between 0 and 255"),
            Self::InvalidHslChannel => {
                write!(
                    f,
                    "HSL values must be hue 0..360, saturation 0..100, lightness 0..100"
                )
            }
            Self::BackgroundTooBright => {
                write!(
                    f,
                    "Background contrast requires dark or light polarity adjustment"
                )
            }
            Self::InsufficientContrast => {
                write!(f, "Selected color does not provide sufficient contrast")
            }
        }
    }
}

impl std::error::Error for ThemeValidationError {}

/// Severity level for non-blocking WCAG contrast diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContrastSeverity {
    Warning,
    Error,
}

/// A single contrast pair issue detected by `analyze_theme_contrast`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContrastIssue {
    pub slot: ThemeColorSlot,
    pub pair_key: String,
    pub fg: RgbColor,
    pub bg: RgbColor,
    pub ratio: f32,
    pub required_ratio: f32,
    pub severity: ContrastSeverity,
    pub suggested_color: RgbColor,
}

/// Complete non-blocking WCAG contrast report for a theme configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContrastReport {
    pub text_bg_ratio: f32,
    pub secondary_text_ratio: f32,
    pub accent_bg_ratio: f32,
    pub button_ratio: f32,
    pub player_ratio: f32,
    pub issues: Vec<ContrastIssue>,
}

impl ContrastReport {
    pub fn has_issues(&self) -> bool {
        !self.issues.is_empty()
    }

    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|i| i.severity == ContrastSeverity::Error)
    }

    pub fn suggestion_for(&self, slot: ThemeColorSlot) -> Option<RgbColor> {
        self.issues
            .iter()
            .find(|i| i.slot == slot)
            .map(|i| i.suggested_color)
    }
}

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
pub fn parse_rgb_channels(
    r_raw: &str,
    g_raw: &str,
    b_raw: &str,
) -> Result<RgbColor, ThemeValidationError> {
    fn parse_u8(s: &str) -> Result<u8, ThemeValidationError> {
        let t = s.trim();
        if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit()) {
            return Err(ThemeValidationError::InvalidRgbChannel);
        }
        let val: i32 = t
            .parse()
            .map_err(|_| ThemeValidationError::InvalidRgbChannel)?;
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

/// Parses HSL strings: hue `[0..=360]`, saturation `[0..=100]` (percent) or `[0..=1]`,
/// lightness `[0..=100]` (percent) or `[0..=1]`.
pub fn parse_hsl_channels(
    h_raw: &str,
    s_raw: &str,
    l_raw: &str,
) -> Result<RgbColor, ThemeValidationError> {
    let h: f32 = h_raw
        .trim()
        .parse()
        .map_err(|_| ThemeValidationError::InvalidHslChannel)?;
    let s_in: f32 = s_raw
        .trim()
        .trim_end_matches('%')
        .parse()
        .map_err(|_| ThemeValidationError::InvalidHslChannel)?;
    let l_in: f32 = l_raw
        .trim()
        .trim_end_matches('%')
        .parse()
        .map_err(|_| ThemeValidationError::InvalidHslChannel)?;

    if !h.is_finite() || !s_in.is_finite() || !l_in.is_finite() {
        return Err(ThemeValidationError::InvalidHslChannel);
    }
    if !(0.0..=360.0).contains(&h)
        || !(0.0..=100.0).contains(&s_in)
        || !(0.0..=100.0).contains(&l_in)
    {
        return Err(ThemeValidationError::InvalidHslChannel);
    }
    let s = if s_in > 1.0 || s_raw.contains('%') {
        s_in / 100.0
    } else {
        s_in
    };
    let l = if l_in > 1.0 || l_raw.contains('%') {
        l_in / 100.0
    } else {
        l_in
    };
    Ok(hsl_to_rgb(h, s, l))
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

/// Converts sRGB color to HSL `(hue 0..=360, saturation 0..=1, lightness 0..=1)`.
pub fn rgb_to_hsl(c: RgbColor) -> (f32, f32, f32) {
    let r = c.r as f32 / 255.0;
    let g = c.g as f32 / 255.0;
    let b = c.b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let l = (max + min) * 0.5;

    let (h, s) = if delta <= 1e-6 {
        (0.0, 0.0)
    } else {
        let s = if l > 0.5 {
            delta / (2.0 - max - min)
        } else {
            delta / (max + min)
        };
        let h = if (max - r).abs() <= 1e-6 {
            60.0 * (((g - b) / delta).rem_euclid(6.0))
        } else if (max - g).abs() <= 1e-6 {
            60.0 * (((b - r) / delta) + 2.0)
        } else {
            60.0 * (((r - g) / delta) + 4.0)
        };
        (h, s)
    };
    (h.clamp(0.0, 360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

/// Converts HSL `(hue 0..=360, saturation 0..=1, lightness 0..=1)` to sRGB.
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> RgbColor {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = l - c * 0.5;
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

/// Suggests the closest color to `fg` that achieves at least `min_ratio` contrast against `bg`.
pub fn suggest_accessible_color(fg: RgbColor, bg: RgbColor, min_ratio: f32) -> RgbColor {
    if contrast_ratio(fg, bg) >= min_ratio {
        return fg;
    }
    let bg_lum = relative_luminance(bg);
    let target_light = bg_lum < 0.45;
    let anchor = if target_light {
        RgbColor::new(0xFF, 0xFF, 0xFF)
    } else {
        RgbColor::new(0x11, 0x14, 0x18)
    };

    for step in 1..=20 {
        let t = step as f32 / 20.0;
        let candidate = mix_rgb(fg, anchor, t);
        if contrast_ratio(candidate, bg) >= min_ratio {
            return candidate;
        }
    }

    // Fallback to pure white or near-black whichever contrasts stronger
    let white = RgbColor::new(0xFF, 0xFF, 0xFF);
    let dark = RgbColor::new(0x09, 0x0C, 0x10);
    if contrast_ratio(white, bg) >= contrast_ratio(dark, bg) {
        white
    } else {
        dark
    }
}

/// Analyzes a theme configuration against WCAG contrast targets without blocking user choices.
pub fn analyze_theme_contrast(cfg: &CustomThemeConfig) -> ContrastReport {
    let t = derive_theme_tokens(cfg);
    let text_bg_ratio = contrast_ratio(t.text_primary, t.bg_main);
    let secondary_text_ratio = contrast_ratio(t.text_secondary, t.bg_main);
    let accent_bg_ratio = contrast_ratio(t.accent_primary, t.bg_main);
    let button_ratio = contrast_ratio(t.button_fg, t.button_bg);
    let player_ratio = contrast_ratio(t.player_controls, t.player_background);

    let mut issues = Vec::new();
    let mut check = |slot: ThemeColorSlot,
                     pair_key: &str,
                     fg: RgbColor,
                     bg: RgbColor,
                     required: f32,
                     severe_floor: f32| {
        let ratio = contrast_ratio(fg, bg);
        if ratio < required {
            let severity = if ratio < severe_floor {
                ContrastSeverity::Error
            } else {
                ContrastSeverity::Warning
            };
            issues.push(ContrastIssue {
                slot,
                pair_key: pair_key.to_string(),
                fg,
                bg,
                ratio,
                required_ratio: required,
                severity,
                suggested_color: suggest_accessible_color(fg, bg, required),
            });
        }
    };

    check(
        ThemeColorSlot::TextPrimary,
        "text_primary_on_bg_main",
        t.text_primary,
        t.bg_main,
        4.5,
        3.0,
    );
    check(
        ThemeColorSlot::TextPrimary,
        "text_primary_on_card",
        t.text_primary,
        t.card_background,
        4.5,
        3.0,
    );
    check(
        ThemeColorSlot::TextSecondary,
        "text_secondary_on_bg_main",
        t.text_secondary,
        t.bg_main,
        4.5,
        3.0,
    );
    check(
        ThemeColorSlot::TextSecondary,
        "text_secondary_on_card",
        t.text_secondary,
        t.card_background,
        4.5,
        3.0,
    );
    check(
        ThemeColorSlot::ButtonFg,
        "button_fg_on_button_bg",
        t.button_fg,
        t.button_bg,
        4.5,
        3.0,
    );
    check(
        ThemeColorSlot::AccentPrimary,
        "accent_on_bg_main",
        t.accent_primary,
        t.bg_main,
        3.0,
        2.0,
    );
    check(
        ThemeColorSlot::AccentPrimary,
        "accent_on_card",
        t.accent_primary,
        t.card_background,
        3.0,
        2.0,
    );
    check(
        ThemeColorSlot::PlayerControls,
        "player_controls_on_player_bg",
        t.player_controls,
        t.player_background,
        3.0,
        2.0,
    );
    check(
        ThemeColorSlot::IconPrimary,
        "icon_primary_on_bg_main",
        t.icon_primary,
        t.bg_main,
        3.0,
        2.0,
    );

    ContrastReport {
        text_bg_ratio,
        secondary_text_ratio,
        accent_bg_ratio,
        button_ratio,
        player_ratio,
        issues,
    }
}

/// Non-blocking contrast analyzer alias for UI workflows.
pub fn validate_custom_theme_non_blocking(cfg: &CustomThemeConfig) -> ContrastReport {
    analyze_theme_contrast(cfg)
}

/// Validates theme readability without rejecting bright light backgrounds.
/// When `cfg.allow_low_contrast` is `true`, custom colors are always accepted.
pub fn validate_theme_config(cfg: &CustomThemeConfig) -> Result<(), ThemeValidationError> {
    if cfg.allow_low_contrast {
        return Ok(());
    }
    let report = analyze_theme_contrast(cfg);
    if report.text_bg_ratio < 4.5 || report.accent_bg_ratio < 3.0 {
        return Err(ThemeValidationError::InsufficientContrast);
    }
    Ok(())
}

pub fn mix_rgb(a: RgbColor, b: RgbColor, t: f32) -> RgbColor {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    RgbColor::new(
        (a.r as f32 * inv + b.r as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a.g as f32 * inv + b.g as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a.b as f32 * inv + b.b as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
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
    pub nav_background: RgbColor,

    pub surface_card: RgbColor,
    pub card_background: RgbColor,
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
    pub accent_secondary: RgbColor,
    pub accent_bright: RgbColor,
    pub accent_deep: RgbColor,
    pub accent_subtle_alpha: u8,
    pub accent_hover_alpha: u8,
    pub accent_border_alpha: u8,

    pub button_bg: RgbColor,
    pub button_fg: RgbColor,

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
/// from a `CustomThemeConfig`, auto-inferring effective polarity from `bg_main` luminance
/// (`>= 0.45` = light) and applying every explicit `overrides` entry verbatim.
pub fn derive_theme_tokens(cfg: &CustomThemeConfig) -> DerivedThemeTokens {
    let effective_bg = cfg.overrides.bg_main.unwrap_or(cfg.background);
    let inferred_light = relative_luminance(effective_bg) >= 0.45;
    let mut tokens = if inferred_light {
        derive_light_tokens(cfg, effective_bg)
    } else {
        derive_dark_tokens(cfg, effective_bg)
    };
    apply_color_overrides(&mut tokens, &cfg.overrides);
    tokens
}

fn apply_color_overrides(t: &mut DerivedThemeTokens, ov: &ThemeColorOverrides) {
    if let Some(c) = ov.bg_main {
        t.bg_main = c;
    }
    if let Some(c) = ov.bg_secondary {
        t.bg_secondary = c;
        t.bg_sidebar = c;
    }
    if let Some(c) = ov.nav_background {
        t.nav_background = c;
        t.bg_sidebar = c;
    }
    if let Some(c) = ov.surface_primary {
        t.surface_card = c;
        t.card_background = c;
    }
    if let Some(c) = ov.card_background {
        t.card_background = c;
        t.surface_card = c;
    }
    if let Some(c) = ov.surface_secondary {
        t.surface_secondary = c;
    }
    if let Some(c) = ov.surface_elevated {
        t.surface_elevated = c;
    }
    if let Some(c) = ov.text_primary {
        t.text_primary = c;
    }
    if let Some(c) = ov.text_secondary {
        t.text_secondary = c;
    }
    if let Some(c) = ov.text_muted {
        t.text_muted = c;
    }
    if let Some(c) = ov.accent_primary {
        t.accent_primary = c;
        if ov.accent_secondary.is_none() {
            let mix_target = if t.is_light {
                RgbColor::new(0x00, 0x00, 0x00)
            } else {
                RgbColor::new(0xFF, 0xFF, 0xFF)
            };
            t.accent_secondary = mix_rgb(c, mix_target, 0.18);
        }
        if ov.button_bg.is_none() {
            t.button_bg = c;
        }
        if ov.button_fg.is_none() {
            let dark_ink = RgbColor::new(0x07, 0x10, 0x18);
            let light_ink = RgbColor::new(0xF2, 0xF6, 0xF8);
            t.button_fg = if contrast_ratio(dark_ink, c) >= contrast_ratio(light_ink, c) {
                dark_ink
            } else {
                light_ink
            };
            t.text_on_accent = t.button_fg;
        }
    }
    if let Some(c) = ov.accent_secondary {
        t.accent_secondary = c;
    }
    if let Some(c) = ov.button_bg {
        t.button_bg = c;
    }
    if let Some(c) = ov.button_fg {
        t.button_fg = c;
        t.text_on_accent = c;
    }
    if let Some(c) = ov.icon_primary {
        t.icon_primary = c;
    }
    if let Some(c) = ov.icon_secondary {
        t.icon_secondary = c;
    }
    if let Some(c) = ov.border {
        t.border_standard = c;
        t.border_subtle = c;
        t.border_elevated = c;
        t.border_highlight = c;
    }
    if let Some(c) = ov.divider {
        t.divider = c;
    }
    if let Some(c) = ov.player_background {
        t.player_background = c;
    }
    if let Some(c) = ov.player_controls {
        t.player_controls = c;
    }
    if let Some(c) = ov.selection_hover {
        t.selection_background = c;
        t.surface_hover = c;
    }
}

fn derive_dark_tokens(cfg: &CustomThemeConfig, effective_bg: RgbColor) -> DerivedThemeTokens {
    let base = effective_bg;
    let surface_lift = RgbColor::new(0x1C, 0x26, 0x30);
    let white = RgbColor::new(0xFF, 0xFF, 0xFF);
    let black = RgbColor::new(0x00, 0x00, 0x00);

    let bg_main = base;
    let bg_sidebar = mix_rgb(base, surface_lift, 0.22);
    let bg_secondary = bg_sidebar;
    let nav_background = bg_sidebar;
    let bg_stage = mix_rgb(base, surface_lift, 0.42);
    let surface_secondary = mix_rgb(base, surface_lift, 0.34);
    let surface_card = mix_rgb(base, surface_lift, 0.56);
    let card_background = surface_card;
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
    if cfg.overrides.accent_primary.is_none()
        && contrast_ratio(accent_primary, surface_elevated) < 3.6
    {
        accent_primary = mix_rgb(accent_primary, white, 0.28);
    }
    let mut accent_bright = mix_rgb(accent_primary, white, 0.22);
    for _ in 0..4 {
        if contrast_ratio(accent_bright, surface_elevated) >= 4.5 {
            break;
        }
        accent_bright = mix_rgb(accent_bright, white, 0.22);
    }
    let accent_secondary = accent_bright;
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
        nav_background,
        surface_card,
        card_background,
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
        accent_secondary,
        accent_bright,
        accent_deep,
        accent_subtle_alpha: 0x18,
        accent_hover_alpha: 0x26,
        accent_border_alpha: 0x52,
        button_bg: accent_primary,
        button_fg: text_on_accent,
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

fn derive_light_tokens(cfg: &CustomThemeConfig, effective_bg: RgbColor) -> DerivedThemeTokens {
    let base = effective_bg;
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
        default_text_primary,
        default_text_secondary,
        default_text_muted,
    ) = match migrate_preset_id(&cfg.id) {
        "soft_white" => (
            RgbColor::new(0xEC, 0xEF, 0xF3),
            RgbColor::new(0xF5, 0xF6, 0xF8),
            white,
            RgbColor::new(0xEC, 0xEF, 0xF3),
            RgbColor::new(0xE4, 0xE8, 0xEE),
            RgbColor::new(0xDA, 0xE0, 0xE8),
            0x10,
            0x16,
            0x1E,
            0x2A,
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
            RgbColor::new(0x18, 0x1F, 0x29),
            RgbColor::new(0x4A, 0x55, 0x65),
            RgbColor::new(0x68, 0x73, 0x85),
        ),
        "pearl" => (
            RgbColor::new(0xE5, 0xE9, 0xF0),
            RgbColor::new(0xEF, 0xF2, 0xF6),
            RgbColor::new(0xF9, 0xFA, 0xFC),
            RgbColor::new(0xE5, 0xE9, 0xF0),
            RgbColor::new(0xF9, 0xFA, 0xFC),
            RgbColor::new(0xDC, 0xE2, 0xEB),
            0x10,
            0x16,
            0x1E,
            0x28,
            0x88,
            0x98,
            0x1E,
            0x2C,
            0x3C,
            0x12,
            0x20,
            0x2C,
            0xF0,
            0xF5,
            0xF9,
            true,
            RgbColor::new(0x1A, 0x21, 0x2C),
            RgbColor::new(0x46, 0x52, 0x62),
            RgbColor::new(0x60, 0x6C, 0x7D),
        ),
        "pure_white" => (
            RgbColor::new(0xF3, 0xF5, 0xF8),
            RgbColor::new(0xFA, 0xFB, 0xFD),
            white,
            RgbColor::new(0xF3, 0xF5, 0xF8),
            RgbColor::new(0xE8, 0xEC, 0xF2),
            RgbColor::new(0xDE, 0xE4, 0xEC),
            0x14,
            0x22,
            0x2A,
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
            RgbColor::new(0x11, 0x14, 0x18),
            RgbColor::new(0x43, 0x4D, 0x5B),
            RgbColor::new(0x56, 0x61, 0x70),
        ),
        "light_glass" => (
            mix_rgb(base, RgbColor::new(0xE1, 0xE6, 0xEF), 0.50),
            mix_rgb(base, white, 0.55),
            mix_rgb(base, white, 0.85),
            mix_rgb(base, RgbColor::new(0xDF, 0xE5, 0xEF), 0.55),
            mix_rgb(base, RgbColor::new(0xD8, 0xE0, 0xEC), 0.55),
            mix_rgb(base, RgbColor::new(0xCD, 0xD7, 0xE5), 0.60),
            0x12,
            0x1A,
            0x24,
            0x30,
            0xC0,
            0xD8,
            0x38,
            0x55,
            0x70,
            0x16,
            0x24,
            0x34,
            0xC4,
            0xD6,
            0xEC,
            true,
            RgbColor::new(0x14, 0x1A, 0x23),
            RgbColor::new(0x43, 0x4D, 0x5B),
            RgbColor::new(0x5A, 0x65, 0x75),
        ),
        _ => match cfg.material {
            ThemeMaterial::Crisp => (
                mix_rgb(base, RgbColor::new(0xEA, 0xEF, 0xF6), 0.55),
                mix_rgb(base, RgbColor::new(0xF3, 0xF6, 0xFA), 0.50),
                white,
                mix_rgb(base, RgbColor::new(0xEA, 0xEF, 0xF6), 0.65),
                mix_rgb(base, RgbColor::new(0xE6, 0xEC, 0xF4), 0.72),
                mix_rgb(base, RgbColor::new(0xDB, 0xE3, 0xEE), 0.76),
                0x14,
                0x22,
                0x2A,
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
                RgbColor::new(0x11, 0x14, 0x18),
                RgbColor::new(0x43, 0x4D, 0x5B),
                RgbColor::new(0x56, 0x61, 0x70),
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
                RgbColor::new(0x18, 0x1F, 0x29),
                RgbColor::new(0x4A, 0x55, 0x65),
                RgbColor::new(0x60, 0x6C, 0x7D),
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
                RgbColor::new(0x14, 0x1A, 0x23),
                RgbColor::new(0x43, 0x4D, 0x5B),
                RgbColor::new(0x5A, 0x65, 0x75),
            ),
        },
    };

    let bg_main = base;
    let bg_secondary = bg_sidebar;
    let nav_background = bg_sidebar;
    let card_background = surface_card;

    let border_subtle = mix_rgb(bg_stage, border_base, border_alpha_subtle as f32 / 255.0);
    let border_standard = mix_rgb(
        surface_card,
        border_base,
        border_alpha_standard as f32 / 255.0,
    );
    let border_elevated = mix_rgb(
        surface_elevated,
        border_base,
        border_alpha_elevated as f32 / 255.0,
    );
    let border_highlight = mix_rgb(
        surface_elevated,
        border_base,
        border_alpha_highlight as f32 / 255.0,
    );
    let divider = mix_rgb(bg_stage, border_base, 0x16 as f32 / 255.0);

    // Ensure non-overridden accent maintains >= 4.5:1 WCAG AA contrast across light surfaces.
    let dark_anchor = RgbColor::new(0x0B, 0x10, 0x17);
    let mut accent_primary = cfg.accent;
    if cfg.overrides.accent_primary.is_none() {
        for _ in 0..5 {
            if contrast_ratio(accent_primary, surface_hover) >= 4.5
                && contrast_ratio(accent_primary, bg_main) >= 4.5
            {
                break;
            }
            accent_primary = mix_rgb(accent_primary, dark_anchor, 0.25);
        }
    }

    let hover_candidate = mix_rgb(accent_primary, RgbColor::new(0x3B, 0x6E, 0x9C), 0.20);
    let accent_bright = if contrast_ratio(hover_candidate, surface_hover) >= 4.5 {
        hover_candidate
    } else {
        mix_rgb(accent_primary, white, 0.08)
    };
    let accent_secondary = accent_bright;
    let accent_deep = mix_rgb(accent_primary, black, 0.25);

    let dark_ink = RgbColor::new(0x07, 0x10, 0x18);
    let light_ink = RgbColor::new(0xF2, 0xF6, 0xF8);
    let text_on_accent =
        if contrast_ratio(dark_ink, accent_primary) >= contrast_ratio(light_ink, accent_primary) {
            dark_ink
        } else {
            light_ink
        };

    let text_primary = default_text_primary;
    let text_secondary = default_text_secondary;
    let text_muted = default_text_muted;
    let text_disabled = RgbColor::new(0x8E, 0x99, 0xA7);
    let player_controls = if migrate_preset_id(&cfg.id) == "light_glass" {
        RgbColor::new(0x1F, 0x2B, 0x3D)
    } else {
        text_primary
    };

    DerivedThemeTokens {
        is_light: true,
        material: cfg.material,
        bg_main,
        bg_sidebar,
        bg_secondary,
        bg_stage,
        nav_background,
        surface_card,
        card_background,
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
        accent_secondary,
        accent_bright,
        accent_deep,
        accent_subtle_alpha: 0x14,
        accent_hover_alpha: 0x20,
        accent_border_alpha: 0x48,
        button_bg: accent_primary,
        button_fg: text_on_accent,
        text_primary,
        text_secondary,
        text_muted,
        text_disabled,
        text_on_accent,
        icon_primary: text_primary,
        icon_secondary: text_secondary,
        player_background: bg_sidebar,
        player_controls,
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

fn find_valid_theme_by_id(
    prefs: &ThemePreferences,
    id: &str,
    expected_tone: ThemeTone,
) -> Option<CustomThemeConfig> {
    let migrated = migrate_preset_id(id);
    builtin_theme_presets()
        .into_iter()
        .chain(prefs.saved_palettes.iter().cloned())
        .find(|p| p.id == migrated && p.tone == expected_tone && validate_theme_config(p).is_ok())
}

/// Resolves the effective active `CustomThemeConfig` from `ThemePreferences` and the OS
/// color-scheme preference (`Some(true)` = OS prefers dark, `Some(false)` = OS prefers light,
/// `None` = unknown, defaults to dark). Transparently migrates `"soft_light"` -> `"soft_white"`.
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

    if prefs.active.id == "soft_light" && target_tone == ThemeTone::Light {
        return default_light_theme();
    }

    if prefs.active.tone == target_tone && validate_theme_config(&prefs.active).is_ok() {
        return prefs.active.clone();
    }

    match target_tone {
        ThemeTone::Dark => {
            find_valid_theme_by_id(prefs, &prefs.preferred_dark_preset_id, ThemeTone::Dark)
                .unwrap_or_else(default_harmonia_theme)
        }
        ThemeTone::Light => {
            find_valid_theme_by_id(prefs, &prefs.preferred_light_preset_id, ThemeTone::Light)
                .unwrap_or_else(default_light_theme)
        }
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
    pub active_slot: ThemeColorSlot,
    pub dirty: bool,
}

impl Default for ThemeEditorState {
    fn default() -> Self {
        Self::new(ThemePreferences::default())
    }
}

impl ThemeEditorState {
    pub fn new(mut prefs: ThemePreferences) -> Self {
        if prefs.preferred_light_preset_id == "soft_light" {
            prefs.preferred_light_preset_id = "soft_white".to_string();
        }
        if prefs.active.id == "soft_light" {
            let mut migrated = default_light_theme();
            migrated.overrides = prefs.active.overrides.clone();
            migrated.allow_low_contrast = prefs.active.allow_low_contrast;
            prefs.active = migrated;
        }
        if !prefs.active.allow_low_contrast && validate_theme_config(&prefs.active).is_err() {
            prefs.active = default_harmonia_theme();
        }
        prefs
            .saved_palettes
            .retain(|p| p.allow_low_contrast || validate_theme_config(p).is_ok());
        let preview = prefs.active.clone();
        Self {
            prefs,
            preview,
            target: ThemeColorTarget::Accent,
            active_slot: ThemeColorSlot::AccentPrimary,
            dirty: false,
        }
    }

    pub fn select_slot(&mut self, slot: ThemeColorSlot) {
        self.active_slot = slot;
        match slot {
            ThemeColorSlot::AccentPrimary => self.target = ThemeColorTarget::Accent,
            ThemeColorSlot::BgMain => self.target = ThemeColorTarget::Background,
            _ => {}
        }
    }

    pub fn active_color(&self) -> RgbColor {
        match self.target {
            ThemeColorTarget::Accent => self.preview.accent,
            ThemeColorTarget::Background => self.preview.background,
        }
    }

    pub fn active_slot_color(&self) -> RgbColor {
        let tokens = derive_theme_tokens(&self.preview);
        self.preview
            .overrides
            .get(self.active_slot)
            .unwrap_or(match self.active_slot {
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
                ThemeColorSlot::Border => tokens.border_standard,
                ThemeColorSlot::Divider => tokens.divider,
                ThemeColorSlot::PlayerBackground => tokens.player_background,
                ThemeColorSlot::PlayerControls => tokens.player_controls,
                ThemeColorSlot::SelectionHover => tokens.selection_background,
                ThemeColorSlot::NavBackground => tokens.nav_background,
                ThemeColorSlot::CardBackground => tokens.card_background,
            })
    }

    pub fn contrast_report(&self) -> ContrastReport {
        analyze_theme_contrast(&self.preview)
    }

    fn update_dirty_flag(&mut self) {
        self.dirty = self.preview.accent != self.prefs.active.accent
            || self.preview.background != self.prefs.active.background
            || self.preview.tone != self.prefs.active.tone
            || self.preview.material != self.prefs.active.material
            || self.preview.overrides != self.prefs.active.overrides
            || self.preview.allow_low_contrast != self.prefs.active.allow_low_contrast;
    }

    /// Always applies the color to the active slot without blocking on contrast checks.
    pub fn apply_slot_color(&mut self, color: RgbColor) -> ContrastReport {
        self.preview.overrides.set(self.active_slot, Some(color));
        match self.active_slot {
            ThemeColorSlot::AccentPrimary => self.preview.accent = color,
            ThemeColorSlot::BgMain => self.preview.background = color,
            _ => {}
        }
        self.preview.id = "custom_preview".to_string();
        self.update_dirty_flag();
        self.contrast_report()
    }

    pub fn apply_slot_hex(
        &mut self,
        raw_hex: &str,
    ) -> Result<ContrastReport, ThemeValidationError> {
        let color = parse_hex_color(raw_hex)?;
        Ok(self.apply_slot_color(color))
    }

    pub fn apply_slot_rgb(
        &mut self,
        r_raw: &str,
        g_raw: &str,
        b_raw: &str,
    ) -> Result<ContrastReport, ThemeValidationError> {
        let color = parse_rgb_channels(r_raw, g_raw, b_raw)?;
        Ok(self.apply_slot_color(color))
    }

    pub fn apply_slot_hsl(&mut self, h: f32, s: f32, l: f32) -> ContrastReport {
        self.apply_slot_color(hsl_to_rgb(h, s, l))
    }

    pub fn apply_slot_hsv(&mut self, h: f32, s: f32, v: f32) -> ContrastReport {
        self.apply_slot_color(hsv_to_rgb(h, s, v))
    }

    pub fn reset_active_slot(&mut self) -> ContrastReport {
        self.preview.overrides.set(self.active_slot, None);
        self.update_dirty_flag();
        self.contrast_report()
    }

    pub fn reset_all_overrides(&mut self) -> ContrastReport {
        self.preview.overrides.clear();
        self.preview.allow_low_contrast = false;
        self.update_dirty_flag();
        self.contrast_report()
    }

    pub fn preview_contrast_suggestion(&self, slot: ThemeColorSlot) -> Option<RgbColor> {
        self.contrast_report().suggestion_for(slot)
    }

    pub fn apply_contrast_suggestion(&mut self, slot: ThemeColorSlot) -> Option<ContrastReport> {
        let suggested = self.contrast_report().suggestion_for(slot)?;
        self.select_slot(slot);
        Some(self.apply_slot_color(suggested))
    }

    pub fn acknowledge_low_contrast(&mut self) {
        self.preview.allow_low_contrast = true;
        self.update_dirty_flag();
    }

    fn apply_candidate_color(&mut self, color: RgbColor) -> Result<(), ThemeValidationError> {
        let mut candidate = self.preview.clone();
        match self.target {
            ThemeColorTarget::Accent => {
                candidate.accent = color;
                candidate.overrides.accent_primary = Some(color);
            }
            ThemeColorTarget::Background => {
                candidate.background = color;
                candidate.overrides.bg_main = Some(color);
                candidate.tone = if relative_luminance(color) >= 0.45 {
                    ThemeTone::Light
                } else {
                    ThemeTone::Dark
                };
            }
        }
        candidate.id = "custom_preview".to_string();
        candidate.allow_low_contrast = true;
        self.preview = candidate;
        self.update_dirty_flag();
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
        self.preview.allow_low_contrast = true;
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
        let migrated = migrate_preset_id(id);
        let found = builtin_theme_presets()
            .into_iter()
            .chain(self.prefs.saved_palettes.iter().cloned())
            .find(|p| p.id == migrated)?;
        if !found.allow_low_contrast && validate_theme_config(&found).is_err() {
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
        if self.prefs.active.allow_low_contrast || validate_theme_config(&self.prefs.active).is_ok()
        {
            let active_id = migrate_preset_id(&self.prefs.active.id).to_string();
            let is_known_id = builtin_theme_presets().iter().any(|p| p.id == active_id)
                || self.prefs.saved_palettes.iter().any(|p| p.id == active_id);
            if is_known_id {
                match self.prefs.active.tone {
                    ThemeTone::Dark => self.prefs.preferred_dark_preset_id = active_id,
                    ThemeTone::Light => self.prefs.preferred_light_preset_id = active_id,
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
            if !self
                .prefs
                .saved_palettes
                .iter()
                .any(|p| p.id == candidate_id)
            {
                break candidate_id;
            }
            idx += 1;
        };
        let mut cfg = self.preview.clone();
        cfg.id = id;
        cfg.name = name;
        cfg.allow_low_contrast = true;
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

    pub fn rename_custom_palette(&mut self, id: &str, new_name: &str) -> Option<ThemePreferences> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let name: String = trimmed.chars().take(32).collect();
        let target = self.prefs.saved_palettes.iter_mut().find(|p| p.id == id)?;
        target.name = name.clone();
        if self.prefs.active.id == id {
            self.prefs.active.name = name.clone();
        }
        if self.preview.id == id {
            self.preview.name = name;
        }
        Some(self.prefs.clone())
    }

    pub fn duplicate_palette(&mut self, id: &str, new_name: &str) -> Option<ThemePreferences> {
        let migrated = migrate_preset_id(id);
        let source = builtin_theme_presets()
            .into_iter()
            .chain(self.prefs.saved_palettes.iter().cloned())
            .find(|p| p.id == migrated)?;
        let trimmed = new_name.trim();
        let name = if trimmed.is_empty() {
            format!("{} Copy", source.name)
        } else {
            trimmed.chars().take(32).collect()
        };
        let mut idx = self.prefs.saved_palettes.len() + 1;
        let new_id = loop {
            let candidate_id = format!(
                "custom_{}_{}",
                source.accent.to_hex().trim_start_matches('#'),
                idx
            );
            if !self
                .prefs
                .saved_palettes
                .iter()
                .any(|p| p.id == candidate_id)
            {
                break candidate_id;
            }
            idx += 1;
        };
        let mut copy = source;
        copy.id = new_id;
        copy.name = name;
        self.prefs.saved_palettes.push(copy.clone());
        self.prefs.active = copy.clone();
        self.preview = copy;
        self.dirty = false;
        Some(self.prefs.clone())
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
    fn hex_rgb_hsl_validation_rejects_invalid_and_parses_valid() {
        assert_eq!(
            parse_hex_color("#78BFE8").unwrap(),
            RgbColor::new(0x78, 0xBF, 0xE8)
        );
        assert_eq!(
            parse_hex_color("55c7f2").unwrap(),
            RgbColor::new(0x55, 0xC7, 0xF2)
        );
        assert!(parse_hex_color("#78BF").is_err());
        assert!(parse_hex_color("ZZZZZZ").is_err());
        assert!(parse_hex_color("").is_err());

        assert_eq!(
            parse_rgb_channels("120", "191", "232").unwrap(),
            RgbColor::new(120, 191, 232)
        );
        assert!(parse_rgb_channels("256", "0", "0").is_err());
        assert!(parse_rgb_channels("-1", "0", "0").is_err());
        assert!(parse_rgb_channels("12a", "0", "0").is_err());

        let hsl = parse_hsl_channels("202", "72", "69").unwrap();
        let (h, s, l) = rgb_to_hsl(hsl);
        assert!((h - 202.0).abs() <= 2.5);
        assert!((s - 0.72).abs() <= 0.04);
        assert!((l - 0.69).abs() <= 0.04);
        assert!(parse_hsl_channels("400", "50", "50").is_err());
        assert!(parse_hsl_channels("120", "150", "50").is_err());
    }

    #[test]
    fn hsv_and_hsl_roundtrip_hold() {
        let base = default_harmonia_theme();
        assert!(validate_theme_config(&base).is_ok());

        let (h, s, v) = rgb_to_hsv(base.accent);
        let rt_hsv = hsv_to_rgb(h, s, v);
        assert!((rt_hsv.r as i16 - base.accent.r as i16).abs() <= 2);
        assert!((rt_hsv.g as i16 - base.accent.g as i16).abs() <= 2);
        assert!((rt_hsv.b as i16 - base.accent.b as i16).abs() <= 2);

        let (h, s, l) = rgb_to_hsl(base.accent);
        let rt_hsl = hsl_to_rgb(h, s, l);
        assert!((rt_hsl.r as i16 - base.accent.r as i16).abs() <= 2);
        assert!((rt_hsl.g as i16 - base.accent.g as i16).abs() <= 2);
        assert!((rt_hsl.b as i16 - base.accent.b as i16).abs() <= 2);

        // Bright custom background is no longer rejected as BackgroundTooBright;
        // effective polarity auto-infers Light and keeps readable dark text.
        let bright_custom = CustomThemeConfig {
            id: "custom_bright".into(),
            name: "Bright Custom".into(),
            accent: RgbColor::new(0x25, 0x32, 0x44),
            background: RgbColor::new(235, 240, 245),
            tone: ThemeTone::Dark,
            material: ThemeMaterial::Glass,
            overrides: ThemeColorOverrides::default(),
            allow_low_contrast: false,
        };
        assert!(validate_theme_config(&bright_custom).is_ok());
        let bright_tokens = derive_theme_tokens(&bright_custom);
        assert!(bright_tokens.is_light);
        assert!(contrast_ratio(bright_tokens.text_primary, bright_tokens.bg_main) >= 7.0);
    }

    #[test]
    fn all_builtin_presets_validate_and_pass_wcag_contrast_and_zero_green() {
        let presets = builtin_theme_presets();
        let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            &ids[0..5],
            &[
                "default",
                "soft_white",
                "pearl",
                "pure_white",
                "light_glass"
            ]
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

            for surf in [
                t.bg_main,
                t.bg_sidebar,
                t.bg_stage,
                t.surface_card,
                t.surface_elevated,
                t.surface_hover,
            ] {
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
            }

            assert!(contrast_ratio(t.text_on_accent, t.accent_primary) >= 4.5);
            assert!(contrast_ratio(t.button_fg, t.button_bg) >= 4.5);
            assert!(contrast_ratio(t.status_error, t.surface_card) >= 4.5);
            assert!(contrast_ratio(t.status_warning, t.surface_card) >= 4.5);
            assert!(contrast_ratio(t.status_success, t.surface_card) >= 4.5);
            assert!(t.status_success.b >= t.status_success.g);

            if t.is_light {
                assert!(preset.background.b >= preset.background.r);
                assert_eq!(t.border_base, RgbColor::new(0x11, 0x18, 0x24));
            } else {
                assert_eq!(t.border_base, RgbColor::new(0xFF, 0xFF, 0xFF));
            }
        }
    }

    #[test]
    fn non_blocking_contrast_analyzer_reports_and_suggests_fixes() {
        let mut ed = ThemeEditorState::default();
        ed.select_slot(ThemeColorSlot::TextPrimary);
        // Set very low contrast dark-on-dark text — MUST succeed (non-blocking)!
        let report = ed.apply_slot_color(RgbColor::new(0x10, 0x12, 0x15));
        assert!(report.has_errors());
        assert!(report.text_bg_ratio < 3.0);

        let suggested = ed
            .preview_contrast_suggestion(ThemeColorSlot::TextPrimary)
            .expect("suggestion present");
        assert!(contrast_ratio(suggested, ed.preview.background) >= 4.5);

        // User can acknowledge low contrast and commit anyway
        ed.acknowledge_low_contrast();
        let saved = ed.commit_preview().expect("allow_low_contrast commits");
        assert!(saved.active.allow_low_contrast);
        assert_eq!(
            saved.active.overrides.text_primary,
            Some(RgbColor::new(0x10, 0x12, 0x15))
        );

        // Or apply the suggestion to fix contrast cleanly
        let fixed_report = ed
            .apply_contrast_suggestion(ThemeColorSlot::TextPrimary)
            .expect("suggestion applied");
        assert!(fixed_report.text_bg_ratio >= 4.5);
    }

    #[test]
    fn all_21_slots_override_without_clobbering_other_user_colors() {
        let mut cfg = default_light_theme();
        let custom_bg = RgbColor::new(0xFA, 0xFA, 0xFC);
        let custom_btn = RgbColor::new(0x1F, 0x3A, 0x5F);
        let custom_card = RgbColor::new(0xFE, 0xFE, 0xFF);
        let custom_nav = RgbColor::new(0xEA, 0xEE, 0xF4);

        cfg.overrides.bg_main = Some(custom_bg);
        cfg.overrides.button_bg = Some(custom_btn);
        cfg.overrides.card_background = Some(custom_card);
        cfg.overrides.nav_background = Some(custom_nav);

        let t = derive_theme_tokens(&cfg);
        assert_eq!(t.bg_main, custom_bg);
        assert_eq!(t.button_bg, custom_btn);
        assert_eq!(t.card_background, custom_card);
        assert_eq!(t.nav_background, custom_nav);
        assert_eq!(ThemeColorSlot::all().len(), 21);

        for slot in ThemeColorSlot::all() {
            assert_eq!(ThemeColorSlot::from_str_lossy(slot.as_str()), *slot);
        }
    }

    #[test]
    fn legacy_json_and_soft_light_migrate_to_soft_white() {
        let legacy_json = r#"{
            "active": {
                "id": "soft_light",
                "name": "Soft Light",
                "accent": {"r": 34, "g": 43, "b": 56},
                "background": {"r": 247, "g": 248, "b": 250},
                "tone": "light",
                "material": "soft"
            },
            "preferred_light_preset_id": "soft_light",
            "appearance_mode": "light"
        }"#;

        let prefs: ThemePreferences =
            serde_json::from_str(legacy_json).expect("legacy prefs parse");
        assert_eq!(resolve_effective_theme(&prefs, Some(true)).id, "soft_white");

        let ed = ThemeEditorState::new(prefs);
        assert_eq!(ed.prefs.active.id, "soft_white");
        assert_eq!(ed.prefs.preferred_light_preset_id, "soft_white");
        assert_eq!(default_light_theme().id, "soft_white");
    }

    #[test]
    fn palette_rename_and_duplicate_and_slot_reset_work() {
        let mut ed = ThemeEditorState::default();
        ed.duplicate_palette("soft_white", "My Soft Copy")
            .expect("duplicate succeeds");
        let dup_id = ed.prefs.active.id.clone();
        assert_eq!(ed.prefs.active.name, "My Soft Copy");

        ed.rename_custom_palette(&dup_id, "Renamed Soft")
            .expect("rename succeeds");
        assert_eq!(ed.prefs.active.name, "Renamed Soft");

        ed.select_slot(ThemeColorSlot::ButtonBg);
        ed.apply_slot_hex("#334455").unwrap();
        assert_eq!(
            ed.preview.overrides.button_bg,
            Some(RgbColor::new(0x33, 0x44, 0x55))
        );
        ed.reset_active_slot();
        assert_eq!(ed.preview.overrides.button_bg, None);
    }

    #[test]
    fn material_blur_and_alpha_tokens_differentiate_crisp_soft_glass() {
        let glass = derive_theme_tokens(
            &builtin_theme_presets()
                .into_iter()
                .find(|p| p.id == "light_glass")
                .unwrap(),
        );
        let crisp = derive_theme_tokens(
            &builtin_theme_presets()
                .into_iter()
                .find(|p| p.id == "pure_white")
                .unwrap(),
        );
        let soft = derive_theme_tokens(
            &builtin_theme_presets()
                .into_iter()
                .find(|p| p.id == "soft_white")
                .unwrap(),
        );

        assert!(glass.enable_blur);
        assert!(!crisp.enable_blur);
        assert!(soft.enable_blur);
        assert_eq!(crisp.glass_surface_alpha, 0xFF);
        assert!(glass.glass_surface_alpha < soft.glass_surface_alpha);
        assert_eq!(crisp.sheen_alpha_card, 0x00);
        assert!(glass.sheen_alpha_card > soft.sheen_alpha_card);
    }

    #[test]
    fn unrestricted_accent_and_background_commit_and_save_even_with_low_contrast() {
        let mut ed = ThemeEditorState::default();
        // Select Background -> bright pastel yellow-white
        ed.target = ThemeColorTarget::Background;
        ed.apply_hex("#FFF4CC").unwrap();
        assert_eq!(ed.preview.tone, ThemeTone::Light);
        assert_eq!(ed.preview.background, RgbColor::new(0xFF, 0xF4, 0xCC));

        // Select Accent -> intentionally very low-contrast cream on #FFF4CC
        ed.target = ThemeColorTarget::Accent;
        ed.apply_hex("#FFF9E0").unwrap();
        assert_eq!(ed.preview.accent, RgbColor::new(0xFF, 0xF9, 0xE0));

        // Commit & save must succeed without blocking
        let committed = ed
            .commit_preview()
            .expect("unrestricted commit must succeed");
        assert!(committed.active.allow_low_contrast);
        let saved = ed
            .save_custom_palette("Pastel")
            .expect("unrestricted save must succeed");
        assert_eq!(saved.saved_palettes.len(), 1);
        assert_eq!(
            saved.saved_palettes[0].background,
            RgbColor::new(0xFF, 0xF4, 0xCC)
        );
        assert_eq!(
            saved.saved_palettes[0].accent,
            RgbColor::new(0xFF, 0xF9, 0xE0)
        );

        // Must survive JSON reload cleanly
        let json = serde_json::to_string(&saved).unwrap();
        let reloaded: ThemePreferences = serde_json::from_str(&json).unwrap();
        let ed2 = ThemeEditorState::new(reloaded);
        assert_eq!(ed2.prefs.active.background, RgbColor::new(0xFF, 0xF4, 0xCC));
        assert_eq!(ed2.prefs.active.accent, RgbColor::new(0xFF, 0xF9, 0xE0));
    }
}
