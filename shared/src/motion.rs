//! Centralized cross-platform motion timing, spatial displacement, and reduced-motion rules
//! shared by Harmonia Desktop and Android.

use serde::{Deserialize, Serialize};

/// Tactile button / icon press duration in milliseconds (normal motion).
pub const PRESS_MS: u32 = 110;
/// Pointer hover tint / border / subtle lift duration in milliseconds.
pub const HOVER_MS: u32 = 125;
/// Toggle switch, checkbox, radio, and segmented pill transition duration in milliseconds.
pub const TOGGLE_MS: u32 = 150;
/// Micro state change (focus ring, selection, active indicator) duration in milliseconds.
pub const STATE_MS: u32 = 160;
/// Popover / context menu / dropdown entrance & exit duration in milliseconds.
pub const POPOVER_MS: u32 = 190;
/// Modal dialog entrance & exit duration in milliseconds.
pub const DIALOG_MS: u32 = 210;
/// Card expand / collapse / inline reveal duration in milliseconds.
pub const CARD_EXPAND_MS: u32 = 220;
/// Top-level screen / navigation view transition duration in milliseconds.
pub const SCREEN_MS: u32 = 240;
/// Large panel / queue drawer / sidebar collapse transition duration in milliseconds.
pub const LARGE_PANEL_MS: u32 = 260;
/// Full player expand / collapse sheet transition duration in milliseconds.
pub const PLAYER_EXPAND_MS: u32 = 280;
/// Album / track artwork crossfade transition duration in milliseconds.
pub const ARTWORK_MS: u32 = 290;

/// Small spatial entrance offset (e.g., popovers, chips, inline banners) in logical pixels.
pub const SLIDE_SM_PX: f32 = 8.0;
/// Medium spatial entrance offset (e.g., view transitions, drawers) in logical pixels.
pub const SLIDE_MD_PX: f32 = 16.0;
/// Sheet / player expand travel offset in logical pixels.
pub const SHEET_OFFSET_PX: f32 = 28.0;

/// Reduced-motion durations: spatial travel and scale are disabled (`0.0` / `false`),
/// press feedback is instant (`0ms`), and non-press transitions collapse to short,
/// calm opacity crossfades (`0ms–110ms`).
pub const REDUCED_PRESS_MS: u32 = 0;
pub const REDUCED_HOVER_MS: u32 = 60;
pub const REDUCED_TOGGLE_MS: u32 = 70;
pub const REDUCED_STATE_MS: u32 = 80;
pub const REDUCED_POPOVER_MS: u32 = 90;
pub const REDUCED_DIALOG_MS: u32 = 100;
pub const REDUCED_CARD_EXPAND_MS: u32 = 100;
pub const REDUCED_SCREEN_MS: u32 = 100;
pub const REDUCED_LARGE_PANEL_MS: u32 = 110;
pub const REDUCED_PLAYER_EXPAND_MS: u32 = 110;
pub const REDUCED_ARTWORK_MS: u32 = 110;

/// Resolved motion specification consumed by Desktop and Android UI shells.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MotionSpec {
    pub reduced_motion: bool,
    pub press_ms: u32,
    pub hover_ms: u32,
    pub toggle_ms: u32,
    pub state_ms: u32,
    pub popover_ms: u32,
    pub dialog_ms: u32,
    pub card_expand_ms: u32,
    pub screen_ms: u32,
    pub large_panel_ms: u32,
    pub player_expand_ms: u32,
    pub artwork_ms: u32,
    pub slide_sm_px: f32,
    pub slide_md_px: f32,
    pub sheet_offset_px: f32,
    pub enable_scale: bool,
}

impl Default for MotionSpec {
    fn default() -> Self {
        Self::resolve(false)
    }
}

