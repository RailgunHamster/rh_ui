//! Scoped `.rhss` theme tokens & cross-input navigation/touch contracts for complex widgets.

use crate::style::{UiComputedStyle, parse_css_color};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Normalized gamepad navigation actions shared across complex UI widgets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GamepadNavAction {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Cancel,
    ZoomIn,
    ZoomOut,
    PrevPage,
    NextPage,
}

impl GamepadNavAction {
    /// Parses normalized/lowercase key strings (e.g. `"dpad_up"`, `"gamepad_a"`) into a [`GamepadNavAction`].
    pub fn from_key_str(key_low: &str) -> Option<Self> {
        let normalized = key_low.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "gamepadup" | "dpad_up" | "dpadup" => Some(Self::Up),
            "gamepaddown" | "dpad_down" | "dpaddown" => Some(Self::Down),
            "gamepadleft" | "dpad_left" | "dpadleft" => Some(Self::Left),
            "gamepadright" | "dpad_right" | "dpadright" => Some(Self::Right),
            "gamepadconfirm" | "gamepad_a" | "gamepada" => Some(Self::Confirm),
            "gamepadcancel" | "gamepad_b" | "gamepadb" => Some(Self::Cancel),
            "gamepadzoomin" | "gamepad_rb" | "gamepadrt" => Some(Self::ZoomIn),
            "gamepadzoomout" | "gamepad_lb" | "gamepadlt" => Some(Self::ZoomOut),
            "gamepadprev" | "gamepad_prev" => Some(Self::PrevPage),
            "gamepadnext" | "gamepad_next" => Some(Self::NextPage),
            _ => None,
        }
    }
}

/// Touch gesture payload emitted by touch-capable hosts for canvas widgets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TouchGestureEvent {
    Pinch { cx: f32, cy: f32, scale_factor: f32 },
    Pan { cx: f32, cy: f32, dx: f32, dy: f32 },
    PanEnd { cx: f32, cy: f32, vx: f32, vy: f32 },
}

/// Exponential-decay kinetic pan inertia state for touch flicks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct InertiaState {
    pub vx: f32,
    pub vy: f32,
    pub damping: f32,
}

impl InertiaState {
    pub fn new(vx: f32, vy: f32) -> Self {
        Self {
            vx,
            vy,
            damping: 6.5,
        }
    }

    /// Advances kinetic inertia by `dt` seconds, returning delta `[dx, dy]` or `None` once speed drops below `2.0` px/s.
    pub fn step(&mut self, dt: f32) -> Option<[f32; 2]> {
        if !dt.is_finite() || dt <= 0.0 || !self.vx.is_finite() || !self.vy.is_finite() {
            self.vx = 0.0;
            self.vy = 0.0;
            return None;
        }
        let speed = (self.vx * self.vx + self.vy * self.vy).sqrt();
        if speed < 2.0 {
            self.vx = 0.0;
            self.vy = 0.0;
            return None;
        }
        let dx = self.vx * dt;
        let dy = self.vy * dt;
        let decay = (-self.damping.max(0.0) * dt).exp();
        self.vx *= decay;
        self.vy *= decay;
        Some([dx, dy])
    }
}

/// Resolves a scoped `.rhss` color variable (`style.custom_vars` first, then `:root` `root_vars`).
pub fn resolve_theme_color(
    key: &str,
    style: &UiComputedStyle,
    root_vars: &HashMap<String, String>,
) -> Option<[f32; 4]> {
    let raw = style.custom_vars.get(key).or_else(|| root_vars.get(key))?;
    parse_css_color(raw)
}

/// Resolves a numeric/pixel `.rhss` variable (`style.custom_vars` first, then `:root` `root_vars`).
pub fn resolve_theme_f32(
    key: &str,
    style: &UiComputedStyle,
    root_vars: &HashMap<String, String>,
) -> Option<f32> {
    let raw = style.custom_vars.get(key).or_else(|| root_vars.get(key))?;
    parse_theme_f32(raw)
}

#[inline]
fn parse_theme_f32(raw: &str) -> Option<f32> {
    let s = raw.trim().to_ascii_lowercase();
    let num_str = s.strip_suffix("px").unwrap_or(&s).trim();
    num_str.parse::<f32>().ok().filter(|v| v.is_finite())
}

#[inline]
fn resolve_scoped_color(key: &str, style: &UiComputedStyle) -> Option<[f32; 4]> {
    style
        .custom_vars
        .get(key)
        .and_then(|raw| parse_css_color(raw))
}

#[inline]
fn resolve_root_color(key: &str, root_vars: &HashMap<String, String>) -> Option<[f32; 4]> {
    root_vars.get(key).and_then(|raw| parse_css_color(raw))
}

