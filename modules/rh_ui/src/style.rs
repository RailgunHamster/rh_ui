//! Complete `.rhss` plain-text stylesheet parser & resolver for RHEngine Universal UI.
//! Supports Flex/Grid/Block/None, Relative/Absolute positioning, `%` / `px` / `fr`,
//! `:hover`/`:active`/`:focus`/`:disabled` pseudo-classes, CSS variables (`--*`, `var()`),
//! `env(safe-area-inset-*)`, `@media` queries, SDF styling (radius, 45° chamfer, gradients,
//! shadows, emissive bloom), Retainer layers, Dual-Kawase backdrop-blur, custom Slang
//! UI materials, 4x4 transforms, non-rectangular hit shapes, and damped springs.

use rh_text::FontFamilyKind;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use taffy::prelude as tf;
pub(crate) mod prepared;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UiDisplay {
    #[default]
    Flex,
    Grid,
    Block,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UiPosition {
    #[default]
    Relative,
    Absolute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UiOverflow {
    #[default]
    Visible,
    Hidden,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum UiBlendMode {
    #[default]
    Normal,
    PremultipliedAlpha,
    Additive,
    Multiply,
    Screen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UiLayerMode {
    #[default]
    Normal,
    Retainer,
}

/// CSS `writing-mode` controlling horizontal (`horizontal-tb`) vs East-Asian vertical (`vertical-rl`) text layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WritingMode {
    #[default]
    HorizontalTb,
    VerticalRl,
}

/// First-class `D24S8` hardware stencil operation (`UI2-02`) for zero-RT 2.5D break-frame cards & masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum UiStencilOp {
    #[default]
    None,
    Write,
    Inc,
    Dec,
    TestEq,
    TestLe,
    TestGe,
    TestNeq,
    /// A backend draw for a disjoint group of accepted eight-bit stencil values.
    MaskedEqual {
        mask: u8,
        change: UiStencilMutation,
    },
    /// Index into the current display packet's disjoint stencil draws.
    Program(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UiStencilMutation {
    Keep,
    Invert(u8),
    Increment,
    Decrement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UiStencilState {
    pub op: UiStencilOp,
    pub ref_val: u8,
    pub color_write: bool,
}

impl Default for UiStencilState {
    fn default() -> Self {
        Self {
            op: UiStencilOp::None,
            ref_val: 0,
            color_write: true,
        }
    }
}

impl UiStencilState {
    pub fn is_active(self) -> bool {
        self.op != UiStencilOp::None || !self.color_write
    }
}

/// Normalizes an effective DPI scale factor into the supported `[0.5, 4.0]` range.
#[inline]
pub fn normalize_dpi_scale(dpi_scale: f32) -> f32 {
    if dpi_scale.is_finite() {
        dpi_scale.clamp(0.5, 4.0)
    } else {
        1.0
    }
}

/// Snaps a logical DP coordinate or extent to the nearest physical pixel boundary.
#[inline]
pub fn snap_dp_to_physical_px(v: f32, dpi_scale: f32) -> f32 {
    let s = normalize_dpi_scale(dpi_scale);
    (v * s).round() / s
}

/// Snaps a positive stroke/border/separator thickness in logical DP to at least 1 physical pixel.
#[inline]
pub fn snap_stroke_dp(v: f32, dpi_scale: f32) -> f32 {
    if v <= 0.001 {
        return 0.0;
    }
    let s = normalize_dpi_scale(dpi_scale);
    (v * s).round().max(1.0) / s
}

/// Snaps a `[x, y, w, h]` rectangle by quantizing both edges `[x0, y0]` and `[x1, y1]` to physical pixels.
#[inline]
pub fn snap_rect_dp(rect: [f32; 4], dpi_scale: f32) -> [f32; 4] {
    let s = normalize_dpi_scale(dpi_scale);
    let x0 = (rect[0] * s).round() / s;
    let y0 = (rect[1] * s).round() / s;
    let x1 = ((rect[0] + rect[2]) * s).round() / s;
    let y1 = ((rect[1] + rect[3]) * s).round() / s;
    let min_px = 1.0 / s;
    [
        x0,
        y0,
        if rect[2] > 0.001 {
            (x1 - x0).max(min_px)
        } else {
            0.0
        },
        if rect[3] > 0.001 {
            (y1 - y0).max(min_px)
        } else {
            0.0
        },
    ]
}

/// Snaps a `[x, y, w, h]` rectangle with position-invariant quantized width and height.
/// Ideal for fixed-size icons, checkboxes, radio discs, and hairline separators.
#[inline]
pub fn snap_size_rect_dp(rect: [f32; 4], dpi_scale: f32) -> [f32; 4] {
    let s = normalize_dpi_scale(dpi_scale);
    let x = (rect[0] * s).round() / s;
    let y = (rect[1] * s).round() / s;
    let w = if rect[2] > 0.001 {
        (rect[2] * s).round().max(1.0) / s
    } else {
        0.0
    };
    let h = if rect[3] > 0.001 {
        (rect[3] * s).round().max(1.0) / s
    } else {
        0.0
    };
    [x, y, w, h]
}

/// Snaps popup bounds to physical pixels and clamps strictly inside `[0, viewport_w] x [0, viewport_h]`.
#[allow(clippy::too_many_arguments)]
pub fn clamp_and_snap_popup_rect(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    margin_x: f32,
    margin_y: f32,
    viewport_w: f32,
    viewport_h: f32,
    dpi_scale: f32,
) -> [f32; 4] {
    let s = normalize_dpi_scale(dpi_scale);
    let inv_s = 1.0 / s;
    let max_vp_w = ((viewport_w.max(1.0) * s).floor() * inv_s).max(inv_s);
    let max_vp_h = ((viewport_h.max(1.0) * s).floor() * inv_s).max(inv_s);
    let sw = snap_dp_to_physical_px(w.max(inv_s), s).clamp(inv_s, max_vp_w);
    let sh = snap_dp_to_physical_px(h.max(inv_s), s).clamp(inv_s, max_vp_h);

    let eff_mx = margin_x.max(0.0).min(((viewport_w - sw) * 0.5).max(0.0));
    let eff_my = margin_y.max(0.0).min(((viewport_h - sh) * 0.5).max(0.0));
    let max_x = (viewport_w - sw - eff_mx).max(eff_mx);
    let max_y = (viewport_h - sh - eff_my).max(eff_my);

    let mut sx = snap_dp_to_physical_px(x.clamp(eff_mx, max_x), s);
    let mut sy = snap_dp_to_physical_px(y.clamp(eff_my, max_y), s);
    if sx + sw > viewport_w {
        sx = (((viewport_w - sw).max(0.0)) * s).floor() * inv_s;
    }
    if sx < 0.0 {
        sx = 0.0;
    }
    if sy + sh > viewport_h {
        sy = (((viewport_h - sh).max(0.0)) * s).floor() * inv_s;
    }
    if sy < 0.0 {
        sy = 0.0;
    }
    [sx, sy, sw, sh]
}

pub fn parse_stencil_op(raw: &str) -> UiStencilOp {
    match raw.trim().to_ascii_lowercase().as_str() {
        "write" | "replace" => UiStencilOp::Write,
        "inc" | "increment" => UiStencilOp::Inc,
        "dec" | "decrement" => UiStencilOp::Dec,
        "test-eq" | "eq" | "equal" => UiStencilOp::TestEq,
        "test-le" | "le" | "less-equal" => UiStencilOp::TestLe,
        "test-ge" | "ge" | "greater-equal" => UiStencilOp::TestGe,
        "test-neq" | "neq" | "not-equal" => UiStencilOp::TestNeq,
        _ => UiStencilOp::None,
    }
}

/// Font atlas track override (`UI2-04`: `sdf-r8` enables single-channel R8_UNORM SDF with 75% VRAM savings;
/// `gpu-vector` routes through size-independent Slug GPU vector outlines with perceptual stem darkening).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum UiFontRenderMode {
    #[default]
    Auto,
    Coverage,
    Msdf,
    SdfR8,
    GpuVector,
}

/// Layout-aware localized text auto-fit policy (`L10N-05`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UiTextFit {
    #[default]
    None,
    /// Downgrade to `.compact` / `.short` Fluent attribute first, then gently shrink if needed.
    CompactFallback,
    /// Proportionally shrink `font-size` down to 55% (min 9px) to fit constrained box width.
    Shrink,
    /// Truncate cleanly with trailing `…` when text exceeds constrained box width.
    Ellipsis,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum UiLength {
    #[default]
    Auto,
    Px(f32),
    Percent(f32),
}

impl UiLength {
    pub fn to_taffy_dim(self) -> tf::Dimension {
        match self {
            Self::Auto => tf::Dimension::Auto,
            Self::Px(v) => tf::Dimension::Length(v),
            Self::Percent(p) => tf::Dimension::Percent(p * 0.01),
        }
    }

    pub fn to_taffy_lpa(self) -> tf::LengthPercentageAuto {
        match self {
            Self::Auto => tf::LengthPercentageAuto::Auto,
            Self::Px(v) => tf::LengthPercentageAuto::Length(v),
            Self::Percent(p) => tf::LengthPercentageAuto::Percent(p * 0.01),
        }
    }

    pub fn to_taffy_lp(self) -> tf::LengthPercentage {
        match self {
            Self::Auto => tf::LengthPercentage::Length(0.0),
            Self::Px(v) => tf::LengthPercentage::Length(v),
            Self::Percent(p) => tf::LengthPercentage::Percent(p * 0.01),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum GradientKind {
    None,
    Linear,
    Radial,
    Conic,
}

impl Default for GradientKind {
    fn default() -> Self {
        Self::None
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct UiGradient {
    pub kind: GradientKind,
    pub angle_deg: f32,
    pub color0: [f32; 4],
    pub color1: [f32; 4],
    pub color2: [f32; 4],
    pub has_third_stop: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct UiBoxShadow {
    pub enabled: bool,
    pub inset: bool,
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_px: f32,
    pub spread_px: f32,
    pub color: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UiTransformOp {
    Translate3d(f32, f32, f32),
    RotateZ(f32),
    RotateX(f32),
    RotateY(f32),
    Rotate3d(f32, f32, f32, f32),
    Scale(f32, f32),
    Skew(f32, f32),
    Perspective(f32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HitShapeSpec {
    Rect,
    RoundedRect,
    Chamfer45(f32),
    /// Normalized [0..1] polygon vertices in local node space
    Polygon(Vec<[f32; 2]>),
    /// Radial ring / arc sector: inner_ratio [0..1], outer_ratio [0..1], start_deg, sweep_deg
    RingArc {
        inner_ratio: f32,
        outer_ratio: f32,
        start_deg: f32,
        sweep_deg: f32,
    },
    AlphaMask {
        mask_id: String,
        threshold: f32,
    },
}

impl Default for HitShapeSpec {
    fn default() -> Self {
        Self::RoundedRect
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringSpec {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
}

impl Default for SpringSpec {
    fn default() -> Self {
        Self {
            stiffness: 260.0,
            damping: 22.0,
            mass: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiAnimationSpec {
    pub name: String,
    pub duration_s: f32,
    pub iteration_count: f32, // <= 0.0 means infinite
    pub alternate: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiComputedStyle {
    // Layout (Full Taffy 0.7.7)
    pub display: UiDisplay,
    pub position: UiPosition,
    pub overflow: UiOverflow,
    pub flex_direction: Cow<'static, str>, // row | column | row-reverse | column-reverse
    pub flex_wrap: bool,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: UiLength,
    pub justify_content: Cow<'static, str>,
    pub align_items: Cow<'static, str>,
    pub align_self: Cow<'static, str>,
    pub grid_template_columns: Vec<String>,
    pub grid_template_rows: Vec<String>,
    #[serde(skip)]
    pub grid_cols_compiled: Vec<tf::TrackSizingFunction>,
    #[serde(skip)]
    pub grid_rows_compiled: Vec<tf::TrackSizingFunction>,
    pub grid_column_span: u16,
    pub grid_row_span: u16,
    pub width: UiLength,
    pub height: UiLength,
    pub min_width: UiLength,
    pub min_height: UiLength,
    pub max_width: UiLength,
    pub max_height: UiLength,
    pub aspect_ratio: Option<f32>,
    pub inset: [UiLength; 4], // top, right, bottom, left
    pub margin: [UiLength; 4],
    pub padding: [UiLength; 4],
    pub gap: [f32; 2], // col_gap, row_gap
    pub z_index: i32,

    // Visuals / SDF / Compositor
    pub background_color: [f32; 4],
    pub gradient: UiGradient,
    pub color: [f32; 4],
    pub text_gradient_bot: Option<[f32; 4]>,
    pub border_color: [f32; 4],
    pub border_gradient: UiGradient,
    pub border_width: f32,
    pub border_radius: [f32; 4], // TL, TR, BR, BL
    pub chamfer_px: f32,
    pub shape_override: u8,
    pub box_shadow: UiBoxShadow,
    pub opacity: f32,
    pub pointer_events: bool,
    pub blend_mode: UiBlendMode,
    pub layer: UiLayerMode,
    pub backdrop_blur: f32,
    pub backdrop_brightness: f32,
    pub backdrop_saturate: f32,
    pub mask_fade: u8,
    pub surface_pattern: u8,
    pub emissive: f32,
    pub ui_material: Option<String>,
    pub material_params: [f32; 8],
    pub material_textures: [Option<String>; 6],
    pub stencil_op: UiStencilOp,
    pub stencil_ref: u8,
    pub color_write: bool,
    pub ring_fill: f32,      // [0..1] for ProgressRing
    pub ring_thickness: f32, // normalized thickness [0..0.5]
    pub ring_start_deg: f32,
    pub nine_slice: [f32; 4], // L, T, R, B border px

    // 4x4 Transform & Hit-Test
    pub transforms: Vec<UiTransformOp>,
    pub transform_origin: [f32; 2], // normalized [0..1], default [0.5, 0.5]
    pub hit_shape: HitShapeSpec,
    pub spring: Option<SpringSpec>,

    // Typography & Localization
    pub font_family: FontFamilyKind,
    #[serde(default)]
    pub font_family_explicit: bool,
    pub font_size: f32,
    #[serde(default)]
    pub font_size_explicit: bool,
    pub font_weight: u16,
    #[serde(default)]
    pub font_weight_explicit: bool,
    pub font_bold: bool,
    pub font_render: UiFontRenderMode,
    pub text_outline_color: [f32; 4],
    pub text_outline_width: f32,
    pub text_shadow: bool,
    pub line_height: f32,
    #[serde(default)]
    pub line_height_explicit: bool,
    pub text_align: Cow<'static, str>, // left | center | right
    pub text_align_explicit: bool,
    pub letter_spacing: f32,
    #[serde(default)]
    pub letter_spacing_explicit: bool,
    #[serde(default)]
    pub color_explicit: bool,
    pub rtl: bool,
    pub direction_explicit: Option<bool>,
    #[serde(default)]
    pub writing_mode: WritingMode,
    #[serde(default)]
    pub writing_mode_explicit: bool,
    pub text_fit: UiTextFit,
    /// Standard CSS `white-space: nowrap` — keeps text on a single line without wrapping,
    /// allowing `overflow: hidden` to hard-clip at the element's content box.
    pub white_space_nowrap: bool,
    /// Per-element RTL mirroring override (`rtl-flip: true | false`, e.g. `false` on clocks/logos/badges).
    pub rtl_flip: Option<bool>,
    #[serde(default)]
    pub animation: Option<UiAnimationSpec>,
    #[serde(default)]
    pub custom_vars: HashMap<String, String>,
}

impl Default for UiComputedStyle {
    fn default() -> Self {
        Self {
            display: UiDisplay::Flex,
            position: UiPosition::Relative,
            overflow: UiOverflow::Visible,
            flex_direction: Cow::Borrowed("column"),
            flex_wrap: false,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: UiLength::Auto,
            justify_content: Cow::Borrowed("flex-start"),
            align_items: Cow::Borrowed("stretch"),
            align_self: Cow::Borrowed("auto"),
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_cols_compiled: Vec::new(),
            grid_rows_compiled: Vec::new(),
            grid_column_span: 1,
            grid_row_span: 1,
            width: UiLength::Auto,
            height: UiLength::Auto,
            min_width: UiLength::Auto,
            min_height: UiLength::Auto,
            max_width: UiLength::Auto,
            max_height: UiLength::Auto,
            aspect_ratio: None,
            inset: [UiLength::Auto; 4],
            margin: [UiLength::Px(0.0); 4],
            padding: [UiLength::Px(0.0); 4],
            gap: [0.0, 0.0],
            z_index: 0,
            background_color: [0.0, 0.0, 0.0, 0.0],
            gradient: UiGradient::default(),
            color: [0.94, 0.96, 1.0, 1.0],
            text_gradient_bot: None,
            border_color: [0.0, 0.0, 0.0, 0.0],
            border_gradient: UiGradient::default(),
            border_width: 0.0,
            border_radius: [0.0; 4],
            chamfer_px: 0.0,
            shape_override: 0,
            box_shadow: UiBoxShadow::default(),
            opacity: 1.0,
            pointer_events: true,
            blend_mode: UiBlendMode::Normal,
            layer: UiLayerMode::Normal,
            backdrop_blur: 0.0,
            backdrop_brightness: 0.0,
            backdrop_saturate: 1.0,
            mask_fade: 0,
            surface_pattern: 0,
            emissive: 0.0,
            ui_material: None,
            material_params: [0.0; 8],
            material_textures: [None, None, None, None, None, None],
            stencil_op: UiStencilOp::None,
            stencil_ref: 0,
            color_write: true,
            ring_fill: 1.0,
            ring_thickness: 0.16,
            ring_start_deg: -90.0,
            nine_slice: [0.0; 4],
            transforms: Vec::new(),
            transform_origin: [0.5, 0.5],
            hit_shape: HitShapeSpec::RoundedRect,
            spring: None,
            font_family: FontFamilyKind::Ui,
            font_family_explicit: false,
            font_size: 16.0,
            font_size_explicit: false,
            font_weight: 400,
            font_weight_explicit: false,
            font_bold: false,
            font_render: UiFontRenderMode::Auto,
            text_outline_color: [0.0; 4],
            text_outline_width: 0.0,
            text_shadow: false,
            line_height: 1.32,
            line_height_explicit: false,
            text_align: Cow::Borrowed("left"),
            text_align_explicit: false,
            letter_spacing: 0.0,
            letter_spacing_explicit: false,
            color_explicit: false,
            rtl: false,
            direction_explicit: None,
            writing_mode: WritingMode::HorizontalTb,
            writing_mode_explicit: false,
            text_fit: UiTextFit::None,
            white_space_nowrap: false,
            rtl_flip: None,
            animation: None,
            custom_vars: HashMap::new(),
        }
    }
}

impl UiComputedStyle {
    /// Applies standard CSS typography inheritance from an enclosing parent element
    /// for properties not explicitly declared on this child element.
    pub fn inherit_typography_from(&mut self, parent: &UiComputedStyle) {
        if !self.color_explicit && parent.color_explicit {
            self.color = parent.color;
            self.color_explicit = true;
        }
        if !self.font_family_explicit && parent.font_family_explicit {
            self.font_family = parent.font_family;
            self.font_family_explicit = true;
        }
        if !self.font_size_explicit && parent.font_size_explicit {
            self.font_size = parent.font_size;
            self.font_size_explicit = true;
        }
        if !self.font_weight_explicit && parent.font_weight_explicit {
            self.font_weight = parent.font_weight;
            self.font_bold = parent.font_bold;
            self.font_weight_explicit = true;
        }
        if !self.line_height_explicit && parent.line_height_explicit {
            self.line_height = parent.line_height;
            self.line_height_explicit = true;
        }
        if !self.letter_spacing_explicit && parent.letter_spacing_explicit {
            self.letter_spacing = parent.letter_spacing;
            self.letter_spacing_explicit = true;
        }
        if !self.text_align_explicit && parent.text_align_explicit {
            self.text_align = parent.text_align.clone();
        }
        if !self.writing_mode_explicit && parent.writing_mode_explicit {
            self.writing_mode = parent.writing_mode;
            self.writing_mode_explicit = true;
        }
    }
    pub fn stencil_state(&self) -> UiStencilState {
        UiStencilState {
            op: self.stencil_op,
            ref_val: self.stencil_ref,
            color_write: self.color_write,
        }
    }

    pub fn to_taffy_style(&self) -> tf::Style {
        let display = match self.display {
            UiDisplay::Flex => tf::Display::Flex,
            UiDisplay::Grid => tf::Display::Grid,
            UiDisplay::Block => tf::Display::Block,
            UiDisplay::None => tf::Display::None,
        };
        let position = match self.position {
            UiPosition::Relative => tf::Position::Relative,
            UiPosition::Absolute => tf::Position::Absolute,
        };
        let flex_direction = match self.flex_direction.as_ref() {
            "row" => tf::FlexDirection::Row,
            "row-reverse" => tf::FlexDirection::RowReverse,
            "column-reverse" => tf::FlexDirection::ColumnReverse,
            _ => tf::FlexDirection::Column,
        };
        let justify_content = match self.justify_content.as_ref() {
            "center" => Some(tf::JustifyContent::Center),
            "flex-end" | "end" => Some(tf::JustifyContent::FlexEnd),
            "space-between" => Some(tf::JustifyContent::SpaceBetween),
            "space-around" => Some(tf::JustifyContent::SpaceAround),
            "space-evenly" => Some(tf::JustifyContent::SpaceEvenly),
            _ => Some(tf::JustifyContent::FlexStart),
        };
        let align_items = match self.align_items.as_ref() {
            "center" => Some(tf::AlignItems::Center),
            "flex-start" | "start" => Some(tf::AlignItems::FlexStart),
            "flex-end" | "end" => Some(tf::AlignItems::FlexEnd),
            "baseline" => Some(tf::AlignItems::Baseline),
            _ => Some(tf::AlignItems::Stretch),
        };
        let align_self = match self.align_self.as_ref() {
            "center" => Some(tf::AlignSelf::Center),
            "flex-start" | "start" => Some(tf::AlignSelf::FlexStart),
            "flex-end" | "end" => Some(tf::AlignSelf::FlexEnd),
            "stretch" => Some(tf::AlignSelf::Stretch),
            _ => None,
        };
        let overflow_axis = match self.overflow {
            UiOverflow::Visible => taffy::Overflow::Visible,
            UiOverflow::Hidden => taffy::Overflow::Hidden,
            UiOverflow::Scroll => taffy::Overflow::Scroll,
        };
        let grid_cols: Vec<tf::TrackSizingFunction> = if !self.grid_cols_compiled.is_empty() {
            self.grid_cols_compiled.clone()
        } else {
            self.grid_template_columns
                .iter()
                .map(|t| parse_grid_track(t))
                .collect()
        };
        let grid_rows: Vec<tf::TrackSizingFunction> = if !self.grid_rows_compiled.is_empty() {
            self.grid_rows_compiled.clone()
        } else {
            self.grid_template_rows
                .iter()
                .map(|t| parse_grid_track(t))
                .collect()
        };

        tf::Style {
            display,
            position,
            overflow: taffy::Point {
                x: overflow_axis,
                y: overflow_axis,
            },
            flex_direction,
            flex_wrap: if self.flex_wrap {
                tf::FlexWrap::Wrap
            } else {
                tf::FlexWrap::NoWrap
            },
            flex_grow: self.flex_grow,
            flex_shrink: self.flex_shrink,
            flex_basis: self.flex_basis.to_taffy_dim(),
            justify_content,
            align_items,
            align_self,
            grid_template_columns: grid_cols,
            grid_template_rows: grid_rows,
            grid_column: if self.grid_column_span > 1 {
                tf::Line {
                    start: tf::GridPlacement::Auto,
                    end: tf::GridPlacement::Span(self.grid_column_span),
                }
            } else {
                tf::Line::default()
            },
            grid_row: if self.grid_row_span > 1 {
                tf::Line {
                    start: tf::GridPlacement::Auto,
                    end: tf::GridPlacement::Span(self.grid_row_span),
                }
            } else {
                tf::Line::default()
            },
            size: tf::Size {
                width: self.width.to_taffy_dim(),
                height: self.height.to_taffy_dim(),
            },
            min_size: tf::Size {
                width: self.min_width.to_taffy_dim(),
                height: self.min_height.to_taffy_dim(),
            },
            max_size: tf::Size {
                width: self.max_width.to_taffy_dim(),
                height: self.max_height.to_taffy_dim(),
            },
            aspect_ratio: self.aspect_ratio,
            inset: tf::Rect {
                top: self.inset[0].to_taffy_lpa(),
                right: self.inset[1].to_taffy_lpa(),
                bottom: self.inset[2].to_taffy_lpa(),
                left: self.inset[3].to_taffy_lpa(),
            },
            margin: tf::Rect {
                top: self.margin[0].to_taffy_lpa(),
                right: self.margin[1].to_taffy_lpa(),
                bottom: self.margin[2].to_taffy_lpa(),
                left: self.margin[3].to_taffy_lpa(),
            },
            padding: tf::Rect {
                top: self.padding[0].to_taffy_lp(),
                right: self.padding[1].to_taffy_lp(),
                bottom: self.padding[2].to_taffy_lp(),
                left: self.padding[3].to_taffy_lp(),
            },
            border: tf::Rect::length(self.border_width),
            gap: tf::Size {
                width: tf::LengthPercentage::Length(self.gap[0]),
                height: tf::LengthPercentage::Length(self.gap[1]),
            },
            ..Default::default()
        }
    }
}

fn parse_grid_track(token: &str) -> tf::TrackSizingFunction {
    GridTrack::parse(token).to_taffy()
}

/// Portable grid units. Taffy resolves percentages and fractions against the live viewport.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum GridTrack {
    Auto,
    Fraction(f32),
    Px(f32),
    Percent(f32),
}

impl GridTrack {
    fn parse(token: &str) -> Self {
        let t = token.trim().to_ascii_lowercase();
        let number = |unit: &str| t.strip_suffix(unit)?.trim().parse::<f32>().ok();
        if let Some(fr) = number("fr") {
            Self::Fraction(fr.max(0.01))
        } else if let Some(px) = number("px") {
            Self::Px(px)
        } else if let Some(pct) = number("%") {
            Self::Percent(pct * 0.01)
        } else {
            Self::Auto
        }
    }

    fn to_taffy(self) -> tf::TrackSizingFunction {
        match self {
            Self::Auto => tf::auto(),
            Self::Fraction(fr) => tf::fr(fr),
            Self::Px(px) => tf::length(px),
            Self::Percent(pct) => tf::percent(pct),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SafeAreaInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

#[derive(Clone, Debug)]
pub struct StyleMediaEnv {
    pub viewport_w: f32,
    pub viewport_h: f32,
    pub safe_area: SafeAreaInsets,
    pub active_locale: String,
}

impl Default for StyleMediaEnv {
    fn default() -> Self {
        Self {
            viewport_w: 1920.0,
            viewport_h: 1080.0,
            safe_area: SafeAreaInsets::default(),
            active_locale: "zh-CN".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct NodePseudoState {
    pub hover: bool,
    pub active: bool,
    pub focus: bool,
    pub disabled: bool,
    pub selected: bool,
    pub checked: bool,
}

impl NodePseudoState {
    pub fn matches_pseudo(&self, name: &str) -> bool {
        match name.to_ascii_lowercase().as_str() {
            "hover" => self.hover,
            "active" => self.active,
            "focus" => self.focus,
            "disabled" => self.disabled,
            "selected" => self.selected,
            "checked" => self.checked,
            _ => false,
        }
    }
}

/// Full selector matching context for a node, allowing ancestor/subject pseudo-class & attribute rules.
#[derive(Clone, Debug, Default)]
pub struct StyleNodeContext {
    pub tag: String,
    pub id: String,
    pub classes: Vec<String>,
    pub pseudo: NodePseudoState,
    pub attrs: HashMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaQuery {
    pub orientation: Option<String>, // portrait | landscape
    pub max_width: Option<f32>,
    pub min_width: Option<f32>,
}

impl MediaQuery {
    pub fn matches(&self, env: &StyleMediaEnv) -> bool {
        if let Some(ref ori) = self.orientation {
            let is_portrait = env.viewport_h > env.viewport_w;
            if ori == "portrait" && !is_portrait {
                return false;
            }
            if ori == "landscape" && is_portrait {
                return false;
            }
        }
        if let Some(mw) = self.max_width {
            if env.viewport_w > mw {
                return false;
            }
        }
        if let Some(minw) = self.min_width {
            if env.viewport_w < minw {
                return false;
            }
        }
        true
    }
}

#[inline]
fn fnv1a_lower(s: &str) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in s.as_bytes() {
        h ^= b.to_ascii_lowercase() as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[inline]
fn fnv1a_exact(s: &str) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimpleSelector {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub pseudos: Vec<String>,
    pub attr_filters: Vec<(String, Option<String>)>,
    /// True when the combinator to the next selector to the right is `>` (direct child).
    pub direct_child_to_next: bool,
    pub tag_hash: u64,
    pub id_hash: u64,
    pub class_hashes: Vec<u64>,
}

impl SimpleSelector {
    pub fn matches_node(&self, tag: &str, id: &str, classes: &[String]) -> bool {
        if let Some(ref st) = self.tag {
            if st != "*" && (fnv1a_lower(tag) != self.tag_hash || !st.eq_ignore_ascii_case(tag)) {
                return false;
            }
        }
        if let Some(ref sid) = self.id {
            if fnv1a_exact(id) != self.id_hash || sid != id {
                return false;
            }
        }
        self.classes
            .iter()
            .all(|c| classes.iter().any(|nc| nc == c))
    }

    pub fn matches_ctx(&self, ctx: &StyleNodeContext) -> bool {
        if !self.matches_node(&ctx.tag, &ctx.id, &ctx.classes) {
            return false;
        }
        for p in &self.pseudos {
            let matched = ctx.pseudo.matches_pseudo(p)
                || ctx
                    .attrs
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case(p) && v.eq_ignore_ascii_case("true"));
            if !matched {
                return false;
            }
        }
        for (k, expected) in &self.attr_filters {
            let found_val = ctx
                .attrs
                .iter()
                .find(|(ak, _)| ak.eq_ignore_ascii_case(k))
                .map(|(_, av)| av.as_str());
            match (found_val, expected) {
                (Some(actual), Some(exp)) => {
                    if actual != exp {
                        return false;
                    }
                }
                (Some(actual), None) => {
                    if actual.eq_ignore_ascii_case("false") || actual == "0" {
                        return false;
                    }
                }
                (None, _) => return false,
            }
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CompiledDecl {
    Display(UiDisplay),
    Position(UiPosition),
    Overflow(UiOverflow),
    FlexDirection(Cow<'static, str>),
    FlexWrap(bool),
    FlexGrow(f32),
    FlexShrink(f32),
    FlexBasis(UiLength),
    JustifyContent(Cow<'static, str>),
    AlignItems(Cow<'static, str>),
    AlignSelf(Cow<'static, str>),
    GridTemplateColumns(Vec<String>, Vec<GridTrack>),
    GridTemplateRows(Vec<String>, Vec<GridTrack>),
    GridColumnSpan(u16),
    GridRowSpan(u16),
    Width(UiLength),
    Height(UiLength),
    MinWidth(UiLength),
    MinHeight(UiLength),
    MaxWidth(UiLength),
    MaxHeight(UiLength),
    AspectRatio(Option<f32>),
    InsetIdx(u8, UiLength),
    InsetAll([UiLength; 4]),
    MarginIdx(u8, UiLength),
    MarginAll([UiLength; 4]),
    PaddingIdx(u8, UiLength),
    PaddingAll([UiLength; 4]),
    GapAll([f32; 2]),
    ColumnGap(f32),
    RowGap(f32),
    ZIndex(i32),
    BackgroundSolid([f32; 4]),
    BackgroundGradient(UiGradient),
    Color([f32; 4]),
    Border(Option<f32>, Option<[f32; 4]>),
    BorderWidth(f32),
    BorderColor([f32; 4]),
    BorderGradient(UiGradient),
    ShapeOverride(u8),
    TextGradient(Option<([f32; 4], [f32; 4])>),
    BorderRadius([f32; 4]),
    Chamfer(f32),
    BoxShadow(UiBoxShadow),
    Opacity(f32),
    PointerEvents(bool),
    BlendMode(UiBlendMode),
    Layer(UiLayerMode),
    BackdropBlur(f32),
    BackdropBrightness(f32),
    BackdropSaturate(f32),
    MaskFade(u8),
    SurfacePattern(u8),
    Emissive(f32),
    UiMaterial(Option<String>),
    MaterialParams([f32; 8], u8), // params, mask of slots
    MaterialTex(u8, Option<String>),
    StencilOp(UiStencilOp),
    StencilRef(u8),
    ColorWrite(bool),
    FontRender(UiFontRenderMode),
    TextOutline(Option<f32>, Option<[f32; 4]>),
    TextOutlineWidth(f32),
    TextOutlineColor([f32; 4]),
    TextShadow(bool),
    RingFill(f32),
    RingThickness(f32),
    RingStartDeg(f32),
    NineSlice([f32; 4]),
    Transform(Vec<UiTransformOp>),
    TransformOrigin([f32; 2]),
    HitShape(HitShapeSpec),
    Spring(SpringSpec),
    FontFamily(FontFamilyKind),
    FontSize(f32),
    FontWeight(u16),
    LineHeight(f32),
    TextAlign(Cow<'static, str>),
    LetterSpacing(f32),
    Direction(Option<bool>),
    WritingMode(WritingMode),
    TextFit(UiTextFit),
    WhiteSpaceNowrap(bool),
    RtlFlip(Option<bool>),
    Animation(Option<UiAnimationSpec>),
    Dynamic(String, String),
    Noop,
}

#[derive(Clone, Debug)]
pub struct KeyframeStop {
    pub t: f32,
    pub raw_decls: Vec<(String, String)>,
    pub compiled_decls: Vec<CompiledDecl>,
}

#[derive(Clone, Debug, Default)]
pub struct KeyframeTrack {
    pub stops: Vec<KeyframeStop>,
}

#[derive(Clone, Debug)]
pub struct StyleRule {
    pub ancestors: Vec<SimpleSelector>,
    pub subject: SimpleSelector,
    pub selector_tag: Option<String>,
    pub selector_id: Option<String>,
    pub selector_classes: Vec<String>,
    pub pseudo: Option<String>, // first pseudo for compatibility (hover | active | focus | disabled | selected | checked)
    pub subject_pseudos: Vec<String>,
    pub attr_filters: Vec<(String, Option<String>)>,
    pub lang_prefix: Option<String>, // `:lang(ar)` / `:lang(zh-TW)` / `:lang(en)`
    pub media: Option<MediaQuery>,
    pub declarations: Vec<(String, String)>,
    pub custom_vars: Vec<(String, String)>,
    pub compiled_decls: Vec<CompiledDecl>,
    pub specificity: u32,
}

#[derive(Clone, Debug, Default)]
pub struct RhssStylesheet {
    pub variables: HashMap<String, String>,
    pub rules: Vec<StyleRule>,
    pub rules_by_id: HashMap<String, Vec<usize>>,
    pub rules_by_class: HashMap<String, Vec<usize>>,
    pub rules_by_tag: HashMap<String, Vec<usize>>,
    pub universal_rules: Vec<usize>,
    pub keyframes: HashMap<String, KeyframeTrack>,
}

fn matches_ancestor_chain(
    rule_ancestors: &[SimpleSelector],
    node_ancestors: &[StyleNodeContext],
) -> bool {
    if rule_ancestors.is_empty() {
        return true;
    }
    if node_ancestors.len() < rule_ancestors.len() {
        return false;
    }
    let mut ceiling = node_ancestors.len();
    for sel in rule_ancestors.iter().rev() {
        if ceiling == 0 {
            return false;
        }
        if sel.direct_child_to_next {
            let idx = ceiling - 1;
            if !sel.matches_ctx(&node_ancestors[idx]) {
                return false;
            }
            ceiling = idx;
        } else {
            let mut found = None;
            for idx in (0..ceiling).rev() {
                if sel.matches_ctx(&node_ancestors[idx]) {
                    found = Some(idx);
                    break;
                }
            }
            match found {
                Some(idx) => ceiling = idx,
                None => return false,
            }
        }
    }
    true
}

impl RhssStylesheet {
    pub fn parse(src: &str) -> Self {
        let clean = strip_css_comments(src);
        let mut sheet = Self::default();
        parse_blocks(&clean, None, &mut sheet);
        sheet.finalize_indexes();
        sheet
    }

    /// Compare parsed rules in cascade order. Only an explicit ID on the
    /// subject can confine both removed and added declarations to one branch.
    pub(crate) fn changed_subject_id<'a>(&'a self, next: &'a Self) -> Option<&'a str> {
        if self.variables != next.variables
            || !self.keyframes.is_empty()
            || !next.keyframes.is_empty()
        {
            return None;
        }
        // The parser derives specificity, selector shortcuts and compiled
        // operations from these declarations and the document variables.
        let same = |a: &StyleRule, b: &StyleRule| {
            a.subject == b.subject
                && a.ancestors == b.ancestors
                && a.media == b.media
                && a.lang_prefix == b.lang_prefix
                && a.declarations == b.declarations
                && a.custom_vars == b.custom_vars
        };
        let prefix = self
            .rules
            .iter()
            .zip(&next.rules)
            .take_while(|(a, b)| same(a, b))
            .count();
        let (old, new) = (&self.rules[prefix..], &next.rules[prefix..]);
        let suffix = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take_while(|(a, b)| same(a, b))
            .count();
        let mut edits = old[..old.len() - suffix]
            .iter()
            .chain(&new[..new.len() - suffix]);
        let id = edits.next()?.subject.id.as_deref()?;
        edits
            .all(|r| r.subject.id.as_deref() == Some(id))
            .then_some(id)
    }

    fn finalize_indexes(&mut self) {
        self.rules_by_id.clear();
        self.rules_by_class.clear();
        self.rules_by_tag.clear();
        self.universal_rules.clear();

        let vars = &self.variables;
        for (ord, rule) in self.rules.iter_mut().enumerate() {
            rule.compiled_decls.clear();
            rule.compiled_decls.reserve(rule.declarations.len());
            for (k, v) in &mut rule.declarations {
                if v.contains("var(") && !v.contains("env(") {
                    *v = substitute_vars_only(v, vars);
                }
                if v.contains("var(") || v.contains("env(") {
                    rule.compiled_decls
                        .push(CompiledDecl::Dynamic(k.clone(), v.clone()));
                } else {
                    rule.compiled_decls.push(compile_declaration(k, v));
                }
            }
            for (_k, v) in &mut rule.custom_vars {
                if v.contains("var(") && !v.contains("env(") {
                    *v = substitute_vars_only(v, vars);
                }
            }
            if let Some(ref sid) = rule.selector_id {
                self.rules_by_id.entry(sid.clone()).or_default().push(ord);
            } else if let Some(first_cls) = rule.selector_classes.first() {
                self.rules_by_class
                    .entry(first_cls.clone())
                    .or_default()
                    .push(ord);
            } else if let Some(ref st) = rule.selector_tag {
                if st == "*" {
                    self.universal_rules.push(ord);
                } else {
                    self.rules_by_tag
                        .entry(st.to_ascii_lowercase())
                        .or_default()
                        .push(ord);
                }
            } else {
                self.universal_rules.push(ord);
            }
        }
        for track in self.keyframes.values_mut() {
            for stop in &mut track.stops {
                stop.compiled_decls.clear();
                for (k, v) in &mut stop.raw_decls {
                    if v.contains("var(") && !v.contains("env(") {
                        *v = substitute_vars_only(v, vars);
                    }
                    if v.contains("var(") || v.contains("env(") {
                        stop.compiled_decls
                            .push(CompiledDecl::Dynamic(k.clone(), v.clone()));
                    } else {
                        stop.compiled_decls.push(compile_declaration(k, v));
                    }
                }
            }
            track.stops.sort_by(|a, b| a.t.total_cmp(&b.t));
        }
    }

    pub fn resolve_style(
        &self,
        tag: &str,
        id: &str,
        classes: &[String],
        inline_style: Option<&str>,
        pseudo: &NodePseudoState,
        env: &StyleMediaEnv,
    ) -> UiComputedStyle {
        self.resolve_style_with_ancestors(&[], tag, id, classes, inline_style, pseudo, env)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn resolve_style_with_ancestors(
        &self,
        ancestors: &[(String, String, Vec<String>)],
        tag: &str,
        id: &str,
        classes: &[String],
        inline_style: Option<&str>,
        pseudo: &NodePseudoState,
        env: &StyleMediaEnv,
    ) -> UiComputedStyle {
        let anc_ctx: Vec<StyleNodeContext> = ancestors
            .iter()
            .map(|(t, i, cs)| StyleNodeContext {
                tag: t.clone(),
                id: i.clone(),
                classes: cs.clone(),
                pseudo: NodePseudoState::default(),
                attrs: HashMap::new(),
            })
            .collect();
        let node_ctx = StyleNodeContext {
            tag: tag.to_string(),
            id: id.to_string(),
            classes: classes.to_vec(),
            pseudo: pseudo.clone(),
            attrs: HashMap::new(),
        };
        self.resolve_style_with_context(&anc_ctx, &node_ctx, inline_style, env)
    }

    pub fn resolve_style_with_context(
        &self,
        ancestors: &[StyleNodeContext],
        node: &StyleNodeContext,
        inline_style: Option<&str>,
        env: &StyleMediaEnv,
    ) -> UiComputedStyle {
        let mut scratch_candidates = Vec::new();
        let mut scratch_matched = Vec::new();
        let mut matched_hash = 0u64;
        self.resolve_style_with_context_scratch(
            ancestors,
            node,
            inline_style,
            env,
            &mut scratch_candidates,
            &mut scratch_matched,
            &mut matched_hash,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn resolve_style_with_context_scratch(
        &self,
        ancestors: &[StyleNodeContext],
        node: &StyleNodeContext,
        inline_style: Option<&str>,
        env: &StyleMediaEnv,
        candidate_indices: &mut Vec<usize>,
        matched: &mut Vec<(u32, usize, usize)>,
        out_matched_hash: &mut u64,
    ) -> UiComputedStyle {
        let tag = node.tag.as_str();
        let id = node.id.as_str();
        let classes = node.classes.as_slice();
        let mut style = UiComputedStyle::default();
        matched.clear();
        candidate_indices.clear();
        let use_indexed = !self.rules_by_id.is_empty()
            || !self.rules_by_class.is_empty()
            || !self.rules_by_tag.is_empty()
            || !self.universal_rules.is_empty();
        if use_indexed {
            candidate_indices.extend_from_slice(&self.universal_rules);
            if !id.is_empty() {
                if let Some(v) = self.rules_by_id.get(id) {
                    candidate_indices.extend_from_slice(v);
                }
            }
            if !tag.is_empty() {
                if let Some(v) = self.rules_by_tag.get(&tag.to_ascii_lowercase()) {
                    candidate_indices.extend_from_slice(v);
                }
            }
            for cls in classes {
                if let Some(v) = self.rules_by_class.get(cls) {
                    candidate_indices.extend_from_slice(v);
                }
            }
            if candidate_indices.len() > 1 {
                candidate_indices.sort_unstable();
                candidate_indices.dedup();
            }
        }
        let iter_count = if use_indexed {
            candidate_indices.len()
        } else {
            self.rules.len()
        };
        for i in 0..iter_count {
            let ord = if use_indexed { candidate_indices[i] } else { i };
            let rule = &self.rules[ord];
            if let Some(ref mq) = rule.media {
                if !mq.matches(env) {
                    continue;
                }
            }
            if let Some(ref lp) = rule.lang_prefix {
                let loc = env.active_locale.as_str();
                let pref = lp.as_str();
                let lang_match = loc.eq_ignore_ascii_case(pref)
                    || (loc.len() > pref.len()
                        && loc.as_bytes()[pref.len()] == b'-'
                        && loc[..pref.len()].eq_ignore_ascii_case(pref));
                if !lang_match {
                    continue;
                }
            }
            if !rule.subject.matches_ctx(node) {
                continue;
            }
            if !matches_ancestor_chain(&rule.ancestors, ancestors) {
                continue;
            }
            matched.push((rule.specificity, ord, ord));
        }
        matched.sort_by_key(|&(spec, ord, _)| (spec, ord));

        let mut h = 0xcbf29ce484222325u64;
        for &(_, ord, _) in matched.iter() {
            h ^= ord as u64;
            h = h.wrapping_mul(0x100000001b3);
            let rule = &self.rules[ord];
            if !rule.compiled_decls.is_empty() {
                for decl in &rule.compiled_decls {
                    match decl {
                        CompiledDecl::Dynamic(k, v) => {
                            let resolved_val = self.substitute_vars_and_env(v, env);
                            apply_declaration(&mut style, k, &resolved_val);
                        }
                        other => apply_compiled_decl(&mut style, other),
                    }
                }
            } else {
                for (k, v) in &rule.declarations {
                    if v.contains("var(") || v.contains("env(") {
                        let resolved_val = self.substitute_vars_and_env(v, env);
                        apply_declaration(&mut style, k, &resolved_val);
                    } else {
                        apply_declaration(&mut style, k, v);
                    }
                }
            }
            for (vk, vv) in &rule.custom_vars {
                let resolved_val = if vv.contains("var(") || vv.contains("env(") {
                    self.substitute_vars_and_env(vv, env)
                } else {
                    vv.clone()
                };
                style.custom_vars.insert(vk.clone(), resolved_val);
            }
        }
        if let Some(inline) = inline_style {
            self.apply_inline(&mut style, inline, env);
            h ^= fnv1a_exact(inline);
            h = h.wrapping_mul(0x100000001b3);
        }
        *out_matched_hash = h;
        style
    }

    /// Evaluates a `@keyframes` animation at `time_s`, interpolating numeric properties onto `style`.
    pub fn sample_keyframe_animation(
        &self,
        spec: &UiAnimationSpec,
        time_s: f32,
        style: &mut UiComputedStyle,
    ) -> bool {
        let Some(track) = self.keyframes.get(&spec.name) else {
            return false;
        };
        if track.stops.is_empty() || spec.duration_s <= 0.0001 {
            return false;
        }
        let raw_cycles = (time_s.max(0.0)) / spec.duration_s;
        let active = spec.iteration_count <= 0.0 || raw_cycles < spec.iteration_count;
        let cycle_idx = raw_cycles.floor() as u64;
        let mut frac = if !active { 1.0 } else { raw_cycles.fract() };
        if spec.alternate && (cycle_idx % 2 == 1) {
            frac = 1.0 - frac;
        }

        let mut prev = &track.stops[0];
        let mut next = &track.stops[track.stops.len() - 1];
        for win in track.stops.windows(2) {
            if frac >= win[0].t && frac <= win[1].t {
                prev = &win[0];
                next = &win[1];
                break;
            }
        }
        let span = (next.t - prev.t).abs();
        let alpha = if span <= 1e-5 {
            if frac >= next.t { 1.0 } else { 0.0 }
        } else {
            ((frac - prev.t) / span).clamp(0.0, 1.0)
        };

        let mut s0 = style.clone();
        for d in &prev.compiled_decls {
            if !matches!(d, CompiledDecl::Dynamic(_, _)) {
                apply_compiled_decl(&mut s0, d);
            }
        }
        let mut s1 = style.clone();
        for d in &next.compiled_decls {
            if !matches!(d, CompiledDecl::Dynamic(_, _)) {
                apply_compiled_decl(&mut s1, d);
            }
        }
        let lerp = |a: f32, b: f32| a + (b - a) * alpha;
        let lerp4 = |a: [f32; 4], b: [f32; 4]| {
            [
                lerp(a[0], b[0]),
                lerp(a[1], b[1]),
                lerp(a[2], b[2]),
                lerp(a[3], b[3]),
            ]
        };
        style.opacity = lerp(s0.opacity, s1.opacity);
        style.background_color = lerp4(s0.background_color, s1.background_color);
        style.color = lerp4(s0.color, s1.color);
        style.border_color = lerp4(s0.border_color, s1.border_color);
        style.emissive = lerp(s0.emissive, s1.emissive);
        style.ring_fill = lerp(s0.ring_fill, s1.ring_fill);
        if s0.transforms.len() == s1.transforms.len() && !s0.transforms.is_empty() {
            let mut ops = Vec::with_capacity(s0.transforms.len());
            for (op0, op1) in s0.transforms.iter().zip(&s1.transforms) {
                match (op0, op1) {
                    (UiTransformOp::Scale(x0, y0), UiTransformOp::Scale(x1, y1)) => {
                        ops.push(UiTransformOp::Scale(lerp(*x0, *x1), lerp(*y0, *y1)));
                    }
                    (
                        UiTransformOp::Translate3d(x0, y0, z0),
                        UiTransformOp::Translate3d(x1, y1, z1),
                    ) => {
                        ops.push(UiTransformOp::Translate3d(
                            lerp(*x0, *x1),
                            lerp(*y0, *y1),
                            lerp(*z0, *z1),
                        ));
                    }
                    (UiTransformOp::RotateZ(a0), UiTransformOp::RotateZ(a1)) => {
                        ops.push(UiTransformOp::RotateZ(lerp(*a0, *a1)));
                    }
                    (_, other) => ops.push(other.clone()),
                }
            }
            style.transforms = ops;
        } else if alpha >= 0.5 && !s1.transforms.is_empty() {
            style.transforms = s1.transforms;
        } else if !s0.transforms.is_empty() {
            style.transforms = s0.transforms;
        }
        active
    }

    pub(crate) fn apply_inline(
        &self,
        style: &mut UiComputedStyle,
        inline: &str,
        env: &StyleMediaEnv,
    ) {
        for decl in split_declarations(inline) {
            if let Some((k, v)) = decl.split_once(':') {
                self.apply_inline_value(style, k.trim(), v.trim(), env);
            }
        }
    }

    fn apply_inline_value(
        &self,
        style: &mut UiComputedStyle,
        key: &str,
        value: &str,
        env: &StyleMediaEnv,
    ) {
        let value = if value.contains("var(") || value.contains("env(") {
            Cow::Owned(self.substitute_vars_and_env(value, env))
        } else {
            Cow::Borrowed(value)
        };
        if key.starts_with("--") {
            style.custom_vars.insert(key.to_owned(), value.into_owned());
        } else {
            apply_declaration(style, &ascii_lower(key), &value);
        }
    }

    fn substitute_vars_and_env(&self, raw: &str, env: &StyleMediaEnv) -> String {
        let mut cur = raw.to_string();
        for _ in 0..4 {
            let mut changed = false;
            if let Some(pos) = cur.find("var(") {
                if let Some(end_rel) = cur[pos..].find(')') {
                    let inner = &cur[pos + 4..pos + end_rel];
                    let (var_name, fallback) = match inner.split_once(',') {
                        Some((a, b)) => (a.trim(), b.trim()),
                        None => (inner.trim(), ""),
                    };
                    let replacement = self
                        .variables
                        .get(var_name)
                        .map(String::as_str)
                        .unwrap_or(fallback)
                        .to_string();
                    cur.replace_range(pos..pos + end_rel + 1, &replacement);
                    changed = true;
                }
            }
            if let Some(pos) = cur.find("env(") {
                if let Some(end_rel) = cur[pos..].find(')') {
                    let inner = cur[pos + 4..pos + end_rel].trim();
                    let px = match inner {
                        "safe-area-inset-top" => env.safe_area.top,
                        "safe-area-inset-right" => env.safe_area.right,
                        "safe-area-inset-bottom" => env.safe_area.bottom,
                        "safe-area-inset-left" => env.safe_area.left,
                        _ => 0.0,
                    };
                    cur.replace_range(pos..pos + end_rel + 1, &format!("{px}px"));
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        cur
    }
}

fn substitute_vars_only(raw: &str, variables: &HashMap<String, String>) -> String {
    let mut cur = raw.to_string();
    for _ in 0..4 {
        let mut changed = false;
        if let Some(pos) = cur.find("var(") {
            if let Some(end_rel) = cur[pos..].find(')') {
                let inner = &cur[pos + 4..pos + end_rel];
                let (var_name, fallback) = match inner.split_once(',') {
                    Some((a, b)) => (a.trim(), b.trim()),
                    None => (inner.trim(), ""),
                };
                let replacement = variables
                    .get(var_name)
                    .map(String::as_str)
                    .unwrap_or(fallback)
                    .to_string();
                cur.replace_range(pos..pos + end_rel + 1, &replacement);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    cur
}

fn strip_css_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if i + 1 < b.len() && b[i] == b'/' && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(b.len());
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    out
}

fn parse_blocks(src: &str, active_media: Option<MediaQuery>, sheet: &mut RhssStylesheet) {
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let header_start = i;
        while i < bytes.len() && bytes[i] != b'{' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let header = src[header_start..i].trim();
        i += 1; // skip '{'
        let body_start = i;
        let mut depth = 1usize;
        while i < bytes.len() && depth > 0 {
            if bytes[i] == b'{' {
                depth += 1;
            } else if bytes[i] == b'}' {
                depth -= 1;
            }
            if depth > 0 {
                i += 1;
            }
        }
        let body = &src[body_start..i];
        if i < bytes.len() {
            i += 1; // skip '}'
        }

        if let Some(mq_str) = header.strip_prefix("@media") {
            let mq = parse_media_query(mq_str.trim());
            parse_blocks(body, Some(mq), sheet);
            continue;
        }
        if let Some(kf_name) = header.strip_prefix("@keyframes") {
            let name = kf_name.trim().to_string();
            if !name.is_empty() {
                let track = parse_keyframes_body(body);
                sheet.keyframes.insert(name, track);
            }
            continue;
        }

        // Parse declarations
        let mut decls = Vec::new();
        let mut custom_vars = Vec::new();
        let is_root = header.eq_ignore_ascii_case(":root");
        for d in split_declarations(body) {
            if let Some((k, v)) = d.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                if key.starts_with("--") {
                    if is_root {
                        sheet.variables.insert(key.to_string(), val.to_string());
                    } else {
                        custom_vars.push((key.to_string(), val.to_string()));
                    }
                } else {
                    decls.push((key.to_ascii_lowercase(), val.to_string()));
                }
            }
        }
        if is_root || (decls.is_empty() && custom_vars.is_empty()) {
            continue;
        }

        for sel_raw in header.split(',') {
            let sel = sel_raw.trim();
            if sel.is_empty() {
                continue;
            }
            if let Some(rule) = parse_selector(
                sel,
                active_media.clone(),
                decls.clone(),
                custom_vars.clone(),
            ) {
                sheet.rules.push(rule);
            }
        }
    }
}

fn parse_media_query(s: &str) -> MediaQuery {
    let low = s.to_ascii_lowercase();
    let mut mq = MediaQuery {
        orientation: None,
        max_width: None,
        min_width: None,
    };
    if low.contains("portrait") {
        mq.orientation = Some("portrait".to_string());
    } else if low.contains("landscape") {
        mq.orientation = Some("landscape".to_string());
    }
    if let Some(pos) = low.find("max-width:") {
        let rest = &low[pos + 10..];
        if let Some(end) = rest.find(|c: char| c == ')' || c == ' ') {
            if let Ok(v) = rest[..end].trim().trim_end_matches("px").parse::<f32>() {
                mq.max_width = Some(v);
            }
        }
    }
    if let Some(pos) = low.find("min-width:") {
        let rest = &low[pos + 10..];
        if let Some(end) = rest.find(|c: char| c == ')' || c == ' ') {
            if let Ok(v) = rest[..end].trim().trim_end_matches("px").parse::<f32>() {
                mq.min_width = Some(v);
            }
        }
    }
    mq
}

fn parse_compound_simple(base: &str) -> (Option<String>, Option<String>, Vec<String>) {
    let mut tag: Option<String> = None;
    let mut id: Option<String> = None;
    let mut classes: Vec<String> = Vec::new();
    let mut cur_kind = 't';
    let mut buf = String::new();
    let flush = |kind: char,
                 buf: &mut String,
                 tag: &mut Option<String>,
                 id: &mut Option<String>,
                 classes: &mut Vec<String>| {
        if buf.is_empty() {
            return;
        }
        let s = std::mem::take(buf);
        match kind {
            '#' => *id = Some(s),
            '.' => classes.push(s),
            _ => *tag = Some(s),
        }
    };
    for ch in base.chars() {
        if ch == '.' || ch == '#' {
            flush(cur_kind, &mut buf, &mut tag, &mut id, &mut classes);
            cur_kind = ch;
        } else if !ch.is_ascii_whitespace() {
            buf.push(ch);
        }
    }
    flush(cur_kind, &mut buf, &mut tag, &mut id, &mut classes);
    (tag, id, classes)
}

fn split_selector_combinators(raw: &str) -> Vec<(String, bool)> {
    // Splits `.card .title` or `.card > .title` while keeping `:lang(...)` parens and `[attr="val"]` intact.
    let mut tokens: Vec<(String, bool)> = Vec::new();
    let mut cur = String::new();
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut pending_direct = false;
    for ch in raw.chars() {
        match ch {
            '(' => {
                paren += 1;
                cur.push(ch);
            }
            ')' => {
                paren -= 1;
                cur.push(ch);
            }
            '[' => {
                bracket += 1;
                cur.push(ch);
            }
            ']' => {
                bracket -= 1;
                cur.push(ch);
            }
            '>' if paren <= 0 && bracket <= 0 => {
                if !cur.trim().is_empty() {
                    tokens.push((cur.trim().to_string(), true));
                    cur.clear();
                    pending_direct = false;
                } else if let Some(last) = tokens.last_mut() {
                    last.1 = true;
                } else {
                    pending_direct = true;
                }
            }
            c if c.is_ascii_whitespace() && paren <= 0 && bracket <= 0 => {
                if !cur.trim().is_empty() {
                    tokens.push((cur.trim().to_string(), pending_direct));
                    cur.clear();
                    pending_direct = false;
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        tokens.push((cur.trim().to_string(), false));
    }
    tokens
}

/// Parses one compound selector segment such as `.btn:hover[selected="true"]` or `:disabled`.
pub fn parse_selector_segment(raw: &str) -> (SimpleSelector, Option<String>, u32) {
    let mut work = raw.trim().to_string();
    let mut attr_filters: Vec<(String, Option<String>)> = Vec::new();
    let mut stripped = String::with_capacity(work.len());
    let chars: Vec<char> = work.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '[' {
            i += 1;
            let mut inner = String::new();
            while i < chars.len() && chars[i] != ']' {
                inner.push(chars[i]);
                i += 1;
            }
            if i < chars.len() && chars[i] == ']' {
                i += 1;
            }
            let item = inner.trim();
            if !item.is_empty() {
                if let Some((k, v)) = item.split_once('=') {
                    let key = k.trim().to_string();
                    let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                    if !key.is_empty() {
                        attr_filters.push((key, Some(val)));
                    }
                } else {
                    attr_filters.push((item.to_string(), None));
                }
            }
        } else {
            stripped.push(chars[i]);
            i += 1;
        }
    }
    work = stripped;

    let mut parts = work.split(':');
    let base = parts.next().unwrap_or("").trim();
    let mut pseudos: Vec<String> = Vec::new();
    let mut lang_prefix: Option<String> = None;
    for p_raw in parts {
        let p = p_raw.trim().to_ascii_lowercase();
        if let Some(inner) = p.strip_prefix("lang(").and_then(|x| x.strip_suffix(')')) {
            let lp = inner
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_string();
            if !lp.is_empty() {
                lang_prefix = Some(lp);
            }
        } else if !p.is_empty() {
            pseudos.push(p);
        }
    }
    let (tag, id, classes) = parse_compound_simple(base);

    let mut spec = 0u32;
    if id.is_some() {
        spec += 100;
    }
    spec += (classes.len() as u32) * 10;
    spec += (attr_filters.len() as u32) * 10;
    spec += (pseudos.len() as u32) * 10;
    if lang_prefix.is_some() {
        spec += 10;
    }
    if tag.is_some() {
        spec += 1;
    }

    let tag_hash = tag
        .as_deref()
        .filter(|t| *t != "*")
        .map(fnv1a_lower)
        .unwrap_or(0);
    let id_hash = id.as_deref().map(fnv1a_exact).unwrap_or(0);
    let class_hashes = classes.iter().map(|c| fnv1a_exact(c)).collect();

    (
        SimpleSelector {
            tag,
            id,
            classes,
            pseudos,
            attr_filters,
            direct_child_to_next: false,
            tag_hash,
            id_hash,
            class_hashes,
        },
        lang_prefix,
        spec,
    )
}

fn parse_keyframes_body(body: &str) -> KeyframeTrack {
    let mut track = KeyframeTrack::default();
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let h_start = i;
        while i < bytes.len() && bytes[i] != b'{' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let sel = body[h_start..i].trim();
        i += 1;
        let b_start = i;
        let mut depth = 1usize;
        while i < bytes.len() && depth > 0 {
            if bytes[i] == b'{' {
                depth += 1;
            } else if bytes[i] == b'}' {
                depth -= 1;
            }
            if depth > 0 {
                i += 1;
            }
        }
        let stop_body = &body[b_start..i];
        if i < bytes.len() {
            i += 1;
        }
        let mut raw_decls = Vec::new();
        for d in split_declarations(stop_body) {
            if let Some((k, v)) = d.split_once(':') {
                raw_decls.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
        }
        for tok in sel.split(',') {
            let low = tok.trim().to_ascii_lowercase();
            let t = if low == "from" {
                Some(0.0)
            } else if low == "to" {
                Some(1.0)
            } else if let Some(p) = low.strip_suffix('%') {
                p.trim()
                    .parse::<f32>()
                    .ok()
                    .map(|v| (v * 0.01).clamp(0.0, 1.0))
            } else {
                None
            };
            if let Some(t) = t {
                track.stops.push(KeyframeStop {
                    t,
                    raw_decls: raw_decls.clone(),
                    compiled_decls: Vec::new(),
                });
            }
        }
    }
    track
}

fn parse_selector(
    sel: &str,
    media: Option<MediaQuery>,
    declarations: Vec<(String, String)>,
    custom_vars: Vec<(String, String)>,
) -> Option<StyleRule> {
    // Support `.class:lang(ar)`, ancestor `.btn:hover > .icon`, `[state="selected"]`,
    // descendant `.card .title`, child `.card > .title`, tag, #id, .class1.class2, and multi-pseudos.
    let mut work = sel.trim();
    let mut lang_prefix: Option<String> = None;
    if work.len() >= 7 && work[..6].eq_ignore_ascii_case(":lang(") {
        if let Some(close) = work.find(')') {
            let inner = work[6..close].trim().trim_matches('"').trim_matches('\'');
            if !inner.is_empty() {
                lang_prefix = Some(inner.to_ascii_lowercase());
            }
            work = work[close + 1..].trim();
        }
    }

    let chain = split_selector_combinators(work);
    if chain.is_empty() {
        return None;
    }
    let subject_raw = &chain.last()?.0;
    let mut ancestors = Vec::new();
    let mut specificity = 0u32;

    for (anc_raw, direct_to_next) in &chain[..chain.len() - 1] {
        let (mut anc_sel, anc_lang, anc_spec) = parse_selector_segment(anc_raw);
        if lang_prefix.is_none() {
            lang_prefix = anc_lang;
        }
        anc_sel.direct_child_to_next = *direct_to_next;
        specificity += anc_spec;
        ancestors.push(anc_sel);
    }

    let (subj_sel, subj_lang, subj_spec) = parse_selector_segment(subject_raw);
    if let Some(sl) = subj_lang {
        lang_prefix = Some(sl);
    }
    specificity += subj_spec;
    let first_pseudo = subj_sel.pseudos.first().cloned();
    Some(StyleRule {
        ancestors,
        selector_tag: subj_sel.tag.clone(),
        selector_id: subj_sel.id.clone(),
        selector_classes: subj_sel.classes.clone(),
        pseudo: first_pseudo,
        subject_pseudos: subj_sel.pseudos.clone(),
        attr_filters: subj_sel.attr_filters.clone(),
        subject: subj_sel,
        lang_prefix,
        media,
        declarations,
        custom_vars,
        compiled_decls: Vec::new(),
        specificity,
    })
}

fn split_declarations(body: &str) -> impl Iterator<Item = &str> {
    let mut paren = 0i32;
    body.split(move |ch| {
        match ch {
            '(' => paren += 1,
            ')' => paren -= 1,
            _ => {}
        }
        ch == ';' && paren <= 0
    })
    .map(str::trim)
    .filter(|s| !s.is_empty())
}

fn ascii_lower(s: &str) -> Cow<'_, str> {
    if s.bytes().any(|c| c.is_ascii_uppercase()) {
        Cow::Owned(s.to_ascii_lowercase())
    } else {
        Cow::Borrowed(s)
    }
}

fn cow_layout_token(low: &str) -> Cow<'static, str> {
    match low {
        "row" => Cow::Borrowed("row"),
        "column" => Cow::Borrowed("column"),
        "row-reverse" => Cow::Borrowed("row-reverse"),
        "column-reverse" => Cow::Borrowed("column-reverse"),
        "center" => Cow::Borrowed("center"),
        "flex-start" => Cow::Borrowed("flex-start"),
        "start" => Cow::Borrowed("start"),
        "flex-end" => Cow::Borrowed("flex-end"),
        "end" => Cow::Borrowed("end"),
        "space-between" => Cow::Borrowed("space-between"),
        "space-around" => Cow::Borrowed("space-around"),
        "space-evenly" => Cow::Borrowed("space-evenly"),
        "stretch" => Cow::Borrowed("stretch"),
        "baseline" => Cow::Borrowed("baseline"),
        "auto" => Cow::Borrowed("auto"),
        "left" => Cow::Borrowed("left"),
        "right" => Cow::Borrowed("right"),
        other => Cow::Owned(other.to_string()),
    }
}

fn parse_animation_spec(low: &str) -> Option<UiAnimationSpec> {
    if low == "none" || low.is_empty() {
        return None;
    }
    let mut name: Option<String> = None;
    let mut duration_s = 1.0f32;
    let mut iteration_count = 1.0f32;
    let mut alternate = false;
    for tok in low.split_whitespace() {
        if tok == "infinite" {
            iteration_count = 0.0;
        } else if tok == "alternate" {
            alternate = true;
        } else if let Some(ms) = tok.strip_suffix("ms") {
            if let Ok(v) = ms.parse::<f32>() {
                duration_s = (v * 0.001).max(0.01);
            }
        } else if let Some(sec) = tok.strip_suffix('s') {
            if let Ok(v) = sec.parse::<f32>() {
                duration_s = v.max(0.01);
            }
        } else if let Ok(cnt) = tok.parse::<f32>() {
            iteration_count = cnt.max(0.0);
        } else if name.is_none()
            && !matches!(
                tok,
                "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out"
            )
        {
            name = Some(tok.to_string());
        }
    }
    name.map(|n| UiAnimationSpec {
        name: n,
        duration_s,
        iteration_count,
        alternate,
    })
}

pub fn compile_declaration(key: &str, val: &str) -> CompiledDecl {
    let low = ascii_lower(val.trim());
    match key {
        "display" => CompiledDecl::Display(match low.as_ref() {
            "grid" => UiDisplay::Grid,
            "block" => UiDisplay::Block,
            "none" => UiDisplay::None,
            _ => UiDisplay::Flex,
        }),
        "position" => CompiledDecl::Position(if low == "absolute" {
            UiPosition::Absolute
        } else {
            UiPosition::Relative
        }),
        "overflow" => CompiledDecl::Overflow(match low.as_ref() {
            "hidden" => UiOverflow::Hidden,
            "scroll" | "auto" => UiOverflow::Scroll,
            _ => UiOverflow::Visible,
        }),
        "flex-direction" => CompiledDecl::FlexDirection(cow_layout_token(&low)),
        "flex-wrap" => CompiledDecl::FlexWrap(low.contains("wrap") && low != "nowrap"),
        "flex-grow" | "flex" => low
            .split_whitespace()
            .next()
            .unwrap_or("0")
            .parse::<f32>()
            .map(CompiledDecl::FlexGrow)
            .unwrap_or(CompiledDecl::Noop),
        "flex-shrink" => low
            .parse::<f32>()
            .map(CompiledDecl::FlexShrink)
            .unwrap_or(CompiledDecl::Noop),
        "flex-basis" => CompiledDecl::FlexBasis(parse_length(&low)),
        "justify-content" => CompiledDecl::JustifyContent(cow_layout_token(&low)),
        "align-items" => CompiledDecl::AlignItems(cow_layout_token(&low)),
        "align-self" => CompiledDecl::AlignSelf(cow_layout_token(&low)),
        "grid-template-columns" => {
            let strs = expand_grid_tracks(val);
            let tracks = strs.iter().map(|t| GridTrack::parse(t)).collect();
            CompiledDecl::GridTemplateColumns(strs, tracks)
        }
        "grid-template-rows" => {
            let strs = expand_grid_tracks(val);
            let tracks = strs.iter().map(|t| GridTrack::parse(t)).collect();
            CompiledDecl::GridTemplateRows(strs, tracks)
        }
        "grid-column" => low
            .strip_prefix("span")
            .and_then(|sp| sp.trim().parse::<u16>().ok())
            .map(|n| CompiledDecl::GridColumnSpan(n.max(1)))
            .unwrap_or(CompiledDecl::Noop),
        "grid-row" => low
            .strip_prefix("span")
            .and_then(|sp| sp.trim().parse::<u16>().ok())
            .map(|n| CompiledDecl::GridRowSpan(n.max(1)))
            .unwrap_or(CompiledDecl::Noop),
        "width" => CompiledDecl::Width(parse_length(&low)),
        "height" => CompiledDecl::Height(parse_length(&low)),
        "min-width" => CompiledDecl::MinWidth(parse_length(&low)),
        "min-height" => CompiledDecl::MinHeight(parse_length(&low)),
        "max-width" => CompiledDecl::MaxWidth(parse_length(&low)),
        "max-height" => CompiledDecl::MaxHeight(parse_length(&low)),
        "aspect-ratio" => {
            if let Some((a, b)) = low.split_once('/') {
                if let (Ok(na), Ok(nb)) = (a.trim().parse::<f32>(), b.trim().parse::<f32>()) {
                    if nb.abs() > 1e-4 {
                        return CompiledDecl::AspectRatio(Some(na / nb));
                    }
                }
                CompiledDecl::Noop
            } else if let Ok(r) = low.parse::<f32>() {
                CompiledDecl::AspectRatio(Some(r))
            } else {
                CompiledDecl::Noop
            }
        }
        "top" => CompiledDecl::InsetIdx(0, parse_length(&low)),
        "right" => CompiledDecl::InsetIdx(1, parse_length(&low)),
        "bottom" => CompiledDecl::InsetIdx(2, parse_length(&low)),
        "left" => CompiledDecl::InsetIdx(3, parse_length(&low)),
        "inset" => CompiledDecl::InsetAll(parse_four_lengths(&low)),
        "margin" => CompiledDecl::MarginAll(parse_four_lengths(&low)),
        "margin-top" => CompiledDecl::MarginIdx(0, parse_length(&low)),
        "margin-right" => CompiledDecl::MarginIdx(1, parse_length(&low)),
        "margin-bottom" => CompiledDecl::MarginIdx(2, parse_length(&low)),
        "margin-left" => CompiledDecl::MarginIdx(3, parse_length(&low)),
        "padding" => CompiledDecl::PaddingAll(parse_four_lengths(&low)),
        "padding-top" => CompiledDecl::PaddingIdx(0, parse_length(&low)),
        "padding-right" => CompiledDecl::PaddingIdx(1, parse_length(&low)),
        "padding-bottom" => CompiledDecl::PaddingIdx(2, parse_length(&low)),
        "padding-left" => CompiledDecl::PaddingIdx(3, parse_length(&low)),
        "gap" => {
            let parts: Vec<f32> = low.split_whitespace().filter_map(parse_px).collect();
            if parts.len() == 1 {
                CompiledDecl::GapAll([parts[0], parts[0]])
            } else if parts.len() >= 2 {
                CompiledDecl::GapAll([parts[1], parts[0]])
            } else {
                CompiledDecl::Noop
            }
        }
        "column-gap" => parse_px(&low)
            .map(CompiledDecl::ColumnGap)
            .unwrap_or(CompiledDecl::Noop),
        "row-gap" => parse_px(&low)
            .map(CompiledDecl::RowGap)
            .unwrap_or(CompiledDecl::Noop),
        "z-index" => low
            .parse::<i32>()
            .map(CompiledDecl::ZIndex)
            .unwrap_or(CompiledDecl::Noop),
        "background" | "background-color" => {
            if low.starts_with("linear-gradient(")
                || low.starts_with("radial-gradient(")
                || low.starts_with("conic-gradient(")
            {
                parse_gradient(&low)
                    .map(CompiledDecl::BackgroundGradient)
                    .unwrap_or(CompiledDecl::Noop)
            } else {
                parse_css_color(&low)
                    .map(CompiledDecl::BackgroundSolid)
                    .unwrap_or(CompiledDecl::Noop)
            }
        }
        "color" => parse_css_color(&low)
            .map(CompiledDecl::Color)
            .unwrap_or(CompiledDecl::Noop),
        "border" => {
            let mut bw = None;
            let mut bc = None;
            for tok in split_tokens_respecting_parens(&low) {
                if let Some(px) = parse_px(tok) {
                    bw = Some(px);
                } else if let Some(c) = parse_css_color(tok) {
                    bc = Some(c);
                }
            }
            CompiledDecl::Border(bw, bc)
        }
        "border-width" => parse_px(&low)
            .map(CompiledDecl::BorderWidth)
            .unwrap_or(CompiledDecl::Noop),
        "border-color" => parse_css_color(&low)
            .map(CompiledDecl::BorderColor)
            .unwrap_or(CompiledDecl::Noop),
        "border-gradient" => parse_gradient(&low)
            .map(CompiledDecl::BorderGradient)
            .unwrap_or(CompiledDecl::Noop),
        "shape" => CompiledDecl::ShapeOverride(match low.as_ref() {
            "diamond" => 5,
            "sparkle" | "star4" => 6,
            "flare" | "beam" | "aurora" => 7,
            _ => 0,
        }),
        "text-gradient" => {
            if low == "none" {
                CompiledDecl::TextGradient(None)
            } else if let Some(g) = parse_gradient(&low) {
                if g.kind != GradientKind::None {
                    CompiledDecl::TextGradient(Some((g.color0, g.color1)))
                } else {
                    CompiledDecl::Noop
                }
            } else {
                let mut cols = Vec::new();
                let comma_parts = split_args_respecting_parens(&low);
                if comma_parts.len() >= 2 {
                    for p in comma_parts {
                        if let Some(c) = parse_css_color(p.trim()) {
                            cols.push(c);
                        }
                    }
                } else {
                    for tok in split_tokens_respecting_parens(&low) {
                        if let Some(c) = parse_css_color(tok) {
                            cols.push(c);
                        }
                    }
                }
                if cols.len() >= 2 {
                    CompiledDecl::TextGradient(Some((cols[0], cols[1])))
                } else {
                    CompiledDecl::Noop
                }
            }
        }
        "border-radius" => {
            let vals: Vec<f32> = low.split_whitespace().filter_map(parse_px).collect();
            let radii = match vals.len() {
                1 => [vals[0]; 4],
                2 => [vals[0], vals[1], vals[0], vals[1]],
                3 => [vals[0], vals[1], vals[2], vals[1]],
                n if n >= 4 => [vals[0], vals[1], vals[2], vals[3]],
                _ => [0.0; 4],
            };
            CompiledDecl::BorderRadius(radii)
        }
        "chamfer" | "chamfer-size" => parse_px(&low)
            .map(CompiledDecl::Chamfer)
            .unwrap_or(CompiledDecl::Noop),
        "box-shadow" => CompiledDecl::BoxShadow(parse_box_shadow(&low)),
        "opacity" => low
            .parse::<f32>()
            .map(|o| CompiledDecl::Opacity(o.clamp(0.0, 1.0)))
            .unwrap_or(CompiledDecl::Noop),
        "pointer-events" => CompiledDecl::PointerEvents(low != "none"),
        "blend-mode" | "mix-blend-mode" => CompiledDecl::BlendMode(match low.as_ref() {
            "premultiplied" | "premultiplied-alpha" => UiBlendMode::PremultipliedAlpha,
            "additive" | "add" => UiBlendMode::Additive,
            "multiply" => UiBlendMode::Multiply,
            "screen" => UiBlendMode::Screen,
            _ => UiBlendMode::Normal,
        }),
        "layer" => CompiledDecl::Layer(if low == "retainer" {
            UiLayerMode::Retainer
        } else {
            UiLayerMode::Normal
        }),
        "backdrop-blur" | "backdrop-filter" => {
            if let Some(inner) = low.strip_prefix("blur(").and_then(|x| x.strip_suffix(')')) {
                CompiledDecl::BackdropBlur(parse_px(inner).unwrap_or(0.0))
            } else if let Some(v) = parse_px(&low) {
                CompiledDecl::BackdropBlur(v)
            } else {
                CompiledDecl::Noop
            }
        }
        "backdrop-brightness" => {
            if let Some(pct) = low.strip_suffix('%') {
                pct.trim()
                    .parse::<f32>()
                    .map(|v| CompiledDecl::BackdropBrightness((v / 100.0 - 1.0).clamp(-1.0, 1.0)))
                    .unwrap_or(CompiledDecl::Noop)
            } else {
                low.parse::<f32>()
                    .map(|v| CompiledDecl::BackdropBrightness(v.clamp(-1.0, 1.0)))
                    .unwrap_or(CompiledDecl::Noop)
            }
        }
        "backdrop-saturate" => {
            if let Some(pct) = low.strip_suffix('%') {
                pct.trim()
                    .parse::<f32>()
                    .map(|v| CompiledDecl::BackdropSaturate((v / 100.0).clamp(0.0, 3.0)))
                    .unwrap_or(CompiledDecl::Noop)
            } else {
                low.parse::<f32>()
                    .map(|v| CompiledDecl::BackdropSaturate(v.clamp(0.0, 3.0)))
                    .unwrap_or(CompiledDecl::Noop)
            }
        }
        "mask-fade" => CompiledDecl::MaskFade(match low.as_ref() {
            "left" => 1,
            "right" => 2,
            "top" => 3,
            "bottom" => 4,
            "edges-x" | "horizontal" => 5,
            "edges-y" | "vertical" => 6,
            "radial" => 7,
            _ => 0,
        }),
        "surface-pattern" => CompiledDecl::SurfacePattern(match low.as_ref() {
            "paper" | "grain" => 1,
            "stripes" | "diagonal-stripes" => 2,
            "brushed" | "brushed-metal" => 3,
            _ => 0,
        }),
        "emissive" | "ui-emissive" => low
            .parse::<f32>()
            .map(|e| CompiledDecl::Emissive(e.max(0.0)))
            .unwrap_or(CompiledDecl::Noop),
        "ui-material" => {
            if low == "none" || low.is_empty() {
                CompiledDecl::UiMaterial(None)
            } else {
                CompiledDecl::UiMaterial(Some(val.trim().to_string()))
            }
        }
        "material-params" | "mat-params" => {
            let mut params = [0.0f32; 8];
            let mut mask = 0u8;
            for (i, tok) in low
                .split(|c: char| c == ',' || c.is_ascii_whitespace())
                .filter(|t| !t.is_empty())
                .enumerate()
            {
                if i < 8 {
                    if let Ok(v) = tok.parse::<f32>() {
                        params[i] = v;
                        mask |= 1u8 << i;
                    }
                }
            }
            CompiledDecl::MaterialParams(params, mask)
        }
        "material-tex0" | "mat-tex0" => CompiledDecl::MaterialTex(0, parse_opt_tex(val)),
        "material-tex1" | "mat-tex1" => CompiledDecl::MaterialTex(1, parse_opt_tex(val)),
        "material-tex2" | "mat-tex2" => CompiledDecl::MaterialTex(2, parse_opt_tex(val)),
        "material-tex3" | "mat-tex3" => CompiledDecl::MaterialTex(3, parse_opt_tex(val)),
        "material-tex4" | "mat-tex4" => CompiledDecl::MaterialTex(4, parse_opt_tex(val)),
        "material-tex5" | "mat-tex5" => CompiledDecl::MaterialTex(5, parse_opt_tex(val)),
        "stencil-op" => CompiledDecl::StencilOp(parse_stencil_op(&low)),
        "stencil-ref" => low
            .parse::<u32>()
            .map(|v| CompiledDecl::StencilRef(v.min(255) as u8))
            .unwrap_or(CompiledDecl::Noop),
        "color-write" => {
            CompiledDecl::ColorWrite(!matches!(low.as_ref(), "false" | "0" | "none" | "off"))
        }
        "font-render" => CompiledDecl::FontRender(match low.as_ref() {
            "sdf-r8" | "sdf" | "r8-sdf" | "r8" => UiFontRenderMode::SdfR8,
            "msdf" => UiFontRenderMode::Msdf,
            "coverage" | "hinted" => UiFontRenderMode::Coverage,
            "gpu-vector" | "vector" | "slug" => UiFontRenderMode::GpuVector,
            _ => UiFontRenderMode::Auto,
        }),
        "text-outline" => {
            let mut ow = None;
            let mut oc = None;
            for tok in split_tokens_respecting_parens(&low) {
                if let Some(px) = parse_px(tok) {
                    ow = Some((px * 0.08).clamp(0.0, 0.42));
                } else if let Some(c) = parse_css_color(tok) {
                    oc = Some(c);
                }
            }
            CompiledDecl::TextOutline(ow, oc)
        }
        "text-outline-width" => parse_px(&low)
            .map(|px| CompiledDecl::TextOutlineWidth((px * 0.08).clamp(0.0, 0.42)))
            .unwrap_or(CompiledDecl::Noop),
        "text-outline-color" => parse_css_color(&low)
            .map(CompiledDecl::TextOutlineColor)
            .unwrap_or(CompiledDecl::Noop),
        "text-shadow" => CompiledDecl::TextShadow(low != "none" && low != "false" && low != "0"),
        "ring-fill" => low
            .parse::<f32>()
            .map(|v| CompiledDecl::RingFill(v.clamp(0.0, 1.0)))
            .unwrap_or(CompiledDecl::Noop),
        "ring-thickness" => low
            .parse::<f32>()
            .map(|v| CompiledDecl::RingThickness(v.clamp(0.01, 0.49)))
            .unwrap_or(CompiledDecl::Noop),
        "ring-start-deg" => low
            .trim_end_matches("deg")
            .parse::<f32>()
            .map(CompiledDecl::RingStartDeg)
            .unwrap_or(CompiledDecl::Noop),
        "nine-slice" => {
            let vals: Vec<f32> = low.split_whitespace().filter_map(parse_px).collect();
            if vals.len() == 1 {
                CompiledDecl::NineSlice([vals[0]; 4])
            } else if vals.len() >= 4 {
                CompiledDecl::NineSlice([vals[0], vals[1], vals[2], vals[3]])
            } else {
                CompiledDecl::Noop
            }
        }
        "transform" => CompiledDecl::Transform(parse_transforms(&low)),
        "transform-origin" => {
            let toks: Vec<&str> = low.split_whitespace().collect();
            if toks.len() >= 2 {
                CompiledDecl::TransformOrigin([
                    parse_origin_axis(toks[0]),
                    parse_origin_axis(toks[1]),
                ])
            } else {
                CompiledDecl::Noop
            }
        }
        "hit-shape" | "clip-shape" => parse_hit_shape(&low)
            .map(CompiledDecl::HitShape)
            .unwrap_or(CompiledDecl::Noop),
        "spring" => {
            let vals: Vec<f32> = low
                .split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect();
            if vals.len() >= 2 {
                CompiledDecl::Spring(SpringSpec {
                    stiffness: vals[0],
                    damping: vals[1],
                    mass: vals.get(2).copied().unwrap_or(1.0).max(0.05),
                })
            } else {
                CompiledDecl::Noop
            }
        }
        "font-family" => {
            let kind = if low.contains("mono")
                || low.contains("code")
                || low.contains("jetbrains")
                || low.contains("maple")
                || low.contains("cascadia")
                || low.contains("consolas")
            {
                FontFamilyKind::Mono
            } else {
                FontFamilyKind::Ui
            };
            CompiledDecl::FontFamily(kind)
        }
        "font-size" => parse_px(&low)
            .map(|v| CompiledDecl::FontSize(v.max(6.0)))
            .unwrap_or(CompiledDecl::Noop),
        "font-weight" => {
            let w = match low.as_ref() {
                "normal" | "regular" => 400,
                "medium" => 500,
                "semibold" | "demibold" | "semi-bold" => 600,
                "bold" | "extrabold" | "black" => 700,
                other => match other.parse::<u16>() {
                    Ok(v) if v < 450 => 400,
                    Ok(v) if v < 550 => 500,
                    Ok(v) if v < 650 => 600,
                    Ok(_) => 700,
                    Err(_) => 400,
                },
            };
            CompiledDecl::FontWeight(w)
        }
        "line-height" => low
            .parse::<f32>()
            .map(|v| CompiledDecl::LineHeight(v.max(0.8)))
            .unwrap_or(CompiledDecl::Noop),
        "text-align" => CompiledDecl::TextAlign(cow_layout_token(&low)),
        "letter-spacing" => parse_px(&low)
            .map(CompiledDecl::LetterSpacing)
            .unwrap_or(CompiledDecl::Noop),
        "direction" => {
            if low == "rtl" {
                CompiledDecl::Direction(Some(true))
            } else if low == "ltr" {
                CompiledDecl::Direction(Some(false))
            } else {
                CompiledDecl::Direction(None)
            }
        }
        "writing-mode" => match low.as_ref() {
            "vertical-rl" => CompiledDecl::WritingMode(WritingMode::VerticalRl),
            "horizontal-tb" => CompiledDecl::WritingMode(WritingMode::HorizontalTb),
            _ => CompiledDecl::Noop,
        },
        "text-fit" => CompiledDecl::TextFit(match low.as_ref() {
            "compact-fallback" | "compact" | "auto" => UiTextFit::CompactFallback,
            "shrink" | "fit" | "scale-down" => UiTextFit::Shrink,
            "ellipsis" | "truncate" => UiTextFit::Ellipsis,
            _ => UiTextFit::None,
        }),
        "white-space" => CompiledDecl::WhiteSpaceNowrap(matches!(low.as_ref(), "nowrap" | "pre")),
        "rtl-flip" => CompiledDecl::RtlFlip(match low.as_ref() {
            "true" | "1" | "yes" | "mirror" => Some(true),
            "false" | "0" | "no" | "none" => Some(false),
            _ => None,
        }),
        "animation" => CompiledDecl::Animation(parse_animation_spec(&low)),
        _ => CompiledDecl::Noop,
    }
}

pub fn apply_compiled_decl(s: &mut UiComputedStyle, decl: &CompiledDecl) {
    match decl {
        CompiledDecl::Display(v) => s.display = *v,
        CompiledDecl::Position(v) => s.position = *v,
        CompiledDecl::Overflow(v) => s.overflow = *v,
        CompiledDecl::FlexDirection(v) => s.flex_direction = v.clone(),
        CompiledDecl::FlexWrap(v) => s.flex_wrap = *v,
        CompiledDecl::FlexGrow(v) => s.flex_grow = *v,
        CompiledDecl::FlexShrink(v) => s.flex_shrink = *v,
        CompiledDecl::FlexBasis(v) => s.flex_basis = *v,
        CompiledDecl::JustifyContent(v) => s.justify_content = v.clone(),
        CompiledDecl::AlignItems(v) => s.align_items = v.clone(),
        CompiledDecl::AlignSelf(v) => s.align_self = v.clone(),
        CompiledDecl::GridTemplateColumns(strs, tracks) => {
            s.grid_template_columns = strs.clone();
            s.grid_cols_compiled = tracks.iter().map(|t| t.to_taffy()).collect();
        }
        CompiledDecl::GridTemplateRows(strs, tracks) => {
            s.grid_template_rows = strs.clone();
            s.grid_rows_compiled = tracks.iter().map(|t| t.to_taffy()).collect();
        }
        CompiledDecl::GridColumnSpan(v) => s.grid_column_span = *v,
        CompiledDecl::GridRowSpan(v) => s.grid_row_span = *v,
        CompiledDecl::Width(v) => s.width = *v,
        CompiledDecl::Height(v) => s.height = *v,
        CompiledDecl::MinWidth(v) => s.min_width = *v,
        CompiledDecl::MinHeight(v) => s.min_height = *v,
        CompiledDecl::MaxWidth(v) => s.max_width = *v,
        CompiledDecl::MaxHeight(v) => s.max_height = *v,
        CompiledDecl::AspectRatio(v) => s.aspect_ratio = *v,
        CompiledDecl::InsetIdx(i, v) => s.inset[*i as usize] = *v,
        CompiledDecl::InsetAll(v) => s.inset = *v,
        CompiledDecl::MarginIdx(i, v) => s.margin[*i as usize] = *v,
        CompiledDecl::MarginAll(v) => s.margin = *v,
        CompiledDecl::PaddingIdx(i, v) => s.padding[*i as usize] = *v,
        CompiledDecl::PaddingAll(v) => s.padding = *v,
        CompiledDecl::GapAll(v) => s.gap = *v,
        CompiledDecl::ColumnGap(v) => s.gap[0] = *v,
        CompiledDecl::RowGap(v) => s.gap[1] = *v,
        CompiledDecl::ZIndex(v) => s.z_index = *v,
        CompiledDecl::BackgroundSolid(c) => {
            s.background_color = *c;
            s.gradient.kind = GradientKind::None;
        }
        CompiledDecl::BackgroundGradient(g) => {
            s.gradient = g.clone();
            s.background_color = g.color0;
        }
        CompiledDecl::Color(c) => {
            s.color = *c;
            s.color_explicit = true;
        }
        CompiledDecl::Border(bw, bc) => {
            if let Some(w) = bw {
                s.border_width = *w;
            }
            if let Some(c) = bc {
                s.border_color = *c;
            }
        }
        CompiledDecl::BorderWidth(v) => s.border_width = *v,
        CompiledDecl::BorderColor(c) => s.border_color = *c,
        CompiledDecl::BorderGradient(g) => s.border_gradient = g.clone(),
        CompiledDecl::ShapeOverride(v) => s.shape_override = *v,
        CompiledDecl::TextGradient(opt) => match opt {
            Some((c0, c1)) => {
                s.color = *c0;
                s.color_explicit = true;
                s.text_gradient_bot = Some(*c1);
            }
            None => s.text_gradient_bot = None,
        },
        CompiledDecl::BorderRadius(r) => s.border_radius = *r,
        CompiledDecl::Chamfer(v) => {
            s.chamfer_px = *v;
            if matches!(s.hit_shape, HitShapeSpec::RoundedRect | HitShapeSpec::Rect) {
                s.hit_shape = HitShapeSpec::Chamfer45(*v);
            }
        }
        CompiledDecl::BoxShadow(bs) => s.box_shadow = *bs,
        CompiledDecl::Opacity(v) => s.opacity = *v,
        CompiledDecl::PointerEvents(v) => s.pointer_events = *v,
        CompiledDecl::BlendMode(v) => s.blend_mode = *v,
        CompiledDecl::Layer(v) => s.layer = *v,
        CompiledDecl::BackdropBlur(v) => s.backdrop_blur = *v,
        CompiledDecl::BackdropBrightness(v) => s.backdrop_brightness = *v,
        CompiledDecl::BackdropSaturate(v) => s.backdrop_saturate = *v,
        CompiledDecl::MaskFade(v) => s.mask_fade = *v,
        CompiledDecl::SurfacePattern(v) => s.surface_pattern = *v,
        CompiledDecl::Emissive(v) => s.emissive = *v,
        CompiledDecl::UiMaterial(m) => s.ui_material = m.clone(),
        CompiledDecl::MaterialParams(params, mask) => {
            for i in 0..8 {
                if (mask & (1u8 << i)) != 0 {
                    s.material_params[i] = params[i];
                }
            }
        }
        CompiledDecl::MaterialTex(idx, t) => s.material_textures[*idx as usize] = t.clone(),
        CompiledDecl::StencilOp(v) => s.stencil_op = *v,
        CompiledDecl::StencilRef(v) => s.stencil_ref = *v,
        CompiledDecl::ColorWrite(v) => s.color_write = *v,
        CompiledDecl::FontRender(v) => s.font_render = *v,
        CompiledDecl::TextOutline(ow, oc) => {
            if let Some(w) = ow {
                s.text_outline_width = *w;
            }
            if let Some(c) = oc {
                s.text_outline_color = *c;
                if ow.is_none() && s.text_outline_width <= 0.001 {
                    s.text_outline_width = 0.14;
                }
            }
        }
        CompiledDecl::TextOutlineWidth(w) => s.text_outline_width = *w,
        CompiledDecl::TextOutlineColor(c) => s.text_outline_color = *c,
        CompiledDecl::TextShadow(v) => s.text_shadow = *v,
        CompiledDecl::RingFill(v) => s.ring_fill = *v,
        CompiledDecl::RingThickness(v) => s.ring_thickness = *v,
        CompiledDecl::RingStartDeg(v) => s.ring_start_deg = *v,
        CompiledDecl::NineSlice(v) => s.nine_slice = *v,
        CompiledDecl::Transform(ops) => s.transforms = ops.clone(),
        CompiledDecl::TransformOrigin(o) => s.transform_origin = *o,
        CompiledDecl::HitShape(hs) => s.hit_shape = hs.clone(),
        CompiledDecl::Spring(sp) => s.spring = Some(*sp),
        CompiledDecl::FontFamily(k) => {
            s.font_family = *k;
            s.font_family_explicit = true;
        }
        CompiledDecl::FontSize(v) => {
            s.font_size = *v;
            s.font_size_explicit = true;
        }
        CompiledDecl::FontWeight(w) => {
            s.font_weight = *w;
            s.font_bold = *w >= 600;
            s.font_weight_explicit = true;
        }
        CompiledDecl::LineHeight(v) => {
            s.line_height = *v;
            s.line_height_explicit = true;
        }
        CompiledDecl::TextAlign(v) => {
            s.text_align = v.clone();
            s.text_align_explicit = true;
        }
        CompiledDecl::LetterSpacing(v) => {
            s.letter_spacing = *v;
            s.letter_spacing_explicit = true;
        }
        CompiledDecl::Direction(opt) => match opt {
            Some(v) => {
                s.rtl = *v;
                s.direction_explicit = Some(*v);
            }
            None => s.direction_explicit = None,
        },
        CompiledDecl::WritingMode(mode) => {
            s.writing_mode = *mode;
            s.writing_mode_explicit = true;
        }
        CompiledDecl::TextFit(v) => s.text_fit = *v,
        CompiledDecl::WhiteSpaceNowrap(v) => s.white_space_nowrap = *v,
        CompiledDecl::RtlFlip(v) => s.rtl_flip = *v,
        CompiledDecl::Animation(a) => s.animation = a.clone(),
        CompiledDecl::Dynamic(k, v) => apply_declaration(s, k, v),
        CompiledDecl::Noop => {}
    }
}

pub fn apply_declaration(s: &mut UiComputedStyle, key: &str, val: &str) {
    let decl = compile_declaration(key, val);
    apply_compiled_decl(s, &decl);
}

fn parse_opt_tex(val: &str) -> Option<String> {
    let t = val.trim().trim_matches('"').trim_matches('\'');
    if t.is_empty() || t.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(t.to_string())
    }
}

fn expand_grid_tracks(val: &str) -> Vec<String> {
    let t = val.trim();
    if let Some(inner) = t.strip_prefix("repeat(").and_then(|x| x.strip_suffix(')')) {
        if let Some((cnt_s, track_s)) = inner.split_once(',') {
            if let Ok(cnt) = cnt_s.trim().parse::<usize>() {
                return vec![track_s.trim().to_string(); cnt.min(64)];
            }
        }
    }
    t.split_whitespace().map(String::from).collect()
}

pub fn parse_length(s: &str) -> UiLength {
    let t = s.trim();
    if t == "auto" || t.is_empty() {
        return UiLength::Auto;
    }
    if let Some(p) = t.strip_suffix('%') {
        if let Ok(v) = p.trim().parse::<f32>() {
            return UiLength::Percent(v);
        }
    }
    if let Some(v) = parse_px(t) {
        return UiLength::Px(v);
    }
    UiLength::Auto
}

pub fn parse_px(s: &str) -> Option<f32> {
    let t = s.trim().trim_end_matches("px").trim();
    t.parse::<f32>().ok()
}

fn parse_four_lengths(s: &str) -> [UiLength; 4] {
    let vals: Vec<UiLength> = s.split_whitespace().map(parse_length).collect();
    match vals.len() {
        1 => [vals[0]; 4],
        2 => [vals[0], vals[1], vals[0], vals[1]],
        3 => [vals[0], vals[1], vals[2], vals[1]],
        n if n >= 4 => [vals[0], vals[1], vals[2], vals[3]],
        _ => [UiLength::Px(0.0); 4],
    }
}

pub fn parse_css_color(v: &str) -> Option<[f32; 4]> {
    let s = v.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f32 / 255.0;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f32 / 255.0;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f32 / 255.0;
            return Some([r, g, b, 1.0]);
        } else if hex.len() == 8 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f32 / 255.0;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f32 / 255.0;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f32 / 255.0;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()? as f32 / 255.0;
            return Some([r, g, b, a]);
        } else if hex.len() == 3 {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? as f32 / 15.0;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? as f32 / 15.0;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? as f32 / 15.0;
            return Some([r, g, b, 1.0]);
        }
    }
    if let Some(inner) = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))
        .and_then(|x| x.strip_suffix(')'))
    {
        let parts: Vec<f32> = inner
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();
        if parts.len() >= 3 {
            let scale = if parts[0] > 1.0 || parts[1] > 1.0 || parts[2] > 1.0 {
                255.0
            } else {
                1.0
            };
            let a = parts.get(3).copied().unwrap_or(1.0);
            return Some([parts[0] / scale, parts[1] / scale, parts[2] / scale, a]);
        }
    }
    match s.as_str() {
        "white" => Some([1.0, 1.0, 1.0, 1.0]),
        "black" => Some([0.0, 0.0, 0.0, 1.0]),
        "red" => Some([0.95, 0.2, 0.2, 1.0]),
        "green" => Some([0.2, 0.9, 0.3, 1.0]),
        "blue" => Some([0.2, 0.5, 0.95, 1.0]),
        "cyan" => Some([0.0, 0.94, 1.0, 1.0]),
        "amber" | "gold" => Some([0.96, 0.72, 0.16, 1.0]),
        "transparent" => Some([0.0, 0.0, 0.0, 0.0]),
        _ => None,
    }
}

fn parse_gradient(s: &str) -> Option<UiGradient> {
    let (kind, rest) = if let Some(r) = s.strip_prefix("linear-gradient(") {
        (GradientKind::Linear, r.strip_suffix(')')?)
    } else if let Some(r) = s.strip_prefix("radial-gradient(") {
        (GradientKind::Radial, r.strip_suffix(')')?)
    } else if let Some(r) = s.strip_prefix("conic-gradient(") {
        (GradientKind::Conic, r.strip_suffix(')')?)
    } else {
        return None;
    };
    let args = split_args_respecting_parens(rest);
    let mut angle_deg = 90.0f32;
    let mut colors: Vec<[f32; 4]> = Vec::new();
    for a in args {
        let t = a.trim();
        if let Some(deg) = t.strip_suffix("deg") {
            if let Ok(v) = deg.trim().parse::<f32>() {
                angle_deg = v;
                continue;
            }
        }
        let col_tok = t.split_whitespace().next().unwrap_or(t);
        if let Some(c) = parse_css_color(col_tok) {
            colors.push(c);
        }
    }
    if colors.len() < 2 {
        return None;
    }
    Some(UiGradient {
        kind,
        angle_deg,
        color0: colors[0],
        color1: colors[1],
        color2: colors.get(2).copied().unwrap_or(colors[1]),
        has_third_stop: colors.len() >= 3,
    })
}

fn parse_box_shadow(s: &str) -> UiBoxShadow {
    if s == "none" {
        return UiBoxShadow::default();
    }
    let mut bs = UiBoxShadow {
        enabled: true,
        color: [0.0, 0.0, 0.0, 0.55],
        ..Default::default()
    };
    let mut nums = Vec::new();
    for tok in split_tokens_respecting_parens(s) {
        if tok == "inset" {
            bs.inset = true;
        } else if let Some(c) = parse_css_color(tok) {
            bs.color = c;
        } else if let Some(px) = parse_px(tok) {
            nums.push(px);
        }
    }
    if nums.len() >= 2 {
        bs.offset_x = nums[0];
        bs.offset_y = nums[1];
        bs.blur_px = nums.get(2).copied().unwrap_or(8.0);
        bs.spread_px = nums.get(3).copied().unwrap_or(0.0);
    }
    bs
}

fn parse_transforms(s: &str) -> Vec<UiTransformOp> {
    let mut ops = Vec::new();
    let mut cur = s;
    while let Some(open) = cur.find('(') {
        let name = cur[..open].trim().split_whitespace().last().unwrap_or("");
        let Some(close) = cur[open..].find(')') else {
            break;
        };
        let inner = &cur[open + 1..open + close];
        let vals: Vec<f32> = inner
            .split(',')
            .filter_map(|x| {
                x.trim()
                    .trim_end_matches("px")
                    .trim_end_matches("deg")
                    .parse::<f32>()
                    .ok()
            })
            .collect();
        match name {
            "translate" | "translate2d" if vals.len() >= 2 => {
                ops.push(UiTransformOp::Translate3d(vals[0], vals[1], 0.0));
            }
            "translate3d" if vals.len() >= 3 => {
                ops.push(UiTransformOp::Translate3d(vals[0], vals[1], vals[2]));
            }
            "rotate" | "rotatez" if !vals.is_empty() => {
                ops.push(UiTransformOp::RotateZ(vals[0]));
            }
            "rotatex" if !vals.is_empty() => {
                ops.push(UiTransformOp::RotateX(vals[0]));
            }
            "rotatey" if !vals.is_empty() => {
                ops.push(UiTransformOp::RotateY(vals[0]));
            }
            "rotate3d" if vals.len() >= 4 => {
                ops.push(UiTransformOp::Rotate3d(vals[0], vals[1], vals[2], vals[3]));
            }
            "scale" if !vals.is_empty() => {
                ops.push(UiTransformOp::Scale(
                    vals[0],
                    vals.get(1).copied().unwrap_or(vals[0]),
                ));
            }
            "skew" if !vals.is_empty() => {
                ops.push(UiTransformOp::Skew(
                    vals[0],
                    vals.get(1).copied().unwrap_or(0.0),
                ));
            }
            "perspective" if !vals.is_empty() => {
                ops.push(UiTransformOp::Perspective(vals[0]));
            }
            _ => {}
        }
        cur = &cur[open + close + 1..];
    }
    ops
}

fn parse_origin_axis(tok: &str) -> f32 {
    match tok {
        "left" | "top" => 0.0,
        "right" | "bottom" => 1.0,
        "center" => 0.5,
        other => other
            .trim_end_matches('%')
            .parse::<f32>()
            .map(|p| p * 0.01)
            .unwrap_or(0.5),
    }
}

fn parse_hit_shape(s: &str) -> Option<HitShapeSpec> {
    if s == "rect" {
        return Some(HitShapeSpec::Rect);
    }
    if s == "rounded-rect" {
        return Some(HitShapeSpec::RoundedRect);
    }
    if let Some(inner) = s.strip_prefix("chamfer(").and_then(|x| x.strip_suffix(')')) {
        return Some(HitShapeSpec::Chamfer45(parse_px(inner).unwrap_or(16.0)));
    }
    if let Some(inner) = s.strip_prefix("polygon(").and_then(|x| x.strip_suffix(')')) {
        let mut pts = Vec::new();
        for pair in inner.split(',') {
            let xy: Vec<f32> = pair
                .split_whitespace()
                .filter_map(|v| {
                    if let Some(p) = v.strip_suffix('%') {
                        p.parse::<f32>().ok().map(|x| x * 0.01)
                    } else {
                        v.parse::<f32>().ok()
                    }
                })
                .collect();
            if xy.len() >= 2 {
                pts.push([xy[0], xy[1]]);
            }
        }
        if pts.len() >= 3 {
            return Some(HitShapeSpec::Polygon(pts));
        }
    }
    if let Some(inner) = s.strip_prefix("ring(").and_then(|x| x.strip_suffix(')')) {
        let vals: Vec<f32> = inner
            .split(',')
            .filter_map(|v| v.trim().trim_end_matches("deg").parse::<f32>().ok())
            .collect();
        if vals.len() >= 2 {
            return Some(HitShapeSpec::RingArc {
                inner_ratio: vals[0],
                outer_ratio: vals[1],
                start_deg: vals.get(2).copied().unwrap_or(0.0),
                sweep_deg: vals.get(3).copied().unwrap_or(360.0),
            });
        }
    }
    if let Some(inner) = s
        .strip_prefix("alpha-mask(")
        .and_then(|x| x.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').collect();
        if !parts.is_empty() {
            return Some(HitShapeSpec::AlphaMask {
                mask_id: parts[0].trim().to_string(),
                threshold: parts
                    .get(1)
                    .and_then(|x| x.trim().parse().ok())
                    .unwrap_or(0.5),
            });
        }
    }
    None
}

fn split_args_respecting_parens(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth <= 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

fn split_tokens_respecting_parens(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    let mut depth = 0i32;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => {
                if start.is_none() {
                    start = Some(i);
                }
                depth += 1;
            }
            ')' => depth -= 1,
            c if c.is_ascii_whitespace() && depth <= 0 => {
                if let Some(st) = start.take() {
                    out.push(&s[st..i]);
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(i);
                }
            }
        }
    }
    if let Some(st) = start {
        out.push(&s[st..]);
    }
    out
}