impl MotionSpec {
    /// Resolves the active motion timings and spatial parameters for the given
    /// effective `reduced_motion` preference.
    pub const fn resolve(reduced_motion: bool) -> Self {
        if reduced_motion {
            Self {
                reduced_motion: true,
                press_ms: REDUCED_PRESS_MS,
                hover_ms: REDUCED_HOVER_MS,
                toggle_ms: REDUCED_TOGGLE_MS,
                state_ms: REDUCED_STATE_MS,
                popover_ms: REDUCED_POPOVER_MS,
                dialog_ms: REDUCED_DIALOG_MS,
                card_expand_ms: REDUCED_CARD_EXPAND_MS,
                screen_ms: REDUCED_SCREEN_MS,
                large_panel_ms: REDUCED_LARGE_PANEL_MS,
                player_expand_ms: REDUCED_PLAYER_EXPAND_MS,
                artwork_ms: REDUCED_ARTWORK_MS,
                slide_sm_px: 0.0,
                slide_md_px: 0.0,
                sheet_offset_px: 0.0,
                enable_scale: false,
            }
        } else {
            Self {
                reduced_motion: false,
                press_ms: PRESS_MS,
                hover_ms: HOVER_MS,
                toggle_ms: TOGGLE_MS,
                state_ms: STATE_MS,
                popover_ms: POPOVER_MS,
                dialog_ms: DIALOG_MS,
                card_expand_ms: CARD_EXPAND_MS,
                screen_ms: SCREEN_MS,
                large_panel_ms: LARGE_PANEL_MS,
                player_expand_ms: PLAYER_EXPAND_MS,
                artwork_ms: ARTWORK_MS,
                slide_sm_px: SLIDE_SM_PX,
                slide_md_px: SLIDE_MD_PX,
                sheet_offset_px: SHEET_OFFSET_PX,
                enable_scale: true,
            }
        }
    }
}

/// Resolves effective reduced-motion state from an optional user override
/// (`None` = follow OS accessibility setting).
pub const fn resolve_reduced_motion(override_opt: Option<bool>, os_reduced_motion: bool) -> bool {
    match override_opt {
        Some(v) => v,
        None => os_reduced_motion,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_motion_spec_matches_canonical_constants() {
        let spec = MotionSpec::resolve(false);
        assert!(!spec.reduced_motion);
        assert_eq!(spec.press_ms, 110);
        assert_eq!(spec.hover_ms, 125);
        assert_eq!(spec.toggle_ms, 150);
        assert_eq!(spec.state_ms, 160);
        assert_eq!(spec.popover_ms, 190);
        assert_eq!(spec.dialog_ms, 210);
        assert_eq!(spec.card_expand_ms, 220);
        assert_eq!(spec.screen_ms, 240);
        assert_eq!(spec.large_panel_ms, 260);
        assert_eq!(spec.player_expand_ms, 280);
        assert_eq!(spec.artwork_ms, 290);
        assert_eq!(spec.slide_sm_px, 8.0);
        assert_eq!(spec.slide_md_px, 16.0);
        assert_eq!(spec.sheet_offset_px, 28.0);
        assert!(spec.enable_scale);
        assert_eq!(MotionSpec::default(), spec);
    }

    #[test]
    fn reduced_motion_spec_disables_spatial_travel_and_scale_and_compresses_timings() {
        let normal = MotionSpec::resolve(false);
        let reduced = MotionSpec::resolve(true);

        assert!(reduced.reduced_motion);
        assert_eq!(reduced.press_ms, 0);
        assert!(reduced.hover_ms <= 110 && reduced.hover_ms < normal.hover_ms);
        assert!(reduced.toggle_ms <= 110 && reduced.toggle_ms < normal.toggle_ms);
        assert!(reduced.state_ms <= 110 && reduced.state_ms < normal.state_ms);
        assert!(reduced.popover_ms <= 110 && reduced.popover_ms < normal.popover_ms);
        assert!(reduced.dialog_ms <= 110 && reduced.dialog_ms < normal.dialog_ms);
        assert!(reduced.card_expand_ms <= 110 && reduced.card_expand_ms < normal.card_expand_ms);
        assert!(reduced.screen_ms <= 110 && reduced.screen_ms < normal.screen_ms);
        assert!(reduced.large_panel_ms <= 110 && reduced.large_panel_ms < normal.large_panel_ms);
        assert!(
            reduced.player_expand_ms <= 110 && reduced.player_expand_ms < normal.player_expand_ms
        );
        assert!(reduced.artwork_ms <= 110 && reduced.artwork_ms < normal.artwork_ms);
        assert_eq!(reduced.slide_sm_px, 0.0);
        assert_eq!(reduced.slide_md_px, 0.0);
        assert_eq!(reduced.sheet_offset_px, 0.0);
        assert!(!reduced.enable_scale);
    }

    #[test]
    fn reduced_motion_override_precedence_works() {
        assert!(!resolve_reduced_motion(None, false));
        assert!(resolve_reduced_motion(None, true));
        assert!(resolve_reduced_motion(Some(true), false));
        assert!(!resolve_reduced_motion(Some(false), true));
    }
}