#[inline]
fn resolve_scoped_f32(key: &str, style: &UiComputedStyle) -> Option<f32> {
    style
        .custom_vars
        .get(key)
        .and_then(|raw| parse_theme_f32(raw))
}

#[inline]
fn resolve_root_f32(key: &str, root_vars: &HashMap<String, String>) -> Option<f32> {
    root_vars.get(key).and_then(|raw| parse_theme_f32(raw))
}

#[inline]
fn resolve_font_size_with_fallback(
    key: &str,
    style: &UiComputedStyle,
    root_vars: &HashMap<String, String>,
    default_fs: f32,
    min_fs: f32,
    max_fs: f32,
) -> f32 {
    if let Some(v) = resolve_scoped_f32(key, style) {
        return v.clamp(min_fs, max_fs);
    }
    if style.font_size_explicit || (style.font_size - 16.0).abs() > 0.01 {
        return style.font_size.clamp(min_fs, max_fs);
    }
    if let Some(v) = resolve_root_f32(key, root_vars) {
        return v.clamp(min_fs, max_fs);
    }
    default_fs
}

/// Scoped visual theme for `<NodeGraphCanvas>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeGraphTheme {
    pub bg: [f32; 4],
    pub grid_minor: [f32; 4],
    pub card_bg: [f32; 4],
    pub card_border: [f32; 4],
    pub selected_border: [f32; 4],
    pub text_primary: [f32; 4],
    pub text_dim: [f32; 4],
    pub minimap_bg: [f32; 4],
    pub minimap_border: [f32; 4],
    pub font_size: f32,
}

impl NodeGraphTheme {
    pub fn from_dark(dark: bool) -> Self {
        if dark {
            Self {
                bg: [0.075, 0.090, 0.118, 0.96],
                grid_minor: [1.0, 1.0, 1.0, 0.055],
                card_bg: [0.13, 0.15, 0.19, 0.95],
                card_border: [1.0, 1.0, 1.0, 0.16],
                selected_border: [0.23, 0.51, 0.97, 0.98],
                text_primary: [0.92, 0.95, 0.99, 1.0],
                text_dim: [0.72, 0.78, 0.86, 0.92],
                minimap_bg: [0.05, 0.06, 0.09, 0.84],
                minimap_border: [1.0, 1.0, 1.0, 0.16],
                font_size: 11.0,
            }
        } else {
            Self {
                bg: [0.925, 0.938, 0.960, 0.96],
                grid_minor: [0.08, 0.12, 0.20, 0.075],
                card_bg: [0.98, 0.99, 1.0, 0.96],
                card_border: [0.10, 0.14, 0.24, 0.20],
                selected_border: [0.23, 0.51, 0.97, 0.98],
                text_primary: [0.09, 0.12, 0.18, 1.0],
                text_dim: [0.26, 0.32, 0.42, 0.92],
                minimap_bg: [0.05, 0.06, 0.09, 0.84],
                minimap_border: [1.0, 1.0, 1.0, 0.16],
                font_size: 11.0,
            }
        }
    }

    pub fn from_style(
        style: &UiComputedStyle,
        root_vars: &HashMap<String, String>,
        dark: bool,
    ) -> Self {
        let base = Self::from_dark(dark);
        Self {
            bg: resolve_scoped_color("--graph-bg", style)
                .or_else(|| (style.background_color[3] > 0.01).then_some(style.background_color))
                .or_else(|| resolve_root_color("--graph-bg", root_vars))
                .unwrap_or(base.bg),
            grid_minor: resolve_theme_color("--graph-grid", style, root_vars)
                .unwrap_or(base.grid_minor),
            card_bg: resolve_theme_color("--graph-card-bg", style, root_vars)
                .unwrap_or(base.card_bg),
            card_border: resolve_scoped_color("--graph-card-border", style)
                .or_else(|| (style.border_color[3] > 0.01).then_some(style.border_color))
                .or_else(|| resolve_root_color("--graph-card-border", root_vars))
                .unwrap_or(base.card_border),
            selected_border: resolve_theme_color("--graph-selected-border", style, root_vars)
                .unwrap_or(base.selected_border),
            text_primary: resolve_theme_color("--graph-text", style, root_vars)
                .unwrap_or(base.text_primary),
            text_dim: resolve_theme_color("--graph-text-dim", style, root_vars)
                .unwrap_or(base.text_dim),
            minimap_bg: resolve_theme_color("--graph-minimap-bg", style, root_vars)
                .unwrap_or(base.minimap_bg),
            minimap_border: resolve_theme_color("--graph-minimap-border", style, root_vars)
                .unwrap_or(base.minimap_border),
            font_size: resolve_font_size_with_fallback(
                "--graph-font-size",
                style,
                root_vars,
                base.font_size,
                8.0,
                28.0,
            ),
        }
    }
}

/// Scoped visual theme for `<TimelineCanvas>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimelineTheme {
    pub bg: [f32; 4],
    pub header_bg: [f32; 4],
    pub row_even: [f32; 4],
    pub row_odd: [f32; 4],
    pub tick: [f32; 4],
    pub playhead: [f32; 4],
    pub text_hi: [f32; 4],
    pub text_dim: [f32; 4],
    pub font_size: f32,
}

impl TimelineTheme {
    pub fn from_dark(dark: bool) -> Self {
        if dark {
            Self {
                bg: [0.08, 0.095, 0.125, 0.96],
                header_bg: [0.11, 0.13, 0.17, 0.98],
                row_even: [0.09, 0.11, 0.145, 0.90],
                row_odd: [0.105, 0.125, 0.165, 0.90],
                tick: [1.0, 1.0, 1.0, 0.22],
                playhead: [0.96, 0.30, 0.34, 0.98],
                text_hi: [0.92, 0.95, 0.99, 1.0],
                text_dim: [0.68, 0.74, 0.84, 0.90],
                font_size: 11.0,
            }
        } else {
            Self {
                bg: [0.94, 0.95, 0.97, 0.96],
                header_bg: [0.89, 0.91, 0.94, 0.98],
                row_even: [0.96, 0.97, 0.985, 0.92],
                row_odd: [0.92, 0.935, 0.96, 0.92],
                tick: [0.1, 0.14, 0.22, 0.25],
                playhead: [0.96, 0.30, 0.34, 0.98],
                text_hi: [0.09, 0.12, 0.18, 1.0],
                text_dim: [0.30, 0.36, 0.45, 0.90],
                font_size: 11.0,
            }
        }
    }

    pub fn from_style(
        style: &UiComputedStyle,
        root_vars: &HashMap<String, String>,
        dark: bool,
    ) -> Self {
        let base = Self::from_dark(dark);
        Self {
            bg: resolve_scoped_color("--timeline-bg", style)
                .or_else(|| (style.background_color[3] > 0.01).then_some(style.background_color))
                .or_else(|| resolve_root_color("--timeline-bg", root_vars))
                .unwrap_or(base.bg),
            header_bg: resolve_theme_color("--timeline-header-bg", style, root_vars)
                .unwrap_or(base.header_bg),
            row_even: resolve_theme_color("--timeline-row-even", style, root_vars)
                .unwrap_or(base.row_even),
            row_odd: resolve_theme_color("--timeline-row-odd", style, root_vars)
                .unwrap_or(base.row_odd),
            tick: resolve_theme_color("--timeline-tick", style, root_vars).unwrap_or(base.tick),
            playhead: resolve_theme_color("--timeline-playhead", style, root_vars)
                .unwrap_or(base.playhead),
            text_hi: resolve_theme_color("--timeline-text", style, root_vars)
                .unwrap_or(base.text_hi),
            text_dim: resolve_theme_color("--timeline-text-dim", style, root_vars)
                .unwrap_or(base.text_dim),
            font_size: resolve_font_size_with_fallback(
                "--timeline-font-size",
                style,
                root_vars,
                base.font_size,
                8.0,
                28.0,
            ),
        }
    }
}

/// Scoped visual theme for `<CurveEditor>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveEditorTheme {
    pub bg: [f32; 4],
    pub grid: [f32; 4],
    pub axis: [f32; 4],
    pub text_dim: [f32; 4],
    pub selected_key: [f32; 4],
    pub font_size: f32,
}

impl CurveEditorTheme {
    pub fn from_dark(dark: bool) -> Self {
        if dark {
            Self {
                bg: [0.07, 0.085, 0.115, 0.97],
                grid: [1.0, 1.0, 1.0, 0.06],
                axis: [1.0, 1.0, 1.0, 0.22],
                text_dim: [0.68, 0.74, 0.84, 0.90],
                selected_key: [1.0, 0.86, 0.28, 1.0],
                font_size: 10.0,
            }
        } else {
            Self {
                bg: [0.95, 0.96, 0.98, 0.97],
                grid: [0.1, 0.14, 0.22, 0.08],
                axis: [0.1, 0.14, 0.22, 0.25],
                text_dim: [0.30, 0.36, 0.45, 0.90],
                selected_key: [1.0, 0.86, 0.28, 1.0],
                font_size: 10.0,
            }
        }
    }

    pub fn from_style(
        style: &UiComputedStyle,
        root_vars: &HashMap<String, String>,
        dark: bool,
    ) -> Self {
        let base = Self::from_dark(dark);
        Self {
            bg: resolve_scoped_color("--curve-bg", style)
                .or_else(|| (style.background_color[3] > 0.01).then_some(style.background_color))
                .or_else(|| resolve_root_color("--curve-bg", root_vars))
                .unwrap_or(base.bg),
            grid: resolve_theme_color("--curve-grid", style, root_vars).unwrap_or(base.grid),
            axis: resolve_theme_color("--curve-axis", style, root_vars).unwrap_or(base.axis),
            text_dim: resolve_theme_color("--curve-text", style, root_vars)
                .unwrap_or(base.text_dim),
            selected_key: resolve_theme_color("--curve-selected-key", style, root_vars)
                .unwrap_or(base.selected_key),
            font_size: resolve_font_size_with_fallback(
                "--curve-font-size",
                style,
                root_vars,
                base.font_size,
                8.0,
                28.0,
            ),
        }
    }
}

/// Scoped visual theme for `<ColorRamp>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorRampTheme {
    pub bg: [f32; 4],
    pub border: [f32; 4],
    pub selected_stop: [f32; 4],
    pub stop_border: [f32; 4],
}

impl ColorRampTheme {
    pub fn from_dark(dark: bool) -> Self {
        if dark {
            Self {
                bg: [0.11, 0.13, 0.17, 0.94],
                border: [1.0, 1.0, 1.0, 0.22],
                selected_stop: [0.23, 0.65, 1.0, 1.0],
                stop_border: [0.95, 0.97, 1.0, 0.85],
            }
        } else {
            Self {
                bg: [0.90, 0.92, 0.95, 0.94],
                border: [0.1, 0.14, 0.22, 0.25],
                selected_stop: [0.23, 0.65, 1.0, 1.0],
                stop_border: [0.95, 0.97, 1.0, 0.85],
            }
        }
    }

    pub fn from_style(
        style: &UiComputedStyle,
        root_vars: &HashMap<String, String>,
        dark: bool,
    ) -> Self {
        let base = Self::from_dark(dark);
        Self {
            bg: resolve_scoped_color("--ramp-bg", style)
                .or_else(|| (style.background_color[3] > 0.01).then_some(style.background_color))
                .or_else(|| resolve_root_color("--ramp-bg", root_vars))
                .unwrap_or(base.bg),
            border: resolve_scoped_color("--ramp-border", style)
                .or_else(|| (style.border_color[3] > 0.01).then_some(style.border_color))
                .or_else(|| resolve_root_color("--ramp-border", root_vars))
                .unwrap_or(base.border),
            selected_stop: resolve_theme_color("--ramp-selected-stop", style, root_vars)
                .unwrap_or(base.selected_stop),
            stop_border: resolve_theme_color("--ramp-stop-border", style, root_vars)
                .unwrap_or(base.stop_border),
        }
    }
}

/// Scoped visual theme for `<CodeEditor>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodeEditorTheme {
    pub bg: [f32; 4],
    pub gutter_bg: [f32; 4],
    pub line_num: [f32; 4],
    pub selection: [f32; 4],
    pub plain: [f32; 4],
    pub keyword: [f32; 4],
    pub ty: [f32; 4],
    pub string: [f32; 4],
    pub number: [f32; 4],
    pub comment: [f32; 4],
    pub operator: [f32; 4],
    pub attribute: [f32; 4],
    pub tag: [f32; 4],
    pub function: [f32; 4],
}

impl CodeEditorTheme {
    pub fn from_dark(dark: bool) -> Self {
        if dark {
            Self {
                bg: [0.075, 0.088, 0.118, 0.98],
                gutter_bg: [0.095, 0.112, 0.148, 0.98],
                line_num: [0.48, 0.56, 0.68, 0.90],
                selection: [0.18, 0.48, 0.92, 0.40],
                plain: [0.86, 0.90, 0.96, 1.0],
                keyword: [0.78, 0.56, 0.96, 1.0],
                ty: [0.32, 0.80, 0.92, 1.0],
                string: [0.60, 0.86, 0.52, 1.0],
                number: [0.92, 0.72, 0.44, 1.0],
                comment: [0.48, 0.56, 0.66, 0.90],
                operator: [0.64, 0.78, 0.92, 1.0],
                attribute: [0.96, 0.82, 0.45, 1.0],
                tag: [0.92, 0.46, 0.54, 1.0],
                function: [0.42, 0.72, 0.98, 1.0],
            }
        } else {
            Self {
                bg: [0.96, 0.97, 0.99, 0.98],
                gutter_bg: [0.91, 0.93, 0.96, 0.98],
                line_num: [0.42, 0.48, 0.58, 0.90],
                selection: [0.18, 0.48, 0.92, 0.40],
                plain: [0.12, 0.15, 0.22, 1.0],
                keyword: [0.52, 0.16, 0.72, 1.0],
                ty: [0.06, 0.48, 0.62, 1.0],
                string: [0.14, 0.52, 0.22, 1.0],
                number: [0.70, 0.36, 0.08, 1.0],
                comment: [0.44, 0.50, 0.58, 0.90],
                operator: [0.24, 0.36, 0.52, 1.0],
                attribute: [0.66, 0.44, 0.05, 1.0],
                tag: [0.72, 0.16, 0.24, 1.0],
                function: [0.10, 0.38, 0.78, 1.0],
            }
        }
    }

    pub fn from_style(
        style: &UiComputedStyle,
        root_vars: &HashMap<String, String>,
        dark: bool,
    ) -> Self {
        let base = Self::from_dark(dark);
        Self {
            bg: resolve_scoped_color("--code-bg", style)
                .or_else(|| (style.background_color[3] > 0.01).then_some(style.background_color))
                .or_else(|| resolve_root_color("--code-bg", root_vars))
                .unwrap_or(base.bg),
            gutter_bg: resolve_theme_color("--code-gutter-bg", style, root_vars)
                .unwrap_or(base.gutter_bg),
            line_num: resolve_theme_color("--code-line-num", style, root_vars)
                .unwrap_or(base.line_num),
            selection: resolve_theme_color("--code-selection", style, root_vars)
                .unwrap_or(base.selection),
            plain: resolve_theme_color("--code-plain", style, root_vars).unwrap_or(base.plain),
            keyword: resolve_theme_color("--code-keyword", style, root_vars)
                .unwrap_or(base.keyword),
            ty: resolve_theme_color("--code-type", style, root_vars).unwrap_or(base.ty),
            string: resolve_theme_color("--code-string", style, root_vars).unwrap_or(base.string),
            number: resolve_theme_color("--code-number", style, root_vars).unwrap_or(base.number),
            comment: resolve_theme_color("--code-comment", style, root_vars)
                .unwrap_or(base.comment),
            operator: resolve_theme_color("--code-operator", style, root_vars)
                .unwrap_or(base.operator),
            attribute: resolve_theme_color("--code-attribute", style, root_vars)
                .unwrap_or(base.attribute),
            tag: resolve_theme_color("--code-tag", style, root_vars).unwrap_or(base.tag),
            function: resolve_theme_color("--code-function", style, root_vars)
                .unwrap_or(base.function),
        }
    }
}

/// Scoped visual theme for `<VirtualTreeDataGrid>` / `<TreeDataGrid>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeGridTheme {
    pub header_bg: [f32; 4],
    pub header_text: [f32; 4],
    pub row_even: [f32; 4],
    pub row_odd: [f32; 4],
    pub row_selected: [f32; 4],
    pub row_hover: [f32; 4],
    pub text_primary: [f32; 4],
    pub text_secondary: [f32; 4],
    pub accent: [f32; 4],
    pub font_size: f32,
}

impl TreeGridTheme {
    pub fn from_dark(dark: bool) -> Self {
        if dark {
            Self {
                header_bg: [0.129, 0.129, 0.129, 1.0],
                header_text: [0.75, 0.75, 0.75, 1.0],
                row_even: [0.0, 0.0, 0.0, 0.0],
                row_odd: [0.0, 0.0, 0.0, 0.0],
                row_selected: [0.2863, 0.2863, 0.2863, 1.0],
                row_hover: [1.0, 1.0, 1.0, 0.05],
                text_primary: [0.88, 0.88, 0.88, 1.0],
                text_secondary: [0.56, 0.56, 0.56, 0.90],
                accent: [0.23, 0.51, 0.97, 1.0],
                font_size: 12.0,
            }
        } else {
            Self {
                header_bg: [0.87, 0.87, 0.87, 1.0],
                header_text: [0.18, 0.18, 0.18, 1.0],
                row_even: [0.0, 0.0, 0.0, 0.0],
                row_odd: [0.0, 0.0, 0.0, 0.0],
                row_selected: [0.78, 0.84, 0.94, 1.0],
                row_hover: [0.0, 0.0, 0.0, 0.05],
                text_primary: [0.10, 0.13, 0.19, 1.0],
                text_secondary: [0.36, 0.36, 0.36, 0.90],
                accent: [0.23, 0.51, 0.97, 1.0],
                font_size: 12.0,
            }
        }
    }

    pub fn from_style(
        style: &UiComputedStyle,
        root_vars: &HashMap<String, String>,
        dark: bool,
    ) -> Self {
        let base = Self::from_dark(dark);
        Self {
            header_bg: resolve_theme_color("--tree-header-bg", style, root_vars)
                .unwrap_or(base.header_bg),
            header_text: resolve_theme_color("--tree-header-text", style, root_vars)
                .unwrap_or(base.header_text),
            row_even: resolve_theme_color("--tree-row-even", style, root_vars)
                .unwrap_or(base.row_even),
            row_odd: resolve_theme_color("--tree-row-odd", style, root_vars)
                .unwrap_or(base.row_odd),
            row_selected: resolve_theme_color("--tree-row-selected", style, root_vars)
                .unwrap_or(base.row_selected),
            row_hover: resolve_theme_color("--tree-row-hover", style, root_vars)
                .unwrap_or(base.row_hover),
            text_primary: resolve_theme_color("--tree-text", style, root_vars)
                .unwrap_or(base.text_primary),
            text_secondary: resolve_theme_color("--tree-text-dim", style, root_vars)
                .unwrap_or(base.text_secondary),
            accent: resolve_theme_color("--tree-accent", style, root_vars).unwrap_or(base.accent),
            font_size: resolve_font_size_with_fallback(
                "--tree-font-size",
                style,
                root_vars,
                base.font_size,
                9.0,
                28.0,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code_editor::{CodeEditorState, CodeLanguage, CodeTokenKind};
    use crate::color_ramp::ColorRampState;
    use crate::curve_editor::CurveEditorState;
    use crate::node_graph_canvas::{GraphNode, GraphPin, NodeGraphState};
    use crate::style::{NodePseudoState, RhssStylesheet, StyleMediaEnv};
    use crate::timeline_canvas::{
        TimelineKeyframe, TimelineState, TimelineTrack, TimelineTrackKind,
    };
    use crate::tree_data_grid::{
        TreeCellValue, TreeColumnSpec, TreeColumnWidth, VirtualTreeDataGrid,
    };

    #[test]
    fn scoped_rhss_vars_do_not_leak_globally_and_resolve_in_themes() {
        let rhss = r#"
        :root {
            --accent: #00FF88;
            --graph-font-size: 13px;
        }
        .graph-a {
            --graph-bg: #112233;
            --graph-selected-border: var(--accent);
        }
        .graph-b {
            background: #223344;
            border: 1px solid #445566;
            font-size: 15px;
        }
        "#;
        let sheet = RhssStylesheet::parse(rhss);
        assert_eq!(
            sheet.variables.get("--accent").map(String::as_str),
            Some("#00FF88")
        );
        assert!(!sheet.variables.contains_key("--graph-bg"));
        assert!(!sheet.variables.contains_key("--graph-selected-border"));

        let env = StyleMediaEnv::default();
        let pseudo = NodePseudoState::default();
        let style_a = sheet.resolve_style(
            "NodeGraphCanvas",
            "ga",
            &["graph-a".into()],
            Some("--graph-grid: #abcdef;"),
            &pseudo,
            &env,
        );
        let style_b = sheet.resolve_style(
            "NodeGraphCanvas",
            "gb",
            &["graph-b".into()],
            None,
            &pseudo,
            &env,
        );

        let theme_a = NodeGraphTheme::from_style(&style_a, &sheet.variables, true);
        let theme_b = NodeGraphTheme::from_style(&style_b, &sheet.variables, true);

        assert!((theme_a.bg[2] - (0x33 as f32 / 255.0)).abs() < 0.01);
        assert!((theme_a.selected_border[1] - 1.0).abs() < 0.01);
        assert!((theme_a.grid_minor[0] - (0xab as f32 / 255.0)).abs() < 0.01);
        assert!((theme_a.font_size - 13.0).abs() < 0.01);

        // graph-b does not inherit --graph-bg from graph-a, falls back to style.background_color/border_color/font_size
        assert!((theme_b.bg[0] - (0x22 as f32 / 255.0)).abs() < 0.01);
        assert!((theme_b.card_border[0] - (0x44 as f32 / 255.0)).abs() < 0.01);
        assert!((theme_b.font_size - 15.0).abs() < 0.01);
    }

    #[test]
    fn gamepad_nav_action_touch_gesture_and_inertia_work() {
        assert_eq!(
            GamepadNavAction::from_key_str("dpad_up"),
            Some(GamepadNavAction::Up)
        );
        assert_eq!(
            GamepadNavAction::from_key_str("gamepad_a"),
            Some(GamepadNavAction::Confirm)
        );
        assert_eq!(
            GamepadNavAction::from_key_str("gamepad_b"),
            Some(GamepadNavAction::Cancel)
        );
        assert_eq!(
            GamepadNavAction::from_key_str("gamepad_rb"),
            Some(GamepadNavAction::ZoomIn)
        );
        assert_eq!(
            GamepadNavAction::from_key_str("gamepad_lb"),
            Some(GamepadNavAction::ZoomOut)
        );
        assert_eq!(
            GamepadNavAction::from_key_str("gamepad_prev"),
            Some(GamepadNavAction::PrevPage)
        );
        assert_eq!(
            GamepadNavAction::from_key_str("gamepad_next"),
            Some(GamepadNavAction::NextPage)
        );
        assert_eq!(GamepadNavAction::from_key_str("unknown"), None);

        let evt = TouchGestureEvent::PanEnd {
            cx: 100.0,
            cy: 200.0,
            vx: 300.0,
            vy: -150.0,
        };
        let json = serde_json::to_string(&evt).unwrap();
        assert!(json.contains(r#""kind":"pan_end""#));
        let roundtrip: TouchGestureEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip, evt);

        let mut inertia = InertiaState::new(100.0, 0.0);
        let d0 = inertia.step(0.016).expect("initial velocity > 2.0");
        assert!(d0[0] > 1.0);
        for _ in 0..100 {
            let _ = inertia.step(0.05);
        }
        assert!(inertia.step(0.016).is_none());
    }

    #[test]
    fn widgets_themed_render_gamepad_and_touch_methods_work() {
        let rect = [0.0, 0.0, 640.0, 360.0];

        // 1. NodeGraphState: has_node_template skips default header + title
        let mut graph = NodeGraphState::new("g");
        graph.add_node(GraphNode {
            id: "n1".into(),
            title: "DefaultTitle".into(),
            pos: [40.0, 40.0],
            inputs: vec![GraphPin {
                id: "in".into(),
                name: "In".into(),
                kind: "float".into(),
                color: [1.0; 4],
            }],
            ..Default::default()
        });
        graph.add_node(GraphNode {
            id: "n2".into(),
            title: "NodeTwo".into(),
            pos: [280.0, 40.0],
            ..Default::default()
        });
        let ng_theme = NodeGraphTheme::from_dark(true);
        let mut verts = Vec::new();
        let labels_default = graph.build_vector_geometry_themed(rect, &ng_theme, &mut verts);
        assert!(labels_default.iter().any(|l| l.0 == "DefaultTitle"));
        verts.clear();
        let labels_tpl =
            graph.build_vector_geometry_themed_with_options(rect, &ng_theme, true, &mut verts);
        assert!(!labels_tpl.iter().any(|l| l.0 == "DefaultTitle"));
        assert!(labels_tpl.iter().any(|l| l.0 == "In"));

        let nav1 = graph.handle_gamepad_nav(rect, GamepadNavAction::Right);
        assert_eq!(nav1, vec!["ui.graph.select:g:n1"]);
        let nav2 = graph.handle_gamepad_nav(rect, GamepadNavAction::Right);
        assert_eq!(nav2, vec!["ui.graph.select:g:n2"]);
        let pz = graph.handle_pinch_zoom(rect, 320.0, 180.0, 1.25);
        assert!(pz.starts_with("ui.graph.zoom:g:"));
        let tp = graph.handle_touch_pan(12.0, -8.0);
        assert!(tp.starts_with("ui.graph.pan:g:"));

        // 2. TimelineState
        let mut tl = TimelineState::new("tl");
        tl.tracks.push(TimelineTrack {
            id: "t0".into(),
            name: "Track0".into(),
            kind: TimelineTrackKind::Property,
            keyframes: vec![TimelineKeyframe {
                id: "k0".into(),
                time_s: 1.5,
                label: "".into(),
                selected: false,
            }],
            ..Default::default()
        });
        let tl_theme = TimelineTheme::from_dark(true);
        verts.clear();
        let _ = tl.build_vector_geometry_themed(rect, &tl_theme, &mut verts);
        assert!(!verts.is_empty());
        assert!(
            tl.handle_gamepad_nav(rect, GamepadNavAction::Right)[0]
                .starts_with("ui.timeline.scrub:tl:")
        );
        assert!(
            tl.handle_pinch_zoom(rect, 300.0, 1.2)
                .starts_with("ui.timeline.zoom:tl:")
        );
        assert!(
            tl.handle_touch_pan(20.0, 0.0)
                .starts_with("ui.timeline.pan:tl:")
        );

        // 3. CurveEditorState
        let mut curve = CurveEditorState::with_default_channel("cv");
        let cv_theme = CurveEditorTheme::from_dark(true);
        verts.clear();
        let _ = curve.build_vector_geometry_themed(rect, &cv_theme, &mut verts);
        assert!(!verts.is_empty());
        assert!(
            curve.handle_gamepad_nav(rect, GamepadNavAction::Right)[0]
                .starts_with("ui.curve.select:cv:")
        );
        assert!(
            curve
                .handle_pinch_zoom(rect, 320.0, 180.0, 1.2)
                .starts_with("ui.curve.zoom:cv:")
        );
        assert!(
            curve
                .handle_touch_pan(15.0, -10.0)
                .starts_with("ui.curve.pan:cv:")
        );

        // 4. ColorRampState
        let mut ramp = ColorRampState::new("rmp");
        let rmp_theme = ColorRampTheme::from_dark(true);
        verts.clear();
        ramp.build_vector_geometry_themed([0.0, 0.0, 300.0, 48.0], &rmp_theme, &mut verts);
        assert!(!verts.is_empty());
        let r_ev = ramp.handle_gamepad_nav(GamepadNavAction::Right);
        assert!(r_ev[0].starts_with("ui.ramp.changed:rmp:"));

        // 5. CodeEditorState
        let ce = CodeEditorState::new("ce", CodeLanguage::CSharp, "public class Foo {}");
        let ce_theme = CodeEditorTheme::from_dark(true);
        assert_eq!(
            CodeTokenKind::Keyword.color_themed(&ce_theme),
            ce_theme.keyword
        );
        assert!(
            CodeTokenKind::Keyword
                .hex_rgb_themed(&ce_theme)
                .starts_with('#')
        );
        verts.clear();
        ce.build_vector_geometry_themed(rect, &ce_theme, &mut verts);
        assert!(!verts.is_empty());
    }

    #[test]
    fn tree_data_grid_from_json_dto_and_gamepad_nav() {
        let dto_json = r#"{
            "id": "scene_tree",
            "columns": [
                { "id": "name", "title": "Name", "width": { "Proportional": 1.0 } },
                { "id": "count", "title": "Count", "width": { "FixedPx": 80.0 }, "sortable": true }
            ],
            "row_height": 24.0,
            "header_height": 26.0,
            "nodes": [
                { "id": 0, "parent": null, "semantic_id": "root", "expanded": false, "selected": true, "cells": ["Root", 42], "meta": { "tag": "world" } },
                { "id": 1, "parent": 0, "semantic_id": "child_a", "expanded": false, "cells": ["ChildA", true] }
            ]
        }"#;
        let mut grid = VirtualTreeDataGrid::from_json_str("fallback", dto_json).unwrap();
        assert_eq!(grid.id, "scene_tree");
        assert_eq!(grid.total_node_count(), 2);
        assert_eq!(grid.selected_node(), Some(0));
        assert_eq!(
            grid.node(0).unwrap().meta.get("tag").map(String::as_str),
            Some("world")
        );
        assert_eq!(grid.node(1).unwrap().cells[1], TreeCellValue::Bool(true));

        // Right expands collapsed root, Right again enters first child, Confirm emits ui.tree.activate
        let ev1 = grid.handle_gamepad_nav(GamepadNavAction::Right);
        assert_eq!(ev1, vec!["ui.treegrid.toggle:scene_tree:0"]);
        let ev2 = grid.handle_gamepad_nav(GamepadNavAction::Right);
        assert_eq!(ev2, vec!["ui.treegrid.select:scene_tree:1"]);
        let ev3 = grid.handle_gamepad_nav(GamepadNavAction::Confirm);
        assert_eq!(ev3, vec!["ui.tree.activate:scene_tree:1"]);

        // Native VirtualTreeDataGrid serde JSON roundtrip
        let mut native = VirtualTreeDataGrid::new(
            "native_id",
            vec![TreeColumnSpec {
                id: "col".into(),
                title: "Col".into(),
                width: TreeColumnWidth::FixedPx(120.0),
                min_px: 24.0,
                sortable: true,
                align: "left".into(),
            }],
        );
        native.add_node(None, "n0", true, vec![TreeCellValue::Text("Hello".into())]);
        let native_json = serde_json::to_string(&native).unwrap();
        let parsed_native = VirtualTreeDataGrid::from_json_str("fallback", &native_json).unwrap();
        assert_eq!(parsed_native.id, "native_id");
        assert_eq!(parsed_native.total_node_count(), 1);
    }
}
