//! UI compositor producing render packets for the active backend.

mod async_page;
#[cfg(feature = "dev-tools")]
mod observable_parts;
pub use async_page::{UiPageLoader, UiPageTicket};
mod binding_updates;
pub mod extensions;
mod focus_input;
mod guide_api;
mod hit_test;
#[cfg(feature = "dev-tools")]
mod inspector;
mod layout;
mod paint;
mod retainer;
mod stencil;
mod wave1_widgets;
mod widget_templates;
mod widgets;
use stencil::{Footprint, StencilCoverage};
use widgets::{emit_vector_mesh_node, parse_tree_columns_attr};

use crate::accessibility::{
    AccessibilityAction, AccessibilityActionResult, AccessibilityNode, AccessibilityRole,
    AccessibilityTreeSnapshot, stable_accessibility_node_id,
};
use crate::code_editor::CodeEditorState;
use crate::color_ramp::ColorRampState;
use crate::curve_editor::CurveEditorState;
use crate::display::{
    ClipboardProvider, DisplayWindowHostService, ImeCompositionEvent, TextInputAreaRect,
};
use crate::dynamic_atlas::UiDynamicAtlas;
use crate::editor_widgets::{
    ActivePointerCapture, ActiveTooltipState, DragNumberEditState, OpenColorPickerState,
    OpenComboBoxState, OpenContextMenuState, axis_badge_color, build_color_picker_gradient_meshes,
    eval_math_expr, format_drag_number, infer_precision, parse_color_or_default, rgb_to_hsv,
};
use crate::guide_primitives::{
    GuideEventRecord, GuideHighlightBox, GuideSpotlightGpuParams, GuideSpotlightOverlay,
    GuideVirtualTarget, InputOrigin, KeyDispatchReceipt, RevealStep, parse_reveal_chain_str,
    solve_tooltip_avoidance_rect,
};
use crate::localization::{
    LocArg, LocalizationService, parse_loc_args_str, pseudo_localize_string,
};
use crate::math::{Mat4, Quat, Vec3};
use crate::math_hit::{
    AlphaMaskTexture, FocusDir, SpringState, UiAccessibilityNode, build_node_transform_4x4,
    sample_hit_contour_points, screen_to_node_local, sdf_chamfer_box, sdf_rounded_box,
    solve_directional_focus, test_local_hit_shape, transform_point_2d,
};
use crate::node_graph_canvas::NodeGraphState;
use crate::rhmotion::{
    RhMotionAssetV2, RhMotionPlayerV2, UiVectorBatch, UiVectorVertex, material_name_to_id,
};
use crate::rhui::{
    UiComponentRegistry, UiPanelSpace, UiTemplateNode, UiViewModel, WorldPanel3dMode, parse_rhui,
};
use crate::rich_text_editor::{MemoryClipboardProvider, RichTextEditor};
use crate::style::{
    GradientKind, NodePseudoState, RhssStylesheet, SafeAreaInsets, StyleMediaEnv, StyleNodeContext,
    UiBlendMode, UiComputedStyle, UiDisplay, UiFontRenderMode, UiLayerMode, UiOverflow,
    UiStencilOp, UiStencilState, UiTextFit, normalize_dpi_scale, parse_css_color,
    parse_selector_segment, parse_stencil_op, snap_dp_to_physical_px, snap_size_rect_dp,
    snap_stroke_dp,
};
use crate::text_atlas::{
    CoverageGlyphAtlas, GlyphRenderTrack, MsdfGlyphAtlas, PositionedGlyph, SdfR8GlyphAtlas,
    layout_rich_text, layout_rich_text_v2, layout_vertical_rl_glyphs,
    measure_rich_text_bounds_scaled, measure_vertical_rl_bounds_scaled,
};
use crate::timeline_canvas::TimelineState;
use crate::tree_data_grid::{TreeCellValue, TreeColumnSpec, TreeNodeId, VirtualTreeDataGrid};
use crate::vm_slots::{VmDirtyClass, VmSlotRegistry};
use crate::widget_theme::{
    GamepadNavAction, InertiaState, NodeGraphTheme, TimelineTheme, TreeGridTheme,
};
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use taffy::prelude as tf;

/// Mobile/Desktop GPU quality tier protocol (Spec Decision D4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UiQualityTier {
    /// Full PC quality: multi-layer real-time Dual-Kawase blur + full Retainer + UI Bloom.
    #[default]
    DesktopQuality,
    /// Android High: max 1 shared 1/4-res scene Dual-Kawase blur per frame + Retainer dirty-flag reuse.
    ForwardLiteHigh,
    /// Android Low / Thermal fallback: 0 Kawase blur passes, frosted tint + procedural micro-noise.
    ForwardLiteLow,
}

/// GPU-instanced SDF primitive record (192 bytes, 16-byte aligned, matches `ui_sdf_primitive.slang`!).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, Serialize, Deserialize)]
pub struct UiSdfInstance {
    /// `[x, y, width, height]` in pixels
    pub rect: [f32; 4],
    /// `[radius_tl, radius_tr, radius_br, radius_bl]` in pixels
    pub radii: [f32; 4],
    /// Fill color0 (solid or gradient start)
    pub color0: [f32; 4],
    /// Fill color1 (gradient end)
    pub color1: [f32; 4],
    /// Border color RGBA
    pub border_color: [f32; 4],
    /// Shadow color RGBA
    pub shadow_color: [f32; 4],
    /// `[border_width, chamfer_px, shape_kind (0=round,1=chamfer,2=ring,3=circle,4=9slice), grad_kind (0=solid,1=lin,2=rad,3=conic)]`
    pub shape_params: [f32; 4],
    /// `[grad_angle_rad, shadow_off_x, shadow_off_y, shadow_blur_px]`
    pub shadow_grad: [f32; 4],
    /// `[emissive_boost, ring_fill, ring_thickness, ring_start_rad]`
    pub extra_fx: [f32; 4],
    /// `[material_id, time_s, param0, param1]`
    pub mat_ctrl: [f32; 4],
    /// `[backdrop_blur_radius, opacity, shadow_inset, blend_mode_id]`
    pub comp_ctrl: [f32; 4],
    /// Clip scissor rect `[x0, y0, x1, y1]` in pixels
    pub clip_rect: [f32; 4],
    /// Full 4x4 node transform matrix (column-major, screen pixel space!)
    pub transform: [[f32; 4]; 4],
    /// Third gradient stop color (active when `shape_params.w >= 10`)
    pub color2: [f32; 4],
    /// Secondary border gradient color (`border-gradient`)
    pub border_color1: [f32; 4],
    /// `[backdrop_brightness, backdrop_saturate, mask_fade, surface_pattern]`
    pub optical_fx: [f32; 4],
}

fn sdf_instance(
    ctx: &LayoutNodeContext,
    rect: [f32; 4],
    world_xf: &Mat4,
    parent_clip: [f32; 4],
    is_stencil_mask_only: bool,
    eff_blur: f32,
    time_s: f32,
    dpi_scale: f32,
) -> UiSdfInstance {
    let shape_kind = if ctx.tag.eq_ignore_ascii_case("ProgressRing") {
        2.0
    } else if ctx.style.shape_override != 0 {
        ctx.style.shape_override as f32
    } else if ctx.style.chamfer_px > 0.0 {
        1.0
    } else if ctx.style.nine_slice.iter().any(|&v| v > 0.0) {
        4.0
    } else {
        0.0
    };
    let mut grad_kind = match ctx.style.gradient.kind {
        GradientKind::None => 0.0,
        GradientKind::Linear => 1.0,
        GradientKind::Radial => 2.0,
        GradientKind::Conic => 3.0,
    };
    if ctx.style.gradient.has_third_stop && grad_kind > 0.0 {
        grad_kind += 10.0;
    }
    let mut c0 = if ctx.style.gradient.kind != GradientKind::None {
        ctx.style.gradient.color0
    } else {
        ctx.style.background_color
    };
    let mut c1 = if ctx.style.gradient.kind != GradientKind::None {
        ctx.style.gradient.color1
    } else {
        ctx.style.background_color
    };
    let c2 = if ctx.style.gradient.has_third_stop {
        ctx.style.gradient.color2
    } else {
        [0.0; 4]
    };
    if is_stencil_mask_only && c0[3] <= 0.001 {
        c0 = [1.0, 1.0, 1.0, 1.0];
        c1 = [1.0, 1.0, 1.0, 1.0];
    }
    let (border_c0, border_c1) = if ctx.style.border_gradient.kind != GradientKind::None {
        (
            ctx.style.border_gradient.color0,
            ctx.style.border_gradient.color1,
        )
    } else {
        (ctx.style.border_color, [0.0; 4])
    };
    let grad_angle_rad = if ctx.style.gradient.kind != GradientKind::None {
        ctx.style.gradient.angle_deg.to_radians()
    } else if ctx.style.border_gradient.kind != GradientKind::None {
        ctx.style.border_gradient.angle_deg.to_radians()
    } else {
        ctx.style.gradient.angle_deg.to_radians()
    };
    let blend_id = match ctx.style.blend_mode {
        UiBlendMode::Normal => 0.0,
        UiBlendMode::PremultipliedAlpha => 1.0,
        UiBlendMode::Additive => 2.0,
        UiBlendMode::Multiply => 3.0,
        UiBlendMode::Screen => 4.0,
    };
    UiSdfInstance {
        rect,
        radii: ctx.style.border_radius,
        color0: c0,
        color1: c1,
        border_color: border_c0,
        shadow_color: if ctx.style.box_shadow.enabled {
            ctx.style.box_shadow.color
        } else {
            [0.0; 4]
        },
        shape_params: [
            snap_stroke_dp(ctx.style.border_width, dpi_scale),
            ctx.style.chamfer_px,
            shape_kind,
            grad_kind,
        ],
        shadow_grad: [
            grad_angle_rad,
            ctx.style.box_shadow.offset_x,
            ctx.style.box_shadow.offset_y,
            ctx.style.box_shadow.blur_px,
        ],
        extra_fx: [
            ctx.style.emissive,
            ctx.style.ring_fill,
            ctx.style.ring_thickness,
            ctx.style.ring_start_deg.to_radians(),
        ],
        mat_ctrl: [
            material_name_to_id(ctx.style.ui_material.as_deref()),
            time_s,
            ctx.style.material_params[0],
            ctx.style.material_params[1],
        ],
        comp_ctrl: [
            eff_blur,
            ctx.style.opacity,
            if ctx.style.box_shadow.inset { 1.0 } else { 0.0 },
            blend_id,
        ],
        clip_rect: parent_clip,
        transform: world_xf.cols,
        color2: c2,
        border_color1: border_c1,
        optical_fx: [
            ctx.style.backdrop_brightness,
            ctx.style.backdrop_saturate,
            ctx.style.mask_fade as f32,
            ctx.style.surface_pattern as f32,
        ],
    }
}

/// GPU-instanced 3-channel MSDF / R8 SDF rich-text glyph quad (matches `ui_msdf_text.slang` & `ui_sdf_text_r8.slang`!).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, Serialize, Deserialize)]
pub struct UiMsdfGlyphInstance {
    /// `[x0, y0, x1, y1]` in pixels
    pub rect: [f32; 4],
    /// `[u0, v0, u1, v1]` in MSDF/SDF atlas
    pub uv: [f32; 4],
    pub color_top: [f32; 4],
    pub color_bot: [f32; 4],
    pub outline_color: [f32; 4],
    /// `[px_range, bold_bias, outline_width, emissive]`
    pub params: [f32; 4],
    pub clip_rect: [f32; 4],
    pub transform: [[f32; 4]; 4],
}

/// GPU-instanced Slug Vector glyph quad with 1D horizontal stem alignment & perceptual contrast (`ui_vector_text.slang`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, Serialize, Deserialize)]
pub struct UiVectorGlyphInstance {
    /// `[x0, y0, x1, y1]` in logical pixels
    pub rect: [f32; 4],
    /// `[u0, v0, u1, v1]` in canonical font units (`v0` top > `v1` bottom)
    pub em_uv: [f32; 4],
    pub color_top: [f32; 4],
    pub color_bot: [f32; 4],
    /// `[curve_offset, flags, stem_offset, (upem << 16) | (ppem_q8 & 0xFFFF)]`
    pub meta: [u32; 4],
    /// `[emissive, 0.0, 0.0, 0.0]`
    pub params: [f32; 4],
    pub clip_rect: [f32; 4],
    pub transform: [[f32; 4]; 4],
}

/// GPU-instanced `UiDynamicAtlas` icon/badge tile (`UI2-04`: 64–134+ tiles in 1 single DrawCall!).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, Serialize, Deserialize)]
pub struct UiAtlasQuadInstance {
    /// `[x, y, width, height]` in logical pixels
    pub rect: [f32; 4],
    /// `[u0, v0, u1, v1]` in 2048×2048 `UiDynamicAtlas`
    pub uv: [f32; 4],
    /// Tint color RGBA (perceptual sRGB)
    pub tint: [f32; 4],
    /// Rounded corner radii `[TL, TR, BR, BL]`
    pub radii: [f32; 4],
    /// Border color RGBA
    pub border_color: [f32; 4],
    /// `[border_width, opacity, emissive, 0.0]`
    pub params: [f32; 4],
    pub clip_rect: [f32; 4],
    pub transform: [[f32; 4]; 4],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum UiPassCommand {
    /// Triggers on-demand 2% pixel-area `R11G11B10F` 5-tap separable Gaussian backdrop blur (0 passes when inactive!).
    BackdropBlur {
        rect: [f32; 4],
        radius_px: f32,
        shared_quarter_res: bool,
    },
    BeginRetainer {
        retainer_id: u32,
        node_id: String,
        /// Screen-aligned texture rectangle in logical pixels.
        rect: [f32; 4],
        /// Visible screen polygon for pixels painted into this attachment.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        footprint: Vec<[f32; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cache_key: Option<u64>,
    },
    EndRetainer {
        retainer_id: u32,
    },
    BlitRetainer {
        retainer_id: u32,
        node_id: String,
        rect: [f32; 4],
        dirty_redrawn: bool,
        opacity: f32,
        blend_mode: UiBlendMode,
        material_id: u32,
        material_params: [f32; 8],
        transform: [[f32; 4]; 4],
        #[serde(default)]
        stencil: UiStencilState,
    },
    DrawSdfRange {
        first: u32,
        count: u32,
        blend_mode: UiBlendMode,
        #[serde(default)]
        stencil: UiStencilState,
    },
    DrawMsdfRange {
        first: u32,
        count: u32,
        #[serde(default)]
        stencil: UiStencilState,
    },
    /// Track C (`UI2-04`): Single-channel `R8_UNORM` Euclidean SDF glyph batch (`ui_sdf_text_r8.slang`, 75% VRAM savings!).
    DrawSdfR8TextRange {
        first: u32,
        count: u32,
        #[serde(default)]
        stencil: UiStencilState,
    },
    /// Track A: Physical-pixel Hinted R8 coverage glyph batch (`ui_text_coverage.slang`).
    DrawCoverageRange {
        first: u32,
        count: u32,
        #[serde(default)]
        stencil: UiStencilState,
    },
    /// Track D: Size-independent GPU Vector Slug glyph batch with perceptual stem darkening (`ui_vector_text.slang`).
    DrawVectorGlyphRange {
        first: u32,
        count: u32,
        #[serde(default)]
        stencil: UiStencilState,
    },
    /// `UI2-04`: Auto-batched 2K `UiDynamicAtlas` icon/badge draw (`64+` tiles -> `1` DrawCall!).
    DrawDynamicAtlasRange {
        first: u32,
        count: u32,
        blend_mode: UiBlendMode,
        #[serde(default)]
        stencil: UiStencilState,
    },
    DrawVectorBatch {
        batch_index: u32,
        #[serde(default)]
        stencil: UiStencilState,
    },
    /// `UI2-05`: Multi-texture custom Slang UI material (up to 6 textures + 8 uniforms + `D24S8` stencil!).
    DrawCustomMaterial {
        node_id: String,
        rect: [f32; 4],
        clip_rect: [f32; 4],
        transform: [[f32; 4]; 4],
        material_name: String,
        tex_keys: [String; 6],
        params: [f32; 8],
        color: [f32; 4],
        emissive: f32,
        blend_mode: UiBlendMode,
        #[serde(default)]
        stencil: UiStencilState,
    },
    /// Interleaves a live 3D camera sub-viewport right at this Z-layer in the UI tree!
    Scene3DViewSlot {
        node_id: String,
        rect: [f32; 4],
        camera_yaw_deg: f32,
        camera_pitch_deg: f32,
        camera_dist: f32,
    },
    /// Interleaves live GPU compute particles (`vfx_sim.comp`) right at this Z-layer in the UI tree!
    GpuVfxSlot {
        node_id: String,
        rect: [f32; 4],
        intensity: f32,
        color_rgba: [f32; 4],
        #[serde(default)]
        clip_rect: [f32; 4],
        #[serde(default = "default_identity_mat4")]
        transform: [[f32; 4]; 4],
        #[serde(default)]
        stencil: UiStencilState,
    },
    /// Renders a live GPU RGBA8 preview texture (or break-frame character portrait) with full 4x4 transform & `D24S8` stencil!
    TexturePreviewSlot {
        node_id: String,
        rect: [f32; 4],
        tex_key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        graph_source: Option<UiGraphTexture>,
        clip_rect: [f32; 4],
        uv_rect: [f32; 4],
        #[serde(default)]
        transform: [[f32; 4]; 4],
        #[serde(default)]
        blend_mode: UiBlendMode,
        #[serde(default)]
        stencil: UiStencilState,
    },
    /// Top-most system-reserved AI Guide non-rectangular spotlight cutout pass (`ui_guide_spotlight.slang`).
    GuideSpotlightMask(GuideSpotlightGpuParams),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorldPanel3dCmd {
    pub node_id: String,
    pub mode: WorldPanel3dMode,
    pub world_pos: [f32; 3],
    pub world_size: [f32; 2],
    pub bg_color: [f32; 4],
    pub border_color: [f32; 4],
    pub emissive: f32,
    pub label: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RetainerFrameStats {
    pub total_retainers: u32,
    pub redrawn_this_frame: u32,
    pub cached_reused_this_frame: u32,
    pub kawase_blur_passes: u32,
    pub instantiated_virtual_rows: u32,
    pub total_virtual_rows: u32,
    pub retainer_heatmap: Vec<(String, [f32; 4], bool)>, // (node_id, rect, was_redrawn)
    #[serde(default)]
    pub layout_skipped_frames: u64,
    #[serde(default)]
    pub layout_recomputed_frames: u64,
    #[serde(default)]
    pub style_cache_hits: u64,
    #[serde(default)]
    pub cpu_retainer_skips: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComputedNodeInfo {
    pub id: String,
    pub tag: String,
    pub rect: [f32; 4],
    /// Layout before physical pixel snapping. Synthetic targets only have a
    /// paint rectangle. Keep serialized diagnostics and pointer routing unchanged.
    #[serde(skip)]
    pub layout_rect: Option<[f32; 4]>,
    pub hot_rect: [f32; 4],
    pub clip_rect: [f32; 4],
    pub world_transform: [[f32; 4]; 4],
    pub pointer_events: bool,
    pub on_click: Option<String>,
    pub hit_contour: Vec<[f32; 2]>,
    pub is_retainer: bool,
    pub retainer_redrawn: bool,
    pub color_rgba: [f32; 4],
    pub text: Option<String>,
    /// Permanent cross-language semantic Guide identity (`native-ai-guide-spec.md` §2.2)
    pub guide_id: String,
    pub guide_i18n_key: Option<String>,
    pub text_en: Option<String>,
    pub reveal_chain: Option<String>,
    pub stable_ref: String,
    pub is_popup_or_menu: bool,
    #[serde(default)]
    pub resolved_asset: Option<String>,
    #[serde(default)]
    pub text_fit_applied: Option<String>,
}

/// A computed node shared by a render packet and its matching input frame.
/// Owning the data per node lets a splice keep the other nodes unchanged.
/// Serialization exposes the original fields, with no pointer or extra nesting.
#[derive(Clone, Debug, Deserialize)]
#[serde(from = "ComputedNodeInfo")]
pub struct UiNodeSnapshot(Arc<ComputedNodeInfo>);

impl From<ComputedNodeInfo> for UiNodeSnapshot {
    fn from(info: ComputedNodeInfo) -> Self {
        Self(Arc::new(info))
    }
}

impl std::ops::Deref for UiNodeSnapshot {
    type Target = ComputedNodeInfo;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Serialize for UiNodeSnapshot {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(serializer)
    }
}

impl UiNodeSnapshot {
    /// Detach this node before editing a private copy of the packet.
    pub fn make_mut(&mut self) -> &mut ComputedNodeInfo {
        Arc::make_mut(&mut self.0)
    }
}

// A presented frame owns the values needed for input. In particular, never
// look them up in a newer layout or copy textures, animations and paint strings.
#[derive(Clone, Debug)]
struct HitStyle {
    input_mask: stencil::Mask,
    hit_shape: crate::style::HitShapeSpec,
    border_radius: [f32; 4],
    border_width: f32,
    border_alpha: f32,
    ring_thickness: f32,
    chamfer_px: f32,
    opacity: f32,
    overflow: UiOverflow,
    padding: [crate::style::UiLength; 4],
    font_family: rh_text::FontFamilyKind,
    font_size: f32,
    line_height: f32,
    font_weight: u16,
    letter_spacing: f32,
}

impl HitStyle {
    fn capture(s: &UiComputedStyle) -> Self {
        Self {
            input_mask: None,
            hit_shape: s.hit_shape.clone(),
            border_radius: s.border_radius,
            border_width: s.border_width,
            border_alpha: s.border_color[3],
            ring_thickness: s.ring_thickness,
            chamfer_px: s.chamfer_px,
            opacity: s.opacity,
            overflow: s.overflow,
            padding: s.padding,
            font_family: s.font_family,
            font_size: s.font_size,
            line_height: s.line_height,
            font_weight: s.font_weight,
            letter_spacing: s.letter_spacing,
        }
    }

    fn input_sample(&self, clip: [f32; 4], x: f32, y: f32) -> Option<[f32; 2]> {
        let point = match &self.input_mask {
            Some(mask) => mask.sample_at(x, y)?,
            None => [x, y],
        };
        let [left, top, right, bottom] = clip;
        (point[0] >= left && point[1] >= top && point[0] < right && point[1] < bottom)
            .then_some(point)
    }
}

impl ComputedNodeInfo {
    /// Eligibility shared by pointer routing and GPU coverage collection.
    pub fn accepts_pointer(&self) -> bool {
        let [left, top, right, bottom] = self.clip_rect;
        if !self.pointer_events
            || (self.tag.eq_ignore_ascii_case("Text") && self.on_click.is_none())
            || self.rect[2] <= 0.0
            || self.rect[3] <= 0.0
            || right <= left
            || bottom <= top
        {
            return false;
        }
        // An untranslated local box can be culled exactly for ordinary HUD
        // translations. Leave full 3D transforms to the inverse used by hit testing.
        let [cx, cy, cz, translation] = self.world_transform;
        if cx != [1.0, 0.0, 0.0, 0.0]
            || cy != [0.0, 1.0, 0.0, 0.0]
            || cz != [0.0, 0.0, 1.0, 0.0]
            || translation[3] != 1.0
        {
            return true;
        }
        let [x, y, w, h] = self.rect;
        let (x, y) = (x + translation[0], y + translation[1]);
        x < right && y < bottom && x + w >= left && y + h >= top
    }

    fn inside_unpainted_border(&self, style: &HitStyle, local: [f32; 2]) -> bool {
        if style.border_width <= 0.0 || style.border_alpha == 0.0 || style.opacity == 0.0 {
            return true;
        }
        // The border is painted even when the button's interior is transparent.
        let (w, h) = (self.rect[2] * 0.5, self.rect[3] * 0.5);
        let (x, y) = (local[0] - w, local[1] - h);
        let distance = if style.chamfer_px > 0.0 {
            sdf_chamfer_box(x, y, w, h, style.chamfer_px)
        } else {
            sdf_rounded_box(x, y, w, h, style.border_radius)
        };
        distance < -style.border_width
    }
}

/// Real Taffy + `rh_text` layout overflow audit record (`G-L10N-04`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiTextLayoutOverflow {
    pub node_id: String,
    pub text: String,
    pub content_width_px: f32,
    pub measured_text_width_px: f32,
    pub font_size_px: f32,
    pub text_fit: String,
    pub overflowed: bool,
}

/// Half-open horizontal runs by physical row for one analytical SDF writer.
pub type UiStencilPixelRows = std::collections::BTreeMap<i32, Vec<(i32, i32)>>;

/// Resolved coverage for color-only backends that submit glyphs and quads directly.
#[derive(Clone, Debug)]
pub struct UiResolvedStencilClip {
    pub sdfs: std::ops::Range<usize>,
    pub nodes: std::ops::Range<usize>,
    coverage: std::sync::Arc<stencil::Coverage>,
}
impl UiResolvedStencilClip {
    pub fn rows(&self) -> &UiStencilPixelRows {
        &self.coverage.rows
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiGraphTexture {
    pub semantic: String,
    pub opacity: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UiRenderPacket {
    #[serde(default)]
    pub has_graph_textures: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_diagnostics: Vec<crate::UiInputDiagnostic>,
    #[serde(default)]
    pub indexed_instance_inputs: (usize, usize),
    /// Physical backing pixel viewport `[phys_w, phys_h]` (equals `logical_viewport * dpi_scale`).
    pub viewport: [u32; 2],
    /// Logical DP UI layout viewport `[logical_w, logical_h]` in which all node/SDF/glyph/vector coords live!
    #[serde(default)]
    pub logical_viewport: [f32; 2],
    /// Effective UI DPI scale factor (`os_display_scale * user_ui_scale`, e.g. 1.0, 1.25, 1.5, 2.0).
    #[serde(default)]
    pub dpi_scale: f32,
    pub quality_tier: UiQualityTier,
    #[serde(skip)]
    pub resolved_stencil_clips: Vec<UiResolvedStencilClip>,
    pub sdf_instances: Vec<UiSdfInstance>,
    /// Physical row spans for analytical SDF stencil writers. The same spans drive input and GPU stencil updates.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub sdf_stencil_masks: std::collections::BTreeMap<u32, UiStencilPixelRows>,
    /// Disjoint hardware comparisons for nested stencil tests and conditional writers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stencil_programs: Vec<Vec<UiStencilState>>,
    pub msdf_glyphs: Vec<UiMsdfGlyphInstance>,
    #[serde(default)]
    pub sdf_r8_glyphs: Vec<UiMsdfGlyphInstance>,
    pub coverage_glyphs: Vec<UiMsdfGlyphInstance>,
    #[serde(default)]
    pub vector_glyphs: Vec<UiVectorGlyphInstance>,
    #[serde(default)]
    pub atlas_quads: Vec<UiAtlasQuadInstance>,
    pub vector_vertices: Vec<UiVectorVertex>,
    pub vector_batches: Vec<UiVectorBatch>,
    pub commands: Vec<UiPassCommand>,
    /// Draw intervals are collected only for graph passes requesting exact displayed input.
    #[serde(skip)]
    pub pointer_paints: Vec<PointerPaint>,
    pub world_panels: Vec<WorldPanel3dCmd>,
    pub retainer_stats: RetainerFrameStats,
    pub msdf_atlas_version: u64,
    #[serde(default)]
    pub sdf_r8_atlas_version: u64,
    pub coverage_atlas_version: u64,
    #[serde(default)]
    pub vector_atlas_version: u64,
    #[serde(default)]
    pub dynamic_atlas_version: u64,
    #[serde(default)]
    pub dynamic_atlas_resident_count: u32,
    pub msdf_atlas_dim: u32,
    pub active_font_preset: String,
    pub loaded_fonts: Vec<String>,
    pub nodes: Vec<UiNodeSnapshot>,
    pub virtual_targets: Vec<GuideVirtualTarget>,
    pub guide_overlay: GuideSpotlightOverlay,
    pub accessibility_tree: Vec<UiAccessibilityNode>,
    #[serde(default)]
    pub accessibility_snapshot: AccessibilityTreeSnapshot,
    #[serde(default)]
    pub ime_input_area: Option<TextInputAreaRect>,
    #[serde(default)]
    pub ime_cursor_offset_dp: f32,
    #[serde(default)]
    pub text_input_focused: bool,
    #[serde(default)]
    pub l10n_overflows: Vec<UiTextLayoutOverflow>,
    #[serde(default)]
    pub active_locale: String,
    #[serde(default)]
    pub active_is_rtl: bool,
    pub last_rhss_reload_us: u64,
    pub last_rhui_reload_us: u64,
    last_rhui_hash: u64,
    last_rhui_len: usize,
}

impl UiRenderPacket {
    /// Batching can append instances to an existing command.
    fn paint_cursor(&self) -> usize {
        self.commands.len()
            + self.sdf_instances.len()
            + self.vector_vertices.len()
            + self.atlas_quads.len()
            + self.msdf_glyphs.len()
            + self.sdf_r8_glyphs.len()
            + self.coverage_glyphs.len()
            + self.vector_glyphs.len()
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct DrawBoundary {
    commands: usize,
    tail: u32,
}

impl DrawBoundary {
    fn at(commands: &[UiPassCommand]) -> Self {
        Self {
            commands: commands.len(),
            tail: commands
                .last()
                .and_then(UiPassCommand::instance_range)
                .map_or(0, |(_, n)| n),
        }
    }
}

fn default_identity_mat4() -> [[f32; 4]; 4] {
    Mat4::IDENTITY.cols
}

impl UiPassCommand {
    fn stencil_mut(&mut self) -> Option<&mut UiStencilState> {
        match self {
            Self::BlitRetainer { stencil, .. }
            | Self::DrawSdfRange { stencil, .. }
            | Self::DrawMsdfRange { stencil, .. }
            | Self::DrawSdfR8TextRange { stencil, .. }
            | Self::DrawCoverageRange { stencil, .. }
            | Self::DrawVectorGlyphRange { stencil, .. }
            | Self::DrawDynamicAtlasRange { stencil, .. }
            | Self::DrawVectorBatch { stencil, .. }
            | Self::TexturePreviewSlot { stencil, .. }
            | Self::DrawCustomMaterial { stencil, .. }
            | Self::GpuVfxSlot { stencil, .. } => Some(stencil),
            _ => None,
        }
    }
}

impl UiRenderPacket {
    /// Expand nested predicates after pointer-counterfactual filtering. Keep source indices for
    /// uniforms that were prepared once per original draw. Ordinary packets borrow their list.
    pub fn expand_stencil_programs(
        &self,
        filtered: Option<Vec<(usize, UiPassCommand)>>,
    ) -> Result<Option<Vec<(usize, UiPassCommand)>>, String> {
        if self.stencil_programs.is_empty() {
            return Ok(filtered);
        }
        let commands =
            filtered.unwrap_or_else(|| self.commands.iter().cloned().enumerate().collect());
        let mut draws = Vec::with_capacity(commands.len());
        for (index, mut command) in commands {
            let Some(UiStencilState {
                op: UiStencilOp::Program(key),
                ..
            }) = command.stencil_mut().copied()
            else {
                draws.push((index, command));
                continue;
            };
            let steps = self
                .stencil_programs
                .get(key as usize)
                .ok_or_else(|| format!("unknown stencil program {key} for draw {index}"))?;
            // Finish a writer's mutations before starting an overlapping instance. Read-only
            // tests address disjoint pixels, so they preserve painter order for a whole batch.
            let mutates = steps.iter().any(|step| {
                matches!(step.op, UiStencilOp::MaskedEqual { change, .. }
                if change != crate::style::UiStencilMutation::Keep)
            });
            let range = if mutates {
                command.instance_range()
            } else {
                None
            };
            for i in 0..range.map_or(1, |(_, count)| count) {
                let primitive = if range.is_some() {
                    command.subrange(i, 1)
                } else {
                    command.clone()
                };
                for step in steps {
                    let mut draw = primitive.clone();
                    *draw.stencil_mut().expect("stencil draw") = *step;
                    draws.push((index, draw));
                }
            }
        }
        Ok(Some(draws))
    }
}

impl UiPassCommand {
    fn instance_range(&self) -> Option<(u32, u32)> {
        match self {
            Self::DrawSdfRange { first, count, .. }
            | Self::DrawMsdfRange { first, count, .. }
            | Self::DrawSdfR8TextRange { first, count, .. }
            | Self::DrawCoverageRange { first, count, .. }
            | Self::DrawVectorGlyphRange { first, count, .. }
            | Self::DrawDynamicAtlasRange { first, count, .. } => Some((*first, *count)),
            _ => None,
        }
    }
    fn subrange(&self, offset: u32, len: u32) -> Self {
        let (first, _) = self.instance_range().expect("instanced draw");
        self.rebased(first + offset, len)
    }
    fn rebased(&self, start: u32, len: u32) -> Self {
        let mut cmd = self.clone();
        match &mut cmd {
            Self::DrawSdfRange { first, count, .. }
            | Self::DrawMsdfRange { first, count, .. }
            | Self::DrawSdfR8TextRange { first, count, .. }
            | Self::DrawCoverageRange { first, count, .. }
            | Self::DrawVectorGlyphRange { first, count, .. }
            | Self::DrawDynamicAtlasRange { first, count, .. } => {
                *first = start;
                *count = len;
            }
            _ => unreachable!("only instanced draws can be split"),
        }
        cmd
    }
}

#[derive(Clone, Debug)]
pub struct PointerPaint {
    pub id: String,
    start: DrawBoundary,
    end: DrawBoundary,
}

impl PointerPaint {
    /// Keep both sides of a coalesced instanced draw when a control lies in its middle.
    pub fn without(&self, commands: &[UiPassCommand]) -> Vec<(usize, UiPassCommand)> {
        let mut kept = Vec::with_capacity(commands.len());
        for (i, cmd) in commands.iter().enumerate() {
            if i + 1 < self.start.commands || i >= self.end.commands {
                kept.push((i, cmd.clone()));
                continue;
            }
            if let Some((_, n)) = cmd.instance_range() {
                if i + 1 == self.start.commands && self.start.tail != 0 {
                    kept.push((i, cmd.subrange(0, self.start.tail)));
                }
                if i + 1 == self.end.commands && self.end.tail < n {
                    kept.push((i, cmd.subrange(self.end.tail, n - self.end.tail)));
                }
            } else if i + 1 == self.start.commands {
                kept.push((i, cmd.clone()));
            }
        }
        kept
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiHitResult {
    pub blocked_3d_scene: bool,
    pub hit_element_id: Option<String>,
    pub hit_guide_id: Option<String>,
    pub dispatched_command: Option<String>,
    pub local_pos: [f32; 2],
    pub origin: InputOrigin,
    pub cursor_moved: bool,
    pub user_deviated: bool,
}

/// Moving the hit list into a submitted frame avoids cloning the layout nodes and their styles.
#[derive(Default)]
pub struct PointerFrame {
    coverage: crate::display::pointer_coverage::PointerCoverage,
    entries: Vec<(UiNodeSnapshot, HitStyle)>,
    input_regions: Vec<bool>,
    overlay_buttons: Vec<(String, String, [f32; 4])>,
    guide: GuideSpotlightOverlay,
    virtual_targets: Vec<GuideVirtualTarget>,
    logical_viewport: [f32; 2],
    packet_generation: u64,
    reuse_presented: bool,
    edit: Option<(u64, std::ops::Range<usize>)>,
    unchanged_targets: bool,
}

impl PointerFrame {
    pub fn has_pointer_targets(&self) -> bool {
        self.unchanged_targets
            || self.entries.iter().any(|(node, style)| {
                node.accepts_pointer()
                    && style
                        .input_mask
                        .as_ref()
                        .is_none_or(|mask| !mask.is_empty())
            })
            || self.guide.active
            || !self.overlay_buttons.is_empty()
            || self.virtual_targets.iter().any(|target| target.visible)
    }
}

// Keep rarely used strings out of every persistent Taffy slot. A plain
// node has no allocation here, a fully annotated node needs just one box.
#[derive(Clone, Default)]
struct LayoutDetails {
    compact_text: Option<String>,
    child_label: Option<String>,
    guide_i18n_key: Option<String>,
    text_en: Option<String>,
    hot_target_id: Option<String>,
    reveal_chain: Option<String>,
}

impl LayoutDetails {
    fn for_node(
        node: &UiTemplateNode,
        compact_text: Option<String>,
        child_label: Option<String>,
    ) -> Option<Box<Self>> {
        if compact_text.is_none()
            && child_label.is_none()
            && node.guide_i18n_key.is_none()
            && node.text_en.is_none()
            && node.hot_target_id.is_none()
            && node.reveal_chain.is_none()
        {
            return None;
        }
        Some(Box::new(Self {
            compact_text,
            child_label,
            guide_i18n_key: node.guide_i18n_key.clone(),
            text_en: node.text_en.clone(),
            hot_target_id: node.hot_target_id.clone(),
            reveal_chain: node.reveal_chain.clone(),
        }))
    }
}

#[derive(Clone)]
struct LayoutNodeContext {
    world_slot: Option<u32>,
    layout_slot: Option<u32>,
    screen_anchor: Option<[f32; 2]>,
    node_id: String,
    tag: String,
    classes: Vec<String>,
    text: Option<String>,
    details: Option<Box<LayoutDetails>>,
    resolved_asset: Option<String>,
    style: UiComputedStyle,
    on_click: Option<String>,
    attrs: HashMap<String, String>,
    space: UiPanelSpace,
    world_mode: WorldPanel3dMode,
    world_pos: [f32; 3],
    world_size: [f32; 2],
    guide_id: Option<String>,
    virtual_sub_offset_y: f32,
}

impl LayoutNodeContext {
    fn details(&self) -> &LayoutDetails {
        static EMPTY: LayoutDetails = LayoutDetails {
            compact_text: None,
            child_label: None,
            guide_i18n_key: None,
            text_en: None,
            hot_target_id: None,
            reveal_chain: None,
        };
        self.details.as_deref().unwrap_or(&EMPTY)
    }

    fn text_alignment(&self) -> &str {
        if self.tag.eq_ignore_ascii_case("Button") && !self.style.text_align_explicit {
            "center"
        } else {
            &self.style.text_align
        }
    }

    fn image_key(&self) -> Option<&str> {
        self.resolved_asset
            .as_deref()
            .or_else(|| self.attrs.get("src").map(String::as_str))
            .or_else(|| self.attrs.get("key").map(String::as_str))
    }

    fn layout_origin(&self, layout: &taffy::Layout, parent_x: f32, parent_y: f32) -> (f32, f32) {
        match self.screen_anchor {
            Some([x, y]) => (x - layout.size.width * 0.5, y - layout.size.height * 0.5),
            None => (parent_x + layout.location.x, parent_y + layout.location.y),
        }
    }
}

/// Complete Authority Universal UI Runtime (`rh_ui`):
/// Replaces M5 stubs with full Taffy (Flex/Grid/absolute/rh_text measure), `.rhui`/`.rhss` <50ms hot-reload,
/// 4x4 transforms, 5-strategy hit-test, 10k-row VirtualList, Retainer dirty-flag caching,
/// `.rhmotion` v2 GPU vectors, and mobile `QualityTier` protocol.
#[derive(Clone, Debug, Default)]
struct EffectiveNodeOverride {
    attrs: HashMap<String, String>,
    text: Option<String>,
    loc_key: Option<String>,
    visible: Option<bool>,
    motion_inputs: Vec<(String, String)>,
}

#[derive(Clone, Default)]
struct RetainerSynthCache {
    hash: u64,
    nodes: Arc<Vec<ComputedNodeInfo>>,
    hits: Arc<Vec<(ComputedNodeInfo, UiComputedStyle, bool)>>,
    scrollbar_hits: Arc<Vec<wave1_widgets::ScrollbarHitEntry>>,
    total_virtual_rows: u32,
    instantiated_virtual_rows: u32,
}

#[derive(Clone)]
struct RetainerCpuCache {
    hash: u64,
    rect: [f32; 4],
    world_xf: [[f32; 4]; 4],
    parent_clip: [f32; 4],
    focused_id: Option<String>,
    has_hot_target: bool,
    nodes: Arc<Vec<UiNodeSnapshot>>,
    hits: Arc<Vec<(UiNodeSnapshot, HitStyle, bool)>>,
    scrollbar_hits: Arc<Vec<wave1_widgets::ScrollbarHitEntry>>,
    a11y_tree: Arc<Vec<UiAccessibilityNode>>,
    a11y_nodes: Arc<Vec<AccessibilityNode>>,
    total_virtual_rows: u32,
    instantiated_virtual_rows: u32,
}

struct PersistentTaffyLayout {
    taffy: tf::TaffyTree<LayoutNodeContext>,
    // Consumed during the root walk of a single document replacement.
    relink: Option<Vec<Option<tf::NodeId>>>,
    reveal_on_mount: Vec<tf::NodeId>,
    node_ids: hashbrown::HashMap<crate::UiSnapshotText, tf::NodeId>,
    last_measure_sigs: HashMap<tf::NodeId, u64>,
    root_id: Option<tf::NodeId>,
    viewport: [f32; 2],
    dpi_scale: f32,
    layout_epoch: u64,
    last_total_vrows: u32,
    last_inst_vrows: u32,
    surface_hint: usize,
    valid: bool,
}

// Match RHUI's ASCII-only case folding without allocating a temporary
// string per short tag, id or class. Longer and Unicode input is lossless.
fn folded<'a>(s: &'a str, scratch: &'a mut [u8; 64]) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    if !s.bytes().any(|b| b.is_ascii_uppercase()) {
        return Cow::Borrowed(s);
    }
    let Some(dst) = scratch.get_mut(..s.len()) else {
        return Cow::Owned(s.to_ascii_lowercase());
    };
    dst.copy_from_slice(s.as_bytes());
    dst.make_ascii_lowercase();
    Cow::Borrowed(std::str::from_utf8(dst).expect("ASCII folding preserves UTF-8"))
}

impl Default for PersistentTaffyLayout {
    fn default() -> Self {
        let mut taffy = tf::TaffyTree::new();
        taffy.disable_rounding();
        Self {
            taffy,
            relink: None,
            reveal_on_mount: Vec::new(),
            node_ids: hashbrown::HashMap::new(),
            last_measure_sigs: HashMap::new(),
            root_id: None,
            viewport: [0.0, 0.0],
            dpi_scale: 1.0,
            layout_epoch: 0,
            last_total_vrows: 0,
            last_inst_vrows: 0,
            surface_hint: 0,
            valid: false,
        }
    }
}

impl PersistentTaffyLayout {
    fn invalidate(&mut self) {
        self.valid = false;
    }

    fn clear_all(&mut self) {
        self.taffy.clear();
        self.reveal_on_mount.clear();
        self.surface_hint = 0;
        self.relink = None;
        self.node_ids.clear();
        self.last_measure_sigs.clear();
        self.root_id = None;
        self.valid = false;
    }

    fn is_valid_for(&self, w: f32, h: f32, dpi: f32, epoch: u64) -> bool {
        self.valid
            && self.root_id.is_some()
            && self.layout_epoch == epoch
            && (self.viewport[0] - w).abs() < 0.01
            && (self.viewport[1] - h).abs() < 0.01
            && (self.dpi_scale - dpi).abs() < 0.001
    }

    fn upsert_node(
        &mut self,
        key: &str,
        tf_style: tf::Style,
        ctx: LayoutNodeContext,
        children: &[tf::NodeId],
        seen: &mut Option<HashSet<tf::NodeId>>,
    ) -> Option<tf::NodeId> {
        // The measure callback ignores font settings when there is no text.
        let measure_sig = ctx.text.as_ref().map(|text| {
            let mut mh = std::collections::hash_map::DefaultHasher::new();
            ctx.tag.hash(&mut mh);
            text.hash(&mut mh);
            ctx.style.font_size.to_bits().hash(&mut mh);
            ctx.style.line_height.to_bits().hash(&mut mh);
            ctx.style.font_family.hash(&mut mh);
            ctx.style.font_weight.hash(&mut mh);
            ctx.style.letter_spacing.to_bits().hash(&mut mh);
            ctx.style.white_space_nowrap.hash(&mut mh);
            mh.finish()
        });

        use hashbrown::hash_map::EntryRef;
        let nid = match self.node_ids.entry_ref(key) {
            EntryRef::Occupied(current) => {
                let existing = *current.get();
                // Taffy already owns the exact applied style and ordered child list.
                use taffy::TraversePartialTree;
                if self.taffy.style(existing).ok() != Some(&tf_style) {
                    self.taffy.set_style(existing, tf_style).ok()?;
                }
                if !self.taffy.child_ids(existing).eq(children.iter().copied()) {
                    self.taffy.set_children(existing, children).ok()?;
                }
                let remeasure = match measure_sig {
                    Some(sig) => {
                        self.last_measure_sigs.insert(existing, sig) != Some(sig) || !self.valid
                    }
                    None => {
                        // A reactive text update may already have invalidated the signature.
                        let had_text = self
                            .taffy
                            .get_node_context(existing)
                            .is_some_and(|old| old.text.is_some());
                        if had_text {
                            self.last_measure_sigs.remove(&existing);
                        }
                        had_text
                    }
                };
                if remeasure {
                    let _ = self.taffy.mark_dirty(existing);
                }
                // set_node_context invalidates every ancestor even for paint-only
                // changes. Style, children and measurement inputs are tracked above.
                if let Some(previous) = self.taffy.get_node_context_mut(existing) {
                    *previous = ctx;
                } else {
                    let _ = self.taffy.set_node_context(existing, Some(ctx));
                }
                existing
            }
            EntryRef::Vacant(slot) => {
                // Only a new tree provides a useful first-packet estimate. This
                // does not classify draws or allocate a stream for transparent UI.
                if seen.is_none()
                    && (ctx.style.background_color[3] > 0.001
                        || ctx.style.border_width > 0.
                        || ctx.tag.eq_ignore_ascii_case("ProgressRing"))
                {
                    self.surface_hint += 1;
                }
                let reveal = ctx
                    .attrs
                    .get("reveal-on-mount")
                    .is_some_and(|v| v == "true");
                let created = if children.is_empty() {
                    self.taffy.new_leaf_with_context(tf_style, ctx).ok()?
                } else {
                    let id = self.taffy.new_with_children(tf_style, children).ok()?;
                    let _ = self.taffy.set_node_context(id, Some(ctx));
                    id
                };
                if reveal {
                    self.reveal_on_mount.push(created);
                }
                slot.insert_with_key(key.into(), created);
                if let Some(sig) = measure_sig {
                    self.last_measure_sigs.insert(created, sig);
                }
                created
            }
        };
        if let Some(seen) = seen {
            seen.insert(nid);
        }
        Some(nid)
    }

    fn prune_unseen(&mut self, seen: &HashSet<tf::NodeId>) {
        if seen.len() == self.node_ids.len() {
            return;
        }
        let dead: Vec<_> = self
            .node_ids
            .iter()
            .filter(|(_, id)| !seen.contains(*id))
            .map(|(key, _)| key.clone())
            .collect();
        for k in dead {
            if let Some(nid) = self.node_ids.remove(&k) {
                let _ = self.taffy.remove(nid);
                self.last_measure_sigs.remove(&nid);
            }
        }
    }
}

pub struct UniversalUiRuntime {
    pub(crate) template_generation: u64,
    pub(crate) page_config_generation: u64,
    checked_ids_generation: Option<u64>,
    pub(crate) world_bindings: crate::world_binding::Bindings,
    bound: binding_updates::BoundNodes,
    gate_batch: Option<Box<binding_updates::GateBatch>>,
    #[cfg(feature = "dev-tools")]
    inspector: inspector::Inspector,
    collect_pointer_paints: bool,
    extension: extensions::State,
    runtime_id: u64,
    collect_resolved_stencil_clips: bool,
    // Player input follows a successful render. Standalone layout tools use their latest build.
    presented_pointer_frame: Option<PointerFrame>,
    pending_hit_edit: Option<(u64, std::ops::Range<usize>)>,
    pub env: StyleMediaEnv,
    pub quality_tier: UiQualityTier,
    pub stylesheet: RhssStylesheet,
    pub components: UiComponentRegistry,
    pub template: Option<Arc<UiTemplateNode>>,
    pub vm_slots: VmSlotRegistry,
    pub view_model: UiViewModel,
    pub atlas: MsdfGlyphAtlas,
    pub sdf_r8_atlas: SdfR8GlyphAtlas,
    pub coverage_atlas: CoverageGlyphAtlas,
    pub dynamic_atlas: UiDynamicAtlas,
    pub frame_counter: u64,
    allow_graph_textures: bool,
    emitted_graph_slots: usize,
    preview_versions: HashMap<String, u64>,
    pub dpi_scale: f32,
    pub alpha_masks: HashMap<String, AlphaMaskTexture>,
    pub motion_players: HashMap<String, RhMotionPlayerV2>,
    pub scroll_offsets: HashMap<String, f32>,
    pub scroll_velocities: HashMap<String, f32>,
    pub springs: HashMap<String, SpringState>,
    pub hovered_id: Option<String>,
    /// Dual-channel hover & cursor states (`InputOrigin::Human | Agent`, RL-G01!)
    pub human_hover_id: Option<String>,
    pub human_cursor: [f32; 2],
    pub agent_hover_id: Option<String>,
    pub agent_cursor: [f32; 2],
    pub active_id: Option<String>,
    pub focused_id: Option<String>,
    /// True only for keyboard/gamepad `:focus-visible` navigation or active text inputs (not casual mouse clicks on panels/buttons).
    pub focus_ring_visible: bool,
    pub modal_focus_stack: Vec<String>,
    pub ime_composition: String,
    pub ime_event: Option<ImeCompositionEvent>,
    pub active_ime_area: Option<(TextInputAreaRect, f32)>,
    pub text_editors: HashMap<String, RichTextEditor>,
    pub tree_grids: HashMap<String, VirtualTreeDataGrid>,
    pub node_graphs: HashMap<String, NodeGraphState>,
    pub timelines: HashMap<String, TimelineState>,
    pub curve_editors: HashMap<String, CurveEditorState>,
    pub color_ramps: HashMap<String, ColorRampState>,
    pub code_editors: HashMap<String, CodeEditorState>,
    tree_grid_source_hashes: HashMap<String, u64>,
    tree_grid_reveal_tokens: HashMap<String, String>,
    pending_tree_grid_reveals: HashMap<String, String>,
    node_graph_source_hashes: HashMap<String, u64>,
    timeline_source_hashes: HashMap<String, u64>,
    curve_editor_source_hashes: HashMap<String, u64>,
    color_ramp_source_hashes: HashMap<String, u64>,
    code_editor_source_hashes: HashMap<String, u64>,
    pub pointer_is_down: bool,
    pub pointer_button: u32,
    pub input_shift_held: bool,
    pub input_ctrl_held: bool,
    pub input_alt_held: bool,
    pointer_capture: Option<ActivePointerCapture>,
    drag_number_edit: Option<DragNumberEditState>,
    pub open_color_picker: Option<OpenColorPickerState>,
    pub open_combo_box: Option<OpenComboBoxState>,
    pub open_context_menu: Option<OpenContextMenuState>,
    pub active_tooltip: ActiveTooltipState,
    pub scroll_offsets_x: HashMap<String, f32>,
    scrollbar_hits: Vec<wave1_widgets::ScrollbarHitEntry>,
    menu_indents: crate::editor_widgets::MenuIndents,
    wait_for_menu_motion: Option<[f32; 2]>,
    last_context_menu_json_hash: Option<u64>,
    touch_inertia: HashMap<String, InertiaState>,
    last_touch_gesture_sig: Option<u64>,
    last_click_time_s: f32,
    last_click_pos: [f32; 2],
    last_click_node: Option<String>,
    click_streak: u8,
    color_swatches: Vec<String>,
    widget_events: Vec<String>,
    pub clipboard: Arc<dyn ClipboardProvider>,
    pub display_host: Option<Arc<dyn DisplayWindowHostService>>,
    ime_os_active: bool,
    editor_drag_id: Option<String>,
    editor_press: Option<([f32; 2], usize)>,
    pub pseudo_loc_scale: f32, // 1.0 = normal, 1.5 = 1.5x pseudo-localization stress test!
    pub force_rtl: bool,
    /// Optional swappable `SVC_LOCALIZATION` backend (strictly via trait — zero concrete plugin coupling!).
    pub loc_service: Option<Arc<dyn LocalizationService>>,
    last_locale_version: u64,
    last_loc_provider_id: String,
    pub time_s: f32,
    pub last_rhss_reload_us: u64,
    pub last_rhui_reload_us: u64,
    last_rhui_hash: u64,
    last_rhui_len: usize,
    /// Self-drawn surface virtual targets (`Viewport3D`, `RhMotion`, `Repro Studio`, `CurveEditor`)
    pub virtual_targets: HashMap<String, Vec<GuideVirtualTarget>>,
    /// Top-layer system-reserved `GuideOverlayLayer` (non-rectangular spotlight + Dual-Kawase bubble)
    pub guide_overlay: GuideSpotlightOverlay,
    /// Stable lightweight `ref` registry (`e1`, `e2`, ...) preserved across frames while node survives
    // Only the generated reference is bounded ("e" + at most 10 decimal digits).
    // Semantic guide IDs remain arbitrary UTF-8; keep the standard randomized hasher.
    stable_ref_map: hashbrown::HashMap<
        crate::UiSnapshotText,
        arrayvec::ArrayString<11>,
        std::hash::RandomState,
    >,
    next_ref_counter: u32,
    /// Live Guide/Input event ring for DevRpc & MCP SSE push (`< 50 ms`)
    guide_events: Vec<GuideEventRecord>,
    next_event_seq: u64,
    /// Interactive tooltip button hit rects generated in `emit_guide_overlay_commands`
    overlay_buttons: Vec<(String, String, [f32; 4])>, // (id, command, rect)
    retainer_id_map: HashMap<String, u32>,
    retainer_hashes: HashMap<u32, (u64, Arc<HashSet<String>>, bool)>,
    retainer_synth_cache: HashMap<u32, RetainerSynthCache>,
    retainer_cpu_cache: HashMap<u32, RetainerCpuCache>,
    persistent_layout: PersistentTaffyLayout,
    style_cache: HashMap<u64, UiComputedStyle>,
    style_scratch_candidates: Vec<usize>,
    style_scratch_matched: Vec<(u32, usize, usize)>,
    frame_style_cache_hits: u64,
    layout_skipped_frames: u64,
    layout_recomputed_frames: u64,
    frame_synth_nodes: Vec<ComputedNodeInfo>,
    frame_synth_hits: Vec<(ComputedNodeInfo, UiComputedStyle, bool)>,
    next_retainer_id: u32,
    a11y_tree_revision: u64,
    live_announcements: Vec<String>,
    last_packet: UiRenderPacket,
    /// Preserved hit-test descriptors from last build
    hit_entries: Vec<(UiNodeSnapshot, HitStyle)>,
    input_regions: Vec<bool>,
    ui_state_epoch: u64,
    last_built_epoch: u64,
    last_vm_version: u64,
    packet_generation: u64,
    has_active_motion_nodes: bool,
    has_active_time_effects: bool,
    has_screen_markers: bool,
    has_graph_widgets: bool,
    #[cfg(feature = "dev-tools")]
    pub test_harness_armed: bool,
    #[cfg(feature = "dev-tools")]
    pub last_harness_hit: Option<UiHitResult>,
}

impl UniversalUiRuntime {
    #[cfg(feature = "dev-tools")]
    fn env_test_harness_armed() -> bool {
        matches!(
            std::env::var("RH_UI_TEST_HARNESS_INPUT")
                .ok()
                .as_deref()
                .map(str::trim),
            Some("1" | "true" | "TRUE" | "yes" | "YES")
        )
    }

    pub fn new(viewport_w: f32, viewport_h: f32) -> Self {
        let engine = rh_text::TextShapingEngine::with_system_defaults();
        load_stage!("fonts");
        Self::new_with_text_engine(viewport_w, viewport_h, engine)
    }

    /// Use an existing font selection, e.g. `other.atlas.engine.fork()`.
    pub fn new_with_text_engine(
        viewport_w: f32,
        viewport_h: f32,
        engine: rh_text::TextShapingEngine,
    ) -> Self {
        Self {
            template_generation: 0,
            page_config_generation: 0,
            checked_ids_generation: None,
            world_bindings: Default::default(),
            bound: Default::default(),
            gate_batch: None,
            #[cfg(feature = "dev-tools")]
            inspector: Default::default(),
            collect_pointer_paints: false,
            extension: Default::default(),
            runtime_id: {
                use std::sync::atomic::{AtomicU64, Ordering};
                static NEXT: AtomicU64 = AtomicU64::new(1);
                NEXT.fetch_add(1, Ordering::Relaxed)
            },
            collect_resolved_stencil_clips: false,
            env: StyleMediaEnv {
                viewport_w: viewport_w.max(1.0),
                viewport_h: viewport_h.max(1.0),
                safe_area: SafeAreaInsets::default(),
                active_locale: "zh-CN".to_string(),
            },
            quality_tier: UiQualityTier::DesktopQuality,
            stylesheet: RhssStylesheet::default(),
            components: UiComponentRegistry::default(),
            template: None,
            vm_slots: VmSlotRegistry::default(),
            view_model: UiViewModel::default(),
            atlas: {
                load_stage!("runtime");
                let atlas = MsdfGlyphAtlas::with_engine(2048, 48, engine);
                load_stage!("msdf_pixels");
                atlas
            },
            sdf_r8_atlas: {
                let atlas = SdfR8GlyphAtlas::new(2048, 48);
                load_stage!("sdf");
                atlas
            },
            coverage_atlas: {
                let atlas = CoverageGlyphAtlas::new(2048);
                load_stage!("coverage");
                atlas
            },
            dynamic_atlas: {
                let atlas = UiDynamicAtlas::new(2048);
                load_stage!("dynamic");
                atlas
            },
            frame_counter: 0,
            allow_graph_textures: false,
            emitted_graph_slots: 0,
            preview_versions: HashMap::new(),
            dpi_scale: 1.0,
            alpha_masks: HashMap::new(),
            motion_players: HashMap::new(),
            scroll_offsets: HashMap::new(),
            scroll_velocities: HashMap::new(),
            springs: HashMap::new(),
            hovered_id: None,
            human_hover_id: None,
            human_cursor: [0.0, 0.0],
            agent_hover_id: None,
            agent_cursor: [0.0, 0.0],
            active_id: None,
            focused_id: None,
            focus_ring_visible: false,
            modal_focus_stack: Vec::new(),
            ime_composition: String::new(),
            ime_event: None,
            active_ime_area: None,
            text_editors: HashMap::new(),
            tree_grids: HashMap::new(),
            node_graphs: HashMap::new(),
            timelines: HashMap::new(),
            curve_editors: HashMap::new(),
            color_ramps: HashMap::new(),
            code_editors: HashMap::new(),
            tree_grid_source_hashes: HashMap::new(),
            tree_grid_reveal_tokens: HashMap::new(),
            pending_tree_grid_reveals: HashMap::new(),
            node_graph_source_hashes: HashMap::new(),
            timeline_source_hashes: HashMap::new(),
            curve_editor_source_hashes: HashMap::new(),
            color_ramp_source_hashes: HashMap::new(),
            code_editor_source_hashes: HashMap::new(),
            pointer_is_down: false,
            pointer_button: 1,
            input_shift_held: false,
            input_ctrl_held: false,
            input_alt_held: false,
            pointer_capture: None,
            drag_number_edit: None,
            open_color_picker: None,
            open_combo_box: None,
            open_context_menu: None,
            active_tooltip: ActiveTooltipState::default(),
            scroll_offsets_x: HashMap::new(),
            scrollbar_hits: Vec::new(),
            menu_indents: Default::default(),
            wait_for_menu_motion: None,
            last_context_menu_json_hash: None,
            touch_inertia: HashMap::new(),
            last_touch_gesture_sig: None,
            last_click_time_s: -10.0,
            last_click_pos: [0.0, 0.0],
            last_click_node: None,
            click_streak: 0,
            color_swatches: vec![
                "#FFFFFF".into(),
                "#FF4444".into(),
                "#44CC66".into(),
                "#3B82F6".into(),
                "#00F0FF".into(),
                "#FF2D95".into(),
            ],
            widget_events: Vec::new(),
            clipboard: Arc::new(MemoryClipboardProvider::new()),
            display_host: None,
            ime_os_active: false,
            editor_drag_id: None,
            editor_press: None,
            pseudo_loc_scale: 1.0,
            force_rtl: false,
            loc_service: None,
            last_locale_version: 0,
            last_loc_provider_id: String::new(),
            time_s: 0.0,
            last_rhss_reload_us: 0,
            last_rhui_reload_us: 0,
            last_rhui_hash: 0,
            last_rhui_len: 0,
            virtual_targets: HashMap::new(),
            guide_overlay: GuideSpotlightOverlay::default(),
            stable_ref_map: Default::default(),
            next_ref_counter: 0,
            guide_events: Vec::new(),
            next_event_seq: 0,
            overlay_buttons: Vec::new(),
            retainer_id_map: HashMap::new(),
            retainer_hashes: HashMap::new(),
            retainer_synth_cache: HashMap::new(),
            retainer_cpu_cache: HashMap::new(),
            persistent_layout: PersistentTaffyLayout::default(),
            style_cache: HashMap::new(),
            style_scratch_candidates: Vec::with_capacity(32),
            style_scratch_matched: Vec::with_capacity(16),
            frame_style_cache_hits: 0,
            layout_skipped_frames: 0,
            layout_recomputed_frames: 0,
            frame_synth_nodes: Vec::new(),
            frame_synth_hits: Vec::new(),
            next_retainer_id: 1,
            a11y_tree_revision: 1,
            live_announcements: Vec::new(),
            presented_pointer_frame: None,
            pending_hit_edit: None,
            last_packet: UiRenderPacket::default(),
            hit_entries: Vec::new(),
            input_regions: Vec::new(),
            ui_state_epoch: 1,
            last_built_epoch: 0,
            last_vm_version: u64::MAX,
            packet_generation: 0,
            has_active_motion_nodes: false,
            has_active_time_effects: false,
            has_screen_markers: false,
            has_graph_widgets: false,
            #[cfg(feature = "dev-tools")]
            test_harness_armed: Self::env_test_harness_armed(),
            #[cfg(feature = "dev-tools")]
            last_harness_hit: None,
        }
    }

    #[cfg(feature = "dev-tools")]
    pub fn set_test_harness_armed(&mut self, armed: bool) {
        self.test_harness_armed = armed;
    }

    #[cfg(feature = "dev-tools")]
    pub fn is_test_harness_armed(&self) -> bool {
        self.test_harness_armed
    }

    #[inline]
    fn is_human_or_armed_harness(&self, origin: InputOrigin) -> bool {
        match origin {
            InputOrigin::Human => true,
            InputOrigin::Agent => false,
            #[cfg(feature = "dev-tools")]
            InputOrigin::TestHarness => self.test_harness_armed,
        }
    }

    #[inline]
    fn is_rejected_unarmed_harness(&self, origin: InputOrigin) -> bool {
        match origin {
            #[cfg(feature = "dev-tools")]
            InputOrigin::TestHarness => !self.test_harness_armed,
            _ => false,
        }
    }

    pub fn set_viewport(&mut self, w: f32, h: f32) {
        let nw = w.max(1.0);
        let nh = h.max(1.0);
        if (nw - self.env.viewport_w).abs() > 0.5 || (nh - self.env.viewport_h).abs() > 0.5 {
            self.env.viewport_w = nw;
            self.env.viewport_h = nh;
            self.invalidate_ui_state();
        }
    }

    /// Sets physical backing pixel dimensions + effective DPI scale atomically, updating the logical DP
    /// layout viewport (`logical = physical / dpi_scale`) and rebuilding glyph/retainer caches if scale changed.
    pub fn set_physical_viewport(&mut self, phys_w: u32, phys_h: u32, dpi_scale: f32) {
        self.set_dpi_scale(dpi_scale);
        let s = self.dpi_scale.clamp(0.5, 4.0);
        self.set_viewport(phys_w.max(1) as f32 / s, phys_h.max(1) as f32 / s);
    }

    pub fn logical_viewport(&self) -> (f32, f32) {
        (self.env.viewport_w, self.env.viewport_h)
    }

    pub fn set_safe_area(&mut self, top: f32, right: f32, bottom: f32, left: f32) {
        let old = &self.env.safe_area;
        if [old.top, old.right, old.bottom, old.left] != [top, right, bottom, left] {
            self.env.safe_area = SafeAreaInsets {
                top,
                right,
                bottom,
                left,
            };
            self.invalidate_ui_state();
        }
    }

    pub fn set_quality_tier(&mut self, tier: UiQualityTier) {
        if self.quality_tier != tier {
            self.quality_tier = tier;
            self.bump_ui_epoch();
        }
    }

    pub fn runtime_id(&self) -> u64 {
        self.runtime_id
    }

    /// Residency boundary for cached render data, including failed frame recovery.
    pub fn packet_epoch(&self) -> u64 {
        self.last_built_epoch
    }

    pub fn packet_generation(&self) -> u64 {
        self.packet_generation
    }

    pub(super) fn bump_ui_epoch(&mut self) {
        self.gate_batch = None;
        self.ui_state_epoch = self.ui_state_epoch.wrapping_add(1);
    }

    pub(super) fn invalidate_ui_state(&mut self) {
        self.retainer_hashes.clear();
        self.retainer_synth_cache.clear();
        self.retainer_cpu_cache.clear();
        self.style_cache.clear();
        self.persistent_layout.invalidate();
        self.bump_ui_epoch();
    }

    pub fn invalidate_all_retainers(&mut self) {
        self.invalidate_ui_state();
    }

    pub fn allow_graph_textures(&self) -> bool {
        self.allow_graph_textures
    }

    pub fn preview_image_changed(&mut self, key: &str) {
        let version = self.preview_versions.entry(key.to_owned()).or_default();
        *version = version.wrapping_add(1);
        self.bump_ui_epoch();
    }

    pub fn set_graph_textures_allowed(&mut self, enabled: bool) {
        if self.allow_graph_textures != enabled {
            self.allow_graph_textures = enabled;
            self.invalidate_all_retainers();
        }
    }

    /// Only targets actually populated by this rendering backend can satisfy a cache hit.
    pub fn retain_resident_retainers(&mut self, mut is_resident: impl FnMut(u32, u64) -> bool) {
        let prev = self.retainer_hashes.len();
        self.retainer_hashes
            .retain(|id, key| is_resident(*id, key.0));
        self.retainer_synth_cache
            .retain(|id, _| self.retainer_hashes.contains_key(id));
        self.retainer_cpu_cache
            .retain(|id, _| self.retainer_hashes.contains_key(id));
        if self.retainer_hashes.len() != prev {
            self.bump_ui_epoch();
        }
    }

    pub fn set_dpi_scale(&mut self, dpi_scale: f32) {
        let next = dpi_scale.clamp(0.5, 4.0);
        if (next - self.dpi_scale).abs() > 0.01 {
            self.set_exact_dpi_scale(next);
        }
    }

    /// Offscreen previews have a fixed pixel target. Even a sub-percent
    /// change in scale can span several pixels, unlike OS display jitter.
    pub fn set_exact_dpi_scale(&mut self, dpi_scale: f32) {
        let next = normalize_dpi_scale(dpi_scale);
        if self.dpi_scale != next {
            self.dpi_scale = next;
            self.coverage_atlas.clear();
            self.invalidate_ui_state();
        }
    }

    /// Selects the default text path. Windows always uses GPU outlines.
    pub fn set_prefer_gpu_vector(&mut self, enabled: bool) -> bool {
        let enabled = cfg!(target_os = "windows") || enabled;
        if self.atlas.prefer_gpu_vector != enabled {
            self.atlas.prefer_gpu_vector = enabled;
            self.invalidate_page_requests();
            self.invalidate_ui_state();
            self.retainer_hashes.clear();
            self.retainer_synth_cache.clear();
            self.retainer_cpu_cache.clear();
            self.build_frame(0.0);
        }
        self.atlas.prefer_gpu_vector
    }

    pub fn prefer_gpu_vector(&self) -> bool {
        self.atlas.prefer_gpu_vector
    }

    /// Install a host-provided font in memory (browser, Android assets or desktop).
    pub fn add_font_bytes(
        &mut self,
        name: String,
        bytes: Vec<u8>,
        index: u32,
    ) -> Result<(), String> {
        self.atlas.engine.add_font_bytes(name, bytes, index)?;
        self.refresh_fonts();
        Ok(())
    }

    /// Reloads font faces and rebuilds layout. Font-dependent layers redraw on the next presentation.
    pub fn set_font_preset(
        &mut self,
        preset_id: &str,
        fonts_dir: Option<&std::path::Path>,
    ) -> Result<Vec<String>, String> {
        // Returning the active fonts keeps a renderer directive separate from font preset reloads.
        match preset_id.trim().to_ascii_lowercase().as_str() {
            "render:gpu_vector" | "render:vector" => {
                self.set_prefer_gpu_vector(true);
                return Ok(self.atlas.engine.font_names());
            }
            "render:legacy" | "render:atlas" => {
                self.set_prefer_gpu_vector(false);
                return Ok(self.atlas.engine.font_names());
            }
            "render:toggle" => {
                let next = !self.atlas.prefer_gpu_vector;
                self.set_prefer_gpu_vector(next);
                return Ok(self.atlas.engine.font_names());
            }
            _ => {}
        }
        let previous_revision = self.atlas.engine.font_revision();
        let loaded = self.atlas.engine.load_font_preset(preset_id, fonts_dir)?;
        if self.atlas.engine.font_revision() == previous_revision {
            return Ok(loaded);
        }
        self.refresh_fonts();
        Ok(loaded)
    }

    fn refresh_fonts(&mut self) {
        self.invalidate_page_requests();
        self.invalidate_ui_state();
        self.atlas.clear();
        self.sdf_r8_atlas.clear();
        self.coverage_atlas.clear();
        // This preview packet is not submitted. Keep the hashes for the last presented layers.
        let previous = self.retainer_hashes.clone();
        let previous_synth = self.retainer_synth_cache.clone();
        let previous_cpu = self.retainer_cpu_cache.clone();
        self.build_frame(0.0);
        self.retainer_hashes = previous;
        self.retainer_synth_cache = previous_synth;
        self.retainer_cpu_cache = previous_cpu;
    }

    /// Registers an RGBA8 icon/badge/thumbnail into the 2K `UiDynamicAtlas` (`UI2-04`)
    /// so `<Image src="<key>" />` automatically batches into 1 DrawCall!
    pub fn register_dynamic_atlas_icon_rgba(
        &mut self,
        key: impl Into<String>,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<crate::dynamic_atlas::AtlasRectEntry, String> {
        let frame_idx = self.frame_counter.max(1);
        let res = self
            .dynamic_atlas
            .insert_rgba(key, width, height, rgba, frame_idx);
        if res.is_ok() {
            self.bump_ui_epoch();
        }
        res
    }

    /// Hot-reloads `.rhss` stylesheet in place (< 50ms) and immediately rebuilds UI layout & packet.
    /// Clears retainer clean-hashes afterwards so the next real GPU frame populates every Retainer RT.
    pub fn hot_reload_rhss(&mut self, rhss_text: &str) -> u64 {
        let t0_ns = crate::monotonic_now_ns();
        self.invalidate_page_requests();
        let next = RhssStylesheet::parse(rhss_text);
        let target = self.stylesheet.changed_subject_id(&next).map(str::to_owned);
        let path = target.and_then(|id| self.unique_branch(&id));
        self.stylesheet = next;
        if let (Some(path), Some(template)) = (path, self.template.clone()) {
            self.style_cache.clear();
            self.build_frame_inner(
                0.,
                None,
                Some(binding_updates::SourcePatch {
                    previous: &template,
                    path: &path,
                    sampled: self.world_bindings.sampled_revision(),
                }),
            );
        } else {
            self.invalidate_ui_state();
            self.build_frame(0.);
        }
        // Keep style_cache and persistent_layout warm from build_frame(0.0); only reset retainer caches
        // so the subsequent render pass does not trigger a duplicate Taffy layout + style cascade.
        self.retainer_hashes.clear();
        self.retainer_synth_cache.clear();
        self.retainer_cpu_cache.clear();
        self.last_rhss_reload_us = crate::monotonic_now_ns().saturating_sub(t0_ns) / 1_000;
        self.last_packet.last_rhss_reload_us = self.last_rhss_reload_us;
        self.last_rhss_reload_us
    }

    pub fn register_component_rhui(&mut self, src: &str) -> Result<Vec<String>, String> {
        let names = self.components.register_from_rhui(src)?;
        self.bump_ui_epoch();
        Ok(names)
    }

    pub fn component_schema_json(&self) -> String {
        serde_json::to_string(&self.components).unwrap_or_else(|_| "{}".to_string())
    }

    /// Hot-reloads `.rhui` declarative template in place (< 50ms) without losing ViewModel / world state!
    /// Also recognizes `<RhPatch target="...">...</RhPatch>` for incremental subtree patching (`M02.10`)
    /// and `<Component>` variant schema definitions.
    pub fn hot_reload_rhui(&mut self, rhui_text: &str) -> Result<u64, String> {
        let trimmed = rhui_text.trim_start();
        if trimmed.starts_with("<RhPatch") {
            return self.patch_rhui_wrapper(trimmed);
        }

        // A bound document must always validate and relink, even on an
        // identical reload. Avoid a redundant linear scan on this path.
        // Private, process-local duplicate-load check. Never a persistent asset or World hash.
        let fingerprint = || {
            use std::hash::BuildHasher;
            static HASHER: std::sync::LazyLock<hashbrown::DefaultHashBuilder> =
                std::sync::LazyLock::new(Default::default);
            HASHER.hash_one(rhui_text.as_bytes())
        };
        let hash = (self.template.is_some()
            && !self.world_bindings.active()
            && self.last_rhui_len == rhui_text.len())
        .then(fingerprint);
        if hash == Some(self.last_rhui_hash) {
            self.last_rhui_reload_us = 0;
            self.last_packet.last_rhui_reload_us = 0;
            return Ok(0);
        }
        let t0_ns = crate::monotonic_now_ns();
        load_stage!("hash");
        let cooked = trimmed.strip_prefix(crate::world_binding::MAGIC);
        let mut patch = None;
        let sampled = self.world_bindings.sampled_revision();
        let old_masks = (cooked.is_some()
            && self
                .template
                .as_ref()
                .is_some_and(|t| t.children.len() >= 64)
            && self.stylesheet.rules.is_empty()
            && !self.extension.installed()
            && self.last_built_epoch == self.ui_state_epoch
            && !self.has_active_motion_nodes
            && !self.has_active_time_effects
            && self.retainer_id_map.is_empty()
            && self.persistent_layout.is_valid_for(
                self.env.viewport_w,
                self.env.viewport_h,
                self.dpi_scale,
                self.ui_state_epoch,
            ))
        .then(|| self.world_bindings.paint_masks())
        .flatten();
        let mut same_program = false;
        let (defs, root_opt) = if let Some(encoded) = cooked {
            let (next, same) = self.world_bindings.load(encoded, &self.components)?;
            same_program = same;
            (Vec::new(), Some(next))
        } else {
            crate::rhui::parse_replacement_document(rhui_text, self.template.as_deref())?
        };
        // A missing slot/override target must not leave a new component definition
        // paired with the previous frame's valid document.
        let mut staged = (!defs.is_empty()).then(|| self.components.clone());
        if let Some(registry) = &mut staged {
            for def in defs {
                registry.register_def(def);
            }
        }
        if let Some(root) = root_opt {
            let expanded = if cooked.is_some() {
                root
            } else {
                let mut expanded = root;
                staged
                    .as_ref()
                    .unwrap_or(&self.components)
                    .expand_in_place(&mut expanded, 0)?;
                expanded.compile_expressions();
                crate::style::prepared::PreparedStyles::prepare_source(&mut expanded)?;
                same_program = self.world_bindings.compile_tree(&mut expanded)?;
                expanded
            };
            let matched = if same_program && sampled.is_some() && !self.bound.starts.is_empty() {
                self.compare_template(&expanded)
            } else {
                None
            };
            // Neither a style-only edit nor identical input changes VM dependencies.
            // World was reinstalled above and current values are sampled below.
            let unchanged = matches!(matched, Some(wave1_widgets::TemplateMatch::Unchanged));
            match matched {
                Some(wave1_widgets::TemplateMatch::Unchanged) => {}
                Some(wave1_widgets::TemplateMatch::Branch(path)) => {
                    patch = Some((self.template.clone().unwrap(), path, sampled));
                }
                None => self.vm_slots = VmSlotRegistry::build_from_template(&expanded),
            }
            load_stage!("slots");
            if patch.is_none() {
                if let Some(ids) =
                    old_masks.and_then(|old| self.match_leaf_layouts(&expanded, &old, unchanged))
                {
                    self.persistent_layout.relink = Some(ids);
                } else {
                    self.persistent_layout.clear_all();
                }
            }
            self.extension.clear();
            self.template = Some(Arc::new(expanded));
        }
        if let Some(registry) = staged {
            self.components = registry;
        }
        self.template_generation = self.template_generation.wrapping_add(1);
        if self.world_bindings.active() {
            self.last_rhui_hash = 0;
            self.last_rhui_len = 0;
        } else {
            self.last_rhui_hash = hash.unwrap_or_else(fingerprint);
            self.last_rhui_len = rhui_text.len();
        }
        if patch.is_none() {
            self.invalidate_ui_state();
        } else {
            self.checked_ids_generation = Some(self.template_generation);
            self.style_cache.clear();
        }
        load_stage!("replace");
        self.build_frame_inner(
            0.,
            None,
            patch
                .as_ref()
                .map(|(previous, path, sampled)| binding_updates::SourcePatch {
                    previous,
                    path,
                    sampled: *sampled,
                }),
        );
        // Keep style_cache and persistent_layout warm from build_frame(0.0); only reset retainer caches
        // so the subsequent render pass does not trigger a duplicate Taffy layout + style cascade.
        self.retainer_hashes.clear();
        self.retainer_synth_cache.clear();
        self.retainer_cpu_cache.clear();
        self.last_rhui_reload_us = crate::monotonic_now_ns().saturating_sub(t0_ns) / 1_000;
        self.last_packet.last_rhui_reload_us = self.last_rhui_reload_us;
        Ok(self.last_rhui_reload_us)
    }

    pub fn set_template(&mut self, mut root: UiTemplateNode) {
        self.template_generation = self.template_generation.wrapping_add(1);
        self.world_bindings.clear();
        self.extension.clear();
        root.compile_expressions();
        self.vm_slots = VmSlotRegistry::build_from_template(&root);
        self.template = Some(Arc::new(root));
        self.persistent_layout.clear_all();
        self.style_cache.clear();
        self.last_rhui_hash = 0;
        self.last_rhui_len = 0;
        self.bump_ui_epoch();
    }

    pub fn register_motion_asset(&mut self, asset_id: impl Into<String>, asset: RhMotionAssetV2) {
        self.motion_players
            .insert(asset_id.into(), RhMotionPlayerV2::from_asset(asset));
        self.bump_ui_epoch();
    }

    pub fn register_alpha_mask(&mut self, mask_id: impl Into<String>, mask: AlphaMaskTexture) {
        self.alpha_masks.insert(mask_id.into(), mask);
        self.bump_ui_epoch();
    }

    pub fn set_scroll(&mut self, node_id: &str, scroll_y: f32, velocity_y: f32) {
        self.scroll_offsets
            .insert(node_id.to_string(), scroll_y.max(0.0));
        self.scroll_velocities
            .insert(node_id.to_string(), velocity_y);
        if let Some(ed) = self.text_editors.get_mut(node_id) {
            ed.scroll_y = scroll_y.max(0.0);
        }
        self.bump_ui_epoch();
    }

    pub fn set_clipboard_provider(&mut self, provider: Arc<dyn ClipboardProvider>) {
        self.clipboard = provider;
    }

    pub fn set_display_window_host(&mut self, host: Option<Arc<dyn DisplayWindowHostService>>) {
        self.display_host = host;
    }

    pub fn register_tree_data_grid(
        &mut self,
        id: impl Into<String>,
        mut grid: VirtualTreeDataGrid,
    ) {
        let key = id.into();
        grid.id = key.clone();
        self.tree_grids.insert(key, grid);
        self.invalidate_ui_state();
    }

    pub fn tree_data_grid(&self, id: &str) -> Option<&VirtualTreeDataGrid> {
        self.tree_grids.get(id)
    }

    pub fn tree_data_grid_mut(&mut self, id: &str) -> Option<&mut VirtualTreeDataGrid> {
        self.invalidate_ui_state();
        self.tree_grids.get_mut(id)
    }

    pub fn register_node_graph(&mut self, id: impl Into<String>, mut graph: NodeGraphState) {
        let key = id.into();
        graph.id = key.clone();
        self.node_graphs.insert(key, graph);
        self.invalidate_ui_state();
    }

    pub fn node_graph(&self, id: &str) -> Option<&NodeGraphState> {
        self.node_graphs.get(id)
    }

    pub fn node_graph_mut(&mut self, id: &str) -> Option<&mut NodeGraphState> {
        self.invalidate_ui_state();
        self.node_graphs.get_mut(id)
    }

    pub fn register_timeline(&mut self, id: impl Into<String>, mut tl: TimelineState) {
        let key = id.into();
        tl.id = key.clone();
        self.timelines.insert(key, tl);
        self.invalidate_ui_state();
    }

    pub fn timeline(&self, id: &str) -> Option<&TimelineState> {
        self.timelines.get(id)
    }

    pub fn timeline_mut(&mut self, id: &str) -> Option<&mut TimelineState> {
        self.invalidate_ui_state();
        self.timelines.get_mut(id)
    }

    pub fn set_input_modifiers(&mut self, shift: bool, ctrl: bool, alt: bool) {
        if self.input_shift_held != shift
            || self.input_ctrl_held != ctrl
            || self.input_alt_held != alt
        {
            self.input_shift_held = shift;
            self.input_ctrl_held = ctrl;
            self.input_alt_held = alt;
            self.bump_ui_epoch();
        }
    }

    pub fn push_widget_event(&mut self, ev: impl Into<String>) {
        let s = ev.into();
        self.push_guide_event("ui.widget_event", serde_json::json!({ "command": s }));
        self.widget_events.push(s);
        if self.widget_events.len() > 256 {
            let drain = self.widget_events.len() - 256;
            self.widget_events.drain(..drain);
        }
    }

    pub fn drain_widget_events(&mut self) -> Vec<String> {
        std::mem::take(&mut self.widget_events)
    }

    pub fn rich_text_editor(&self, id: &str) -> Option<&RichTextEditor> {
        self.text_editors.get(id)
    }

    pub fn rich_text_editor_mut(&mut self, id: &str) -> Option<&mut RichTextEditor> {
        self.invalidate_ui_state();
        self.text_editors.get_mut(id)
    }

    pub fn ime_text_input_area(&self) -> Option<(TextInputAreaRect, f32)> {
        self.active_ime_area
    }

    pub fn export_accessibility_tree(&self) -> AccessibilityTreeSnapshot {
        // Independent exports may outlive many frames. Release references to
        // render data while leaving already standalone or inline text alone.
        let mut snapshot = self.last_packet.accessibility_snapshot.clone();
        for n in &mut snapshot.nodes {
            n.id.detach_node();
            n.guide_id.detach_node();
            n.label.detach_node();
            if let Some(parent) = &mut n.parent_dom_id {
                parent.detach_node();
            }
        }
        snapshot
    }

    pub fn move_focus(&mut self, dir: FocusDir) -> Option<String> {
        let next = solve_directional_focus(
            &self.last_packet.accessibility_tree,
            self.focused_id.as_deref(),
            dir,
        );
        self.focused_id = next.clone();
        self.focus_ring_visible = next.is_some();
        self.bump_ui_epoch();
        next
    }

    pub fn use_presented_pointer_frames(&mut self) {
        self.presented_pointer_frame = Some(PointerFrame::default());
        self.bump_ui_epoch();
    }

    pub fn collect_pointer_paints(&mut self, enabled: bool) {
        if self.collect_pointer_paints != enabled {
            self.collect_pointer_paints = enabled;
            self.bump_ui_epoch();
        }
    }

    /// Capture this layout while its UI lock is held. Legacy rect submissions omit overlay layers.
    pub fn take_pointer_frame(&mut self, include_overlay: bool) -> Option<PointerFrame> {
        let presented = self.presented_pointer_frame.as_ref()?;
        if self.hit_entries.is_empty()
            && !self.last_packet.nodes.is_empty()
            && presented.packet_generation == self.packet_generation
            && !presented.entries.is_empty()
        {
            return Some(PointerFrame {
                logical_viewport: self.last_packet.logical_viewport,
                packet_generation: self.packet_generation,
                reuse_presented: true,
                ..Default::default()
            });
        }
        let edit = self.pending_hit_edit.take();
        let unchanged_targets = edit.as_ref().is_some_and(|(_, range)| {
            presented
                .entries
                .iter()
                .enumerate()
                .any(|(i, (node, style))| {
                    !range.contains(&i)
                        && node.accepts_pointer()
                        && style
                            .input_mask
                            .as_ref()
                            .is_none_or(|mask| !mask.is_empty())
                })
        });
        let mut frame = PointerFrame {
            edit,
            unchanged_targets,
            entries: std::mem::take(&mut self.hit_entries),
            input_regions: std::mem::take(&mut self.input_regions),
            logical_viewport: self.last_packet.logical_viewport,
            packet_generation: self.packet_generation,
            reuse_presented: false,
            ..Default::default()
        };
        if include_overlay {
            frame.overlay_buttons = std::mem::take(&mut self.overlay_buttons);
            if self.last_packet.guide_overlay.active {
                frame.guide = self.last_packet.guide_overlay.clone();
            }
            frame
                .virtual_targets
                .clone_from(&self.last_packet.virtual_targets);
        }
        Some(frame)
    }

    /// Publish after successful submission. A plain frame without a legacy HUD has no pointer targets.
    pub fn publish_pointer_frame(&mut self, frame: Option<PointerFrame>) {
        let Some(presented) = self.presented_pointer_frame.as_mut() else {
            return;
        };
        if let Some(f) = frame.as_ref()
            && f.reuse_presented
            && presented.packet_generation == f.packet_generation
        {
            presented.coverage = f.coverage.clone();
            presented.logical_viewport = f.logical_viewport;
            return;
        }
        let mut next = frame.unwrap_or_default();
        if let Some((base, range)) = next.edit.take() {
            // The previously presented snapshot owns the unchanged prefix/suffix.
            // Commit only after a successful presentation of this exact delta.
            if base != presented.packet_generation || range.end > presented.entries.len() {
                self.bump_ui_epoch();
                return;
            }
            presented.entries.splice(range.clone(), next.entries);
            presented.input_regions.splice(range, next.input_regions);
            next.entries = std::mem::take(&mut presented.entries);
            next.input_regions = std::mem::take(&mut presented.input_regions);
            next.unchanged_targets = false;
        }
        let previous = std::mem::replace(presented, next);
        // A retired packet can acquire its hit data only after the replacement
        // has actually been presented. Never borrow from the displayed frame.
        if let Some(batch) = self.gate_batch.as_mut()
            && batch.generation == previous.packet_generation
        {
            batch.hits = previous.entries;
            batch.regions = previous.input_regions;
        } else if self.hit_entries.is_empty() {
            self.hit_entries = previous.entries;
            self.hit_entries.clear();
            self.input_regions = previous.input_regions;
            self.input_regions.clear();
        }
        if presented.entries.is_empty() {
            self.active_id = None;
            self.editor_drag_id = None;
            self.hovered_id = None;
            self.agent_hover_id = None;
            self.human_hover_id = None;
        }
    }

    pub fn publish_pointer_coverage(
        &mut self,
        mut frame: Option<PointerFrame>,
        coverage: &crate::display::pointer_coverage::PointerCoverage,
        error: Option<&str>,
    ) -> Result<(), String> {
        if let Some(frame_mut) = frame.as_mut() {
            if let Some(error) = error {
                self.publish_pointer_frame(None);
                return Err(error.to_owned());
            }
            frame_mut.coverage = coverage.clone();
        }
        self.publish_pointer_frame(frame);
        Ok(())
    }

    fn presented_point(&self, px: f32, py: f32) -> Option<[f32; 2]> {
        match self.presented_pointer_frame.as_ref() {
            Some(frame) => {
                frame
                    .coverage
                    .target_source_point([px, py], frame.logical_viewport, |point| {
                        self.pointer_target(point)
                            .map(|(index, info, style, local)| {
                                (
                                    info.id.as_str(),
                                    frame.input_regions[index]
                                        && info.inside_unpainted_border(style, local),
                                )
                            })
                    })
            }
            None => Some([px, py]),
        }
    }

    pub fn pointer_viewport(&self) -> (f32, f32) {
        match &self.presented_pointer_frame {
            Some(frame) if frame.logical_viewport[0] > 0.0 => frame.logical_viewport.into(),
            _ => self.logical_viewport(),
        }
    }

    fn push_hit_entry(
        &mut self,
        info: UiNodeSnapshot,
        style: &UiComputedStyle,
        input_region: bool,
    ) {
        self.hit_entries.push((info, HitStyle::capture(style)));
        self.input_regions.push(input_region);
    }

    pub(super) fn push_synthesized_node(
        &mut self,
        packet: &mut UiRenderPacket,
        info: ComputedNodeInfo,
    ) {
        self.frame_synth_nodes.push(info.clone());
        packet.nodes.push(info.into());
    }

    pub(super) fn push_synthesized_hit(
        &mut self,
        info: ComputedNodeInfo,
        style: UiComputedStyle,
        input_region: bool,
    ) {
        self.frame_synth_hits
            .push((info.clone(), style.clone(), input_region));
        self.push_hit_entry(info.into(), &style, input_region);
    }

    fn pointer_entries(&self) -> &[(UiNodeSnapshot, HitStyle)] {
        self.presented_pointer_frame
            .as_ref()
            .map_or(&self.hit_entries, |f| &f.entries)
    }

    /// Read-only probe of the same presented masks, transforms and shapes used for input.
    pub fn probe_pointer(&self, x: f32, y: f32) -> Option<&ComputedNodeInfo> {
        self.pointer_target(self.presented_point(x, y)?)
            .map(|(_, node, _, _)| node)
    }

    /// Returns all visible nodes whose clipped geometry contains `(x, y)`, topmost first,
    /// including non-interactive `<Text>`, `<Image>`, and `pointer-events: none` panels.
    pub fn probe_all_at(&self, x: f32, y: f32) -> Vec<&ComputedNodeInfo> {
        self.last_packet
            .nodes
            .iter()
            .rev()
            .filter(|info| {
                let [w, h] = [info.rect[2], info.rect[3]];
                if w <= 0.0 || h <= 0.0 || (info.id.is_empty() && info.stable_ref.is_empty()) {
                    return false;
                }
                let [cl, ct, cr, cb] = info.clip_rect;
                if cr > cl && cb > ct && (x < cl || x > cr || y < ct || y > cb) {
                    return false;
                }
                let xf = Mat4 {
                    cols: info.world_transform,
                };
                let local = screen_to_node_local(&xf, info.rect[0], info.rect[1], x, y);
                local[0] >= 0.0 && local[1] >= 0.0 && local[0] <= w && local[1] <= h
            })
            .map(|n| &**n)
            .collect()
    }

    fn pointer_target(
        &self,
        [px, py]: [f32; 2],
    ) -> Option<(usize, &ComputedNodeInfo, &HitStyle, [f32; 2])> {
        self.pointer_entries()
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, (info, style))| {
                if !info.accepts_pointer() {
                    return None;
                }
                let [px, py] = style.input_sample(info.clip_rect, px, py)?;
                let xf = Mat4 {
                    cols: info.world_transform,
                };
                let local = screen_to_node_local(&xf, info.rect[0], info.rect[1], px, py);
                test_local_hit_shape(
                    local[0],
                    local[1],
                    info.rect[2],
                    info.rect[3],
                    style.border_radius,
                    style.chamfer_px,
                    &style.hit_shape,
                    &self.alpha_masks,
                )
                .then_some((index, &**info, style, local))
            })
    }

    /// Enables physical coverage on the submitted quad ranges only when a stencil masks them.
    pub fn collect_resolved_stencil_clips(&mut self, enabled: bool) {
        if self.collect_resolved_stencil_clips != enabled {
            self.collect_resolved_stencil_clips = enabled;
            self.bump_ui_epoch();
        }
    }

    pub fn last_packet(&self) -> &UiRenderPacket {
        &self.last_packet
    }

    /// Attaches a swappable `SVC_LOCALIZATION` backend directly (trait-only, zero concrete coupling).
    pub fn set_localization_service(&mut self, svc: Option<Arc<dyn LocalizationService>>) {
        self.invalidate_page_requests();
        self.loc_service = svc;
        self.world_bindings.locale_changed();
        self.last_locale_version = 0;
        self.bump_ui_epoch();
        self.refresh_localization_state();
    }

    /// Select the maximum physical size for coverage glyphs.
    pub fn set_coverage_threshold_px(&mut self, px: f32) {
        let threshold = px.max(8.0);
        if (self.coverage_atlas.max_physical_px - threshold).abs() > 0.05 {
            self.coverage_atlas.max_physical_px = threshold;
            self.invalidate_ui_state();
        }
    }

    /// Re-evaluates active locale, RTL mirroring flag, and CJK/Arabic font fallback priority
    /// whenever `SVC_LOCALIZATION.locale_version()` or provider changes!
    pub fn refresh_localization_state(&mut self) -> bool {
        let Some(ref loc) = self.loc_service else {
            return false;
        };
        let ver = loc.locale_version();
        let pid = loc.provider_id();
        if ver == self.last_locale_version && pid == self.last_loc_provider_id {
            return false;
        }
        self.world_bindings.locale_changed();
        self.last_locale_version = ver;
        self.last_loc_provider_id = pid.to_string();
        let locale = loc.active_locale();
        self.env.active_locale = locale.clone();
        self.force_rtl = loc.is_rtl();
        let priority = loc.font_fallback_priority();
        self.atlas
            .engine
            .set_locale_font_priority(&locale, &priority);
        self.invalidate_ui_state();
        true
    }

    /// Runs real Taffy layout + `rh_text` measurement on the active `.rhui` tree and returns
    /// every text node whose rendered text width exceeds its Taffy inner content box (`G-L10N-04`).
    pub fn audit_layout_overflows(&mut self) -> Vec<UiTextLayoutOverflow> {
        let pkt = self.build_frame(0.0);
        pkt.l10n_overflows
            .iter()
            .filter(|o| o.overflowed)
            .cloned()
            .collect()
    }

    fn resolve_loc_args_with_vm(&self, raw: Option<&str>) -> BTreeMap<String, LocArg> {
        let Some(src) = raw else {
            return BTreeMap::new();
        };
        let mut args = parse_loc_args_str(src);
        for val in args.values_mut() {
            if let LocArg::Text(s) = val {
                let expr = s.trim();
                if let Some(sv) = self.view_model.strings.get(expr) {
                    if let Ok(i) = sv.trim().parse::<i64>() {
                        *val = LocArg::Int(i);
                    } else {
                        *val = LocArg::Text(sv.clone());
                    }
                } else if let Some(&fv) = self.view_model.floats.get(expr) {
                    if fv.fract().abs() < 1e-4 {
                        *val = LocArg::Int(fv.round() as i64);
                    } else {
                        *val = LocArg::Float(fv as f64);
                    }
                } else if let Some(&bv) = self.view_model.bools.get(expr) {
                    *val = LocArg::Text(bv.to_string());
                }
            }
        }
        args
    }

    /// Runs full Taffy layout (with `rh_text` measurement!), virtualizes 10,000-row lists,
    /// computes 4x4 transform stack, updates Retainer Dirty-Flag caches, steps `.rhmotion` v2 players,
    /// and emits a GPU-ready `UiRenderPacket`!
    pub fn build_frame(&mut self, dt: f32) -> &UiRenderPacket {
        self.build_frame_with_view(dt, None)
    }

    pub fn build_frame_with_view(
        &mut self,
        dt: f32,
        inputs: Option<&dyn crate::UiViewInputs>,
    ) -> &UiRenderPacket {
        self.build_frame_inner(dt, inputs, None)
    }

    fn build_frame_inner(
        &mut self,
        dt: f32,
        inputs: Option<&dyn crate::UiViewInputs>,
        patch: Option<binding_updates::SourcePatch<'_>>,
    ) -> &UiRenderPacket {
        #[cfg(feature = "dev-tools")]
        self.inspector.begin();
        self.frame_counter = self.frame_counter.saturating_add(1);
        if self.coverage_atlas.needs_compact {
            self.coverage_atlas.clear();
            self.invalidate_ui_state();
        }
        self.refresh_localization_state();
        self.time_s += dt.max(0.0);
        // Step inertial scroll velocities
        let mut any_scroll_or_spring_active = false;
        if dt > 0.0 {
            if self.scroll_velocities.values().any(|v| v.abs() > 1.0) {
                any_scroll_or_spring_active = true;
                for (k, v) in self.scroll_velocities.iter_mut() {
                    if v.abs() > 1.0 {
                        let cur = *self.scroll_offsets.get(k).unwrap_or(&0.0);
                        self.scroll_offsets
                            .insert(k.clone(), (cur + *v * dt).max(0.0));
                        *v *= (-6.0 * dt).exp();
                    }
                }
            }
            if !self.touch_inertia.is_empty() {
                let keys: Vec<String> = self.touch_inertia.keys().cloned().collect();
                let mut finished = Vec::new();
                for k in keys {
                    if let Some(st) = self.touch_inertia.get_mut(&k) {
                        if let Some([dx, dy]) = st.step(dt) {
                            any_scroll_or_spring_active = true;
                            if !self.apply_touch_pan_to_target(&k, dx, dy) {
                                finished.push(k);
                            }
                        } else {
                            finished.push(k);
                        }
                    }
                }
                for k in finished {
                    self.touch_inertia.remove(&k);
                }
                if any_scroll_or_spring_active {
                    self.invalidate_ui_state();
                }
            }
            for sp in self.springs.values_mut() {
                if !sp.is_settled() {
                    any_scroll_or_spring_active = true;
                    sp.step(dt);
                }
            }
        }

        self.sync_vm_input_channels();
        let dirty_keys = self.view_model.take_dirty_keys();
        #[cfg(feature = "dev-tools")]
        let tracing = {
            self.inspector.before_poll();
            self.inspector.enabled
        };
        #[cfg(not(feature = "dev-tools"))]
        let tracing = false;
        use crate::world_binding::Impact;
        load_stage!("prepare");
        let change = self
            .world_bindings
            .poll(tracing, self.loc_service.as_deref());
        load_stage!("evaluate");
        let world_dirty = change != Impact::Same;
        #[cfg(feature = "dev-tools")]
        self.inspector.after_poll();
        if world_dirty {
            self.evict_bound_layers();
        }
        let extension_dirty = std::mem::take(&mut self.extension.paint_dirty);
        // Taking an input frame transfers its entries. If the host discarded it,
        // a clean tick still needs to emit hits for the unpresented generation.
        let paint_dirty = extension_dirty
            || world_dirty
            || (self.hit_entries.is_empty()
                && self.pending_hit_edit.is_none()
                && !self.last_packet.nodes.is_empty()
                && self
                    .presented_pointer_frame
                    .as_ref()
                    .is_some_and(|frame| frame.packet_generation != self.packet_generation));
        let vm_dirty_class = if self.last_vm_version == self.view_model.version {
            VmDirtyClass::None
        } else if dirty_keys.is_empty() {
            VmDirtyClass::Layout
        } else {
            let mut cls = self.vm_slots.classify_dirty_keys(&dirty_keys);
            if cls != VmDirtyClass::Layout {
                let touches_editor_source = dirty_keys.iter().any(|k| {
                    self.tree_grids.contains_key(k)
                        || self.node_graphs.contains_key(k)
                        || self.timelines.contains_key(k)
                        || self.curve_editors.contains_key(k)
                        || self.color_ramps.contains_key(k)
                        || self.code_editors.contains_key(k)
                });
                if touches_editor_source {
                    cls = VmDirtyClass::Layout;
                }
            }
            cls
        };
        let reusable = self.template.is_some()
            && self.packet_generation > 0
            && self.last_built_epoch == self.ui_state_epoch
            && !extension_dirty
            && (self.last_vm_version == self.view_model.version
                || vm_dirty_class == VmDirtyClass::None)
            && !any_scroll_or_spring_active
            && !self.has_active_motion_nodes
            && !self.has_active_time_effects
            && !self.has_screen_markers
            && !(inputs.is_some() && self.allow_graph_textures && self.has_graph_widgets)
            && !self.guide_overlay.active
            && !(!self.active_tooltip.node_id.is_empty() && !self.active_tooltip.visible)
            && !self.collect_pointer_paints
            && !self.collect_resolved_stencil_clips;
        let reusable = if let Some(edit) = patch {
            let updated = reusable
                && self.last_vm_version == self.view_model.version
                && self.patch_source_tree(edit);
            self.bump_ui_epoch();
            if updated {
                self.last_built_epoch = self.ui_state_epoch;
                self.persistent_layout.layout_epoch = self.ui_state_epoch;
                #[cfg(feature = "dev-tools")]
                self.finish_trace("local_layout", "source_subtree");
                return &self.last_packet;
            }
            // The speculative layout may already contain new children. Discard
            // that scratch state before walking the accepted template normally.
            self.persistent_layout.clear_all();
            self.style_cache.clear();
            false
        } else {
            reusable
        };
        let local = if world_dirty
            && reusable
            && self.pending_hit_edit.is_none()
            && self.persistent_layout.is_valid_for(
                self.env.viewport_w,
                self.env.viewport_h,
                self.dpi_scale,
                self.ui_state_epoch,
            ) {
            self.update_bound_nodes()
        } else {
            None
        };
        // A redraw packet still contains BeginRetainer/EndRetainer. Convert it to
        // blits once before allowing in-place patches or whole-packet reuse.
        let reusable = reusable && self.last_packet.retainer_stats.redrawn_this_frame == 0;
        // Keep the existing hit table until we know whether the entire packet
        // must be emitted. Both paths use this one Taffy result.
        let visibility = change >= Impact::Visibility;
        let retired = if world_dirty || !reusable || paint_dirty {
            self.gate_batch.take()
        } else {
            None
        };
        if reusable
            && local.is_some()
            && (local == Some(true) || visibility)
            && self.patch_boundary(inputs, local == Some(true), false)
        {
            self.last_vm_version = self.view_model.version;
            #[cfg(feature = "dev-tools")]
            self.finish_trace(
                "local_layout",
                if visibility {
                    "subtree"
                } else {
                    "layout_boundary"
                },
            );
            return &self.last_packet;
        }
        if local == Some(true) {
            let exterior = self.flow_snapshot();
            let persistent = &mut self.persistent_layout;
            if let Some(id) = persistent.root_id {
                let ok = persistent
                    .taffy
                    .compute_layout_with_measure(
                        id,
                        tf::Size {
                            width: tf::AvailableSpace::Definite(self.env.viewport_w),
                            height: tf::AvailableSpace::Definite(self.env.viewport_h),
                        },
                        extensions::measure_text(&self.atlas, self.dpi_scale),
                    )
                    .is_ok();
                #[cfg(feature = "dev-tools")]
                self.inspector.before_emit();
                if ok
                    && reusable
                    && exterior.is_some_and(|boxes| {
                        boxes
                            .iter()
                            .all(|(id, before)| persistent.taffy.layout(*id).ok() == Some(before))
                    })
                    && self.patch_boundary(inputs, true, true)
                {
                    self.last_vm_version = self.view_model.version;
                    #[cfg(feature = "dev-tools")]
                    self.finish_trace("local_layout", "flow_boundary");
                    return &self.last_packet;
                }
                if ok && reusable && self.patch_layout_group(inputs) {
                    self.last_vm_version = self.view_model.version;
                    #[cfg(feature = "dev-tools")]
                    self.finish_trace(
                        "local_layout",
                        if visibility {
                            "isolated_visibility"
                        } else {
                            "isolated_group"
                        },
                    );
                    return &self.last_packet;
                }
            }
        }
        if reusable && local == Some(false) && visibility && self.patch_layout_group(inputs) {
            self.last_vm_version = self.view_model.version;
            #[cfg(feature = "dev-tools")]
            self.finish_trace("patch", "isolated_visibility");
            return &self.last_packet;
        }
        if reusable && local == Some(false) && !visibility && self.patch_bound_packet(inputs) {
            self.last_vm_version = self.view_model.version;
            #[cfg(feature = "dev-tools")]
            self.finish_trace("patch", "isolated_leaf");
            return &self.last_packet;
        }
        if reusable && !paint_dirty {
            self.last_vm_version = self.view_model.version;
            self.last_packet.accessibility_snapshot.frame_index = self.frame_counter;
            #[cfg(feature = "dev-tools")]
            self.finish_trace(
                "reuse",
                if self.world_stats().changed > 0 {
                    "same_output"
                } else {
                    "clean"
                },
            );
            return &self.last_packet;
        }

        let restore =
            if visibility && reusable && local.is_some() && self.can_exchange_batch(inputs) {
                self.gate_batch = Some(self.retire_batch());
                retired.filter(|b| b.ready())
            } else {
                None
            };
        self.pending_hit_edit = None;
        self.hit_entries.clear();
        self.input_regions.clear();
        self.scrollbar_hits.clear();
        self.frame_synth_nodes.clear();
        self.frame_synth_hits.clear();
        self.frame_style_cache_hits = 0;
        let Some(root_tpl) = self.template.as_ref().map(Arc::clone) else {
            self.overlay_buttons.clear();
            self.last_packet = UiRenderPacket {
                viewport: [self.env.viewport_w as u32, self.env.viewport_h as u32],
                quality_tier: self.quality_tier,
                ..Default::default()
            };
            self.last_built_epoch = self.ui_state_epoch;
            self.last_vm_version = self.view_model.version;
            return &self.last_packet;
        };

        // Optional host-pushed modifier keys from ViewModel (`__Input.Shift`, `__Input.Ctrl`, `__Input.Alt`)
        if let Some(&s) = self.view_model.bools.get("__Input.Shift") {
            self.input_shift_held = s;
        }
        if let Some(&c) = self.view_model.bools.get("__Input.Ctrl") {
            self.input_ctrl_held = c;
        }
        if let Some(&a) = self.view_model.bools.get("__Input.Alt") {
            self.input_alt_held = a;
        }

        // Ensure every `<TextInput>`, `<RichTextEditor>`, `<TreeDataGrid>`, `<NodeGraphCanvas>`, and `<TimelineCanvas>` is synced.
        self.has_active_motion_nodes = false;
        self.has_active_time_effects = false;
        self.has_screen_markers = false;
        self.has_graph_widgets = false;
        let layout_hint = self.sync_template_editors(&root_tpl);
        self.active_ime_area = None;

        let can_skip_layout = (!world_dirty || local == Some(false))
            && self.packet_generation > 0
            && self.last_built_epoch == self.ui_state_epoch
            && (vm_dirty_class == VmDirtyClass::PaintOnly
                || (paint_dirty && vm_dirty_class == VmDirtyClass::None))
            && self.persistent_layout.is_valid_for(
                self.env.viewport_w,
                self.env.viewport_h,
                self.dpi_scale,
                self.ui_state_epoch,
            )
            && !self.has_active_motion_nodes
            && !self.has_active_time_effects
            && !any_scroll_or_spring_active
            && !self.has_screen_markers
            && !(inputs.is_some() && self.allow_graph_textures && self.has_graph_widgets);

        let mut total_virtual_rows = 0u32;
        let mut instantiated_virtual_rows = 0u32;
        let mut input_diagnostics = Vec::new();
        load_stage!("sync");
        let mut persistent = std::mem::take(&mut self.persistent_layout);
        let root_id = if can_skip_layout || local == Some(true) {
            // A boundary may have been laid out as a temporary root. Restore
            // its placement before any full emission, including paint-only.
            if can_skip_layout
                && let Some(id) = persistent.root_id
                && persistent.taffy.dirty(id).unwrap_or(false)
            {
                let _ = persistent.taffy.compute_layout_with_measure(
                    id,
                    tf::Size {
                        width: tf::AvailableSpace::Definite(self.env.viewport_w),
                        height: tf::AvailableSpace::Definite(self.env.viewport_h),
                    },
                    extensions::measure_text(&self.atlas, self.dpi_scale),
                );
            }
            if local.is_none() {
                let affected = self.vm_slots.affected_nodes(&dirty_keys);
                self.apply_paint_only_vm_updates(&root_tpl, &affected, &mut persistent);
            }
            total_virtual_rows = persistent.last_total_vrows;
            instantiated_virtual_rows = persistent.last_inst_vrows;
            if can_skip_layout {
                self.layout_skipped_frames += 1;
            } else {
                self.layout_recomputed_frames += 1;
            }
            persistent.root_id
        } else {
            self.bound.reset(self.world_bindings.len());
            let empty_ovr = HashMap::new();
            // A small root can own thousands of grandchildren. A stylesheet
            // that can hide a whole branch makes the deeper count uncertain.
            let mut hint = layout_hint.min(8192);
            if persistent.node_ids.capacity() == 0
                && hint >= 64
                && self
                    .stylesheet
                    .rules
                    .iter()
                    .any(|r| r.declarations.iter().any(|(k, _)| k == "display"))
            {
                hint = hint.min(root_tpl.children.len().saturating_add(1));
            }
            if persistent.node_ids.capacity() == 0 && hint >= 64 {
                persistent.taffy = tf::TaffyTree::with_capacity(hint);
                persistent.taffy.disable_rounding();
                persistent.node_ids.reserve(hint);
            }
            // A fresh tree has no stale nodes to remove.
            let mut seen_ids = (!persistent.node_ids.is_empty())
                .then(|| HashSet::with_capacity(persistent.node_ids.len().max(hint)));
            let rid = self.build_taffy_subtree_rec(
                &mut persistent,
                &mut seen_ids,
                &root_tpl,
                &mut Vec::new(),
                &empty_ovr,
                None,
                &mut total_virtual_rows,
                &mut instantiated_virtual_rows,
                inputs,
                &mut input_diagnostics,
            );
            persistent.relink = None;
            if let Some(seen) = seen_ids {
                persistent.prune_unseen(&seen);
            }
            load_stage!("tree");
            // Run REAL Taffy 0.7.7 layout with fast `rh_text` HarfBuzz measurement callback!
            let atlas_ref = &self.atlas;
            let layout_dpi_scale = self.dpi_scale;
            if let Some(root_nid) = rid {
                let _ = persistent.taffy.compute_layout_with_measure(
                    root_nid,
                    tf::Size {
                        width: tf::AvailableSpace::Definite(self.env.viewport_w),
                        height: tf::AvailableSpace::Definite(self.env.viewport_h),
                    },
                    extensions::measure_text(atlas_ref, layout_dpi_scale),
                );
            }
            // Newly mounted flyouts may be nested in a scrollable inspector.
            // Reveal them before paint and hit testing, never on a later user scroll.
            let tree = &persistent.taffy;
            for child in persistent.reveal_on_mount.drain(..) {
                let Ok(layout) = tree.layout(child) else {
                    continue;
                };
                let height = layout.size.height;
                let mut top = layout.location.y;
                let mut next = tree.parent(child);
                while let Some(id) = next {
                    let (Ok(bounds), Some(ctx)) = (tree.layout(id), tree.get_node_context(id))
                    else {
                        break;
                    };
                    if ctx.style.overflow == UiOverflow::Scroll {
                        let viewport = bounds.size.height;
                        let old = self
                            .scroll_offsets
                            .get(&ctx.node_id)
                            .copied()
                            .unwrap_or_default();
                        let offset = (top + height - viewport).max(old).min(top).max(0.0);
                        if height > 0.0 && viewport > 0.0 && offset != old {
                            self.scroll_offsets.insert(ctx.node_id.clone(), offset);
                            self.scroll_velocities.remove(&ctx.node_id);
                        }
                        break;
                    }
                    top += bounds.location.y;
                    next = tree.parent(id);
                }
            }
            load_stage!("layout");
            persistent.root_id = rid;
            persistent.viewport = [self.env.viewport_w, self.env.viewport_h];
            persistent.dpi_scale = self.dpi_scale;
            persistent.layout_epoch = self.ui_state_epoch;
            persistent.last_total_vrows = total_virtual_rows;
            persistent.last_inst_vrows = instantiated_virtual_rows;
            persistent.valid = rid.is_some();
            self.layout_recomputed_frames += 1;
            rid
        };
        let eff_scale = self.dpi_scale.clamp(0.5, 4.0);
        let phys_w = (self.env.viewport_w * eff_scale).round().max(1.0) as u32;
        let phys_h = (self.env.viewport_h * eff_scale).round().max(1.0) as u32;
        self.a11y_tree_revision = self.a11y_tree_revision.wrapping_add(1).max(1);
        let focused_nid = self.focused_id.as_deref().map(stable_accessibility_node_id);
        let mut packet = UiRenderPacket {
            indexed_instance_inputs: inputs.map_or((0, 0), |v| v.indexed_instance_inputs()),
            input_diagnostics,
            viewport: [phys_w, phys_h],
            logical_viewport: [self.env.viewport_w, self.env.viewport_h],
            dpi_scale: eff_scale,
            quality_tier: self.quality_tier,
            last_rhss_reload_us: self.last_rhss_reload_us,
            last_rhui_reload_us: self.last_rhui_reload_us,
            accessibility_snapshot: AccessibilityTreeSnapshot {
                tree_revision: self.a11y_tree_revision,
                focused_node_id: focused_nid,
                live_announcements: self.live_announcements.clone(),
                nodes: Vec::new(),
                frame_index: self.frame_counter,
                active_locale: self.env.active_locale.clone(),
                dpi_scale: eff_scale,
                focused_id: self.focused_id.clone(),
                ime_area: None,
                ime_composition: self.ime_event.clone(),
                root_ids: root_id.iter().map(|_| root_tpl.id.clone()).collect(),
            },
            ..Default::default()
        };
        packet.retainer_stats.total_virtual_rows = total_virtual_rows;
        packet.retainer_stats.instantiated_virtual_rows = instantiated_virtual_rows;
        packet.retainer_stats.layout_skipped_frames = self.layout_skipped_frames;
        packet.retainer_stats.layout_recomputed_frames = self.layout_recomputed_frames;
        packet.retainer_stats.style_cache_hits = self.frame_style_cache_hits;

        self.emitted_graph_slots = 0;
        let full_clip = [0.0, 0.0, self.env.viewport_w, self.env.viewport_h];
        let mut shared_kawase_used = false;
        let mut pending_hot_targets: Vec<(usize, String)> = Vec::new();
        #[cfg(feature = "dev-tools")]
        self.inspector.before_emit();
        self.bound.record_packet();
        if restore.is_none() {
            self.bound.starts.reserve_exact(persistent.node_ids.len());
        }
        let restored = restore.is_some();
        if !restored && root_id.is_some() {
            // Size from instantiated nodes, including the root. Capping at 4096
            // previously triggered a full copy when the 4097th node was appended.
            let count = persistent.node_ids.len().min(16384);
            if count >= 64 {
                packet.nodes.reserve(count);
                if self.stable_ref_map.is_empty() {
                    self.stable_ref_map.reserve(count);
                }
                self.hit_entries.reserve(count);
                self.input_regions.reserve(count);

                // The previous CPU packet is exclusively owned here. Input snapshots,
                // retained batches and submitted packets have their own storage.
                // Leave last_packet.nodes intact for overlays reading previous bounds.
                fn recycle<T>(old: &mut Vec<T>, max_capacity: usize) -> Vec<T> {
                    if old.capacity() > max_capacity {
                        return Vec::new();
                    }
                    old.clear();
                    std::mem::take(old)
                }
                let old = &mut self.last_packet;
                let limit = count * 2;
                packet.accessibility_snapshot.nodes =
                    recycle(&mut old.accessibility_snapshot.nodes, limit);
                packet.accessibility_snapshot.nodes.reserve(count);
                packet.accessibility_tree = recycle(&mut old.accessibility_tree, limit);
                packet.commands = recycle(&mut old.commands, limit);
                packet.sdf_instances = recycle(&mut old.sdf_instances, limit);
                if packet.sdf_instances.capacity() == 0 {
                    packet
                        .sdf_instances
                        .reserve_exact(persistent.surface_hint.min(count));
                }
                packet.msdf_glyphs = recycle(&mut old.msdf_glyphs, count * 16);
                packet.coverage_glyphs = recycle(&mut old.coverage_glyphs, count * 16);
                packet.sdf_r8_glyphs = recycle(&mut old.sdf_r8_glyphs, count * 16);
                packet.vector_glyphs = recycle(&mut old.vector_glyphs, count * 16);
            }
        }
        if let Some(batch) = restore {
            self.restore_batch(&mut packet, batch);
        } else if let Some(root_nid) = root_id {
            self.emit_subtree(
                &persistent.taffy,
                root_nid,
                None,
                None,
                0.0,
                0.0,
                full_clip,
                Mat4::IDENTITY,
                &[],
                inputs,
                dt,
                &mut shared_kawase_used,
                &mut StencilCoverage::default(),
                &mut pending_hot_targets,
                &mut packet,
            );
        }
        self.bound.recording = false;
        self.persistent_layout = persistent;
        load_stage!("emit");

        if visibility || (self.world_bindings.active() && self.focused_id.is_some()) {
            self.dismiss_absent_targets(&mut packet);
        }
        // Sync live IME candidate box rect & OS text-input activation state!
        packet.ime_input_area = self.active_ime_area.map(|(r, _)| r);
        packet.ime_cursor_offset_dp = self.active_ime_area.map(|(_, c)| c).unwrap_or(0.0);
        packet.text_input_focused = self.is_text_input_focused();
        packet.accessibility_snapshot.ime_area = packet.ime_input_area;
        packet.accessibility_snapshot.ime_composition = self
            .focused_id
            .as_ref()
            .and_then(|fid| self.text_editors.get(fid))
            .and_then(|ed| ed.ime_composition().cloned())
            .or_else(|| self.ime_event.clone());
        self.sync_os_ime_window_state();

        // Advance 400ms hover dwell tooltip timer
        let avoid_rects = self.collect_avoid_rects();
        self.active_tooltip.advance_scaled(
            dt,
            self.env.viewport_w,
            self.env.viewport_h,
            &avoid_rects,
            self.dpi_scale,
        );

        // Resolve `guide-hot-target="<child_id>"` -> precise interactive `hot_rect` (native-ai-guide-spec §2.2)
        if !pending_hot_targets.is_empty() {
            self.bound.invalidate_guide_ranges();
            let rect_by_id: HashMap<String, [f32; 4]> = packet
                .nodes
                .iter()
                .flat_map(|n| [(n.id.clone(), n.rect), (n.guide_id.clone(), n.rect)])
                .collect();
            for (node_idx, target_id) in pending_hot_targets {
                if let Some(&hr) = rect_by_id.get(&target_id) {
                    let mut hit = self.hit_entries.get_mut(node_idx).map(|(n, _)| n);
                    if let Some(n) = packet.nodes.get_mut(node_idx) {
                        // Reuse the patched node only when both entries referred to
                        // the very same snapshot before the copy-on-write update.
                        if let Some(h) = hit.as_deref_mut()
                            && Arc::ptr_eq(&n.0, &h.0)
                        {
                            n.make_mut().hot_rect = hr;
                            *h = n.clone();
                            continue;
                        }
                        n.make_mut().hot_rect = hr;
                    }
                    if let Some(h) = hit {
                        h.make_mut().hot_rect = hr;
                    }
                }
            }
        }

        // Attach registered self-drawn surface virtual targets (Viewport3D, RhMotion, Repro, Curve)
        packet.virtual_targets = self.all_virtual_targets();

        // Composite focus ring, floating `<ColorPicker>`, `<Select>`/`<ComboBox>`, `<ContextMenu>`, & 400ms `<Tooltip>` ABOVE regular panels and BELOW `GuideOverlayLayer`!
        self.emit_focus_ring_overlay(&mut packet);
        self.emit_color_picker_popover(&mut packet);
        self.emit_combo_box_popover(&mut packet);
        self.emit_context_menu_popover(&mut packet);
        self.emit_hover_tooltip_overlay(&mut packet);

        // Composite top-layer system-reserved `GuideOverlayLayer` above ALL popups/menus/tooltips!
        self.emit_guide_overlay_commands(&mut packet);
        packet.guide_overlay = self.guide_overlay.clone();

        packet.msdf_atlas_version = self.atlas.dirty_version;
        packet.sdf_r8_atlas_version = self.sdf_r8_atlas.dirty_version;
        packet.coverage_atlas_version = self.coverage_atlas.dirty_version;
        packet.vector_atlas_version = self.atlas.vector_atlas.dirty_version;
        packet.dynamic_atlas_version = self.dynamic_atlas.dirty_version;
        packet.dynamic_atlas_resident_count = self.dynamic_atlas.resident_count() as u32;
        packet.msdf_atlas_dim = self.atlas.width;
        packet.active_font_preset = self.atlas.engine.active_preset().to_string();
        packet.loaded_fonts = self.atlas.engine.font_names();
        packet.active_locale = self.env.active_locale.clone();
        packet.active_is_rtl = self.force_rtl;
        self.last_packet = packet;
        self.last_built_epoch = self.ui_state_epoch;
        self.last_vm_version = self.view_model.version;
        self.packet_generation = self.packet_generation.wrapping_add(1).max(1);
        #[cfg(feature = "dev-tools")]
        if restored {
            self.finish_trace("emit", "batch_restore");
        } else if local == Some(true) {
            self.finish_trace("local_layout", "taffy_dirty_path");
        } else if can_skip_layout {
            self.finish_trace(
                "emit",
                if local.is_some() {
                    "packet_topology_or_layer"
                } else {
                    "paint_dirty"
                },
            );
        } else {
            let reason = if self
                .world_bindings
                .changes()
                .iter()
                .any(|(_, e)| *e == crate::world_binding::Impact::Tree)
            {
                "visibility"
            } else if vm_dirty_class == VmDirtyClass::Layout {
                "view_model"
            } else if any_scroll_or_spring_active
                || self.has_active_motion_nodes
                || self.has_active_time_effects
            {
                "animation"
            } else if world_dirty {
                "structural_or_mixed"
            } else {
                "template_or_viewport"
            };
            self.finish_trace("full", reason);
        }
        &self.last_packet
    }

    // Also collect a bounded cold capacity hint on this existing traversal.
    // This never decides what gets laid out or which editors are synchronized.
    fn sync_template_editors(&mut self, node: &UiTemplateNode) -> usize {
        self.has_graph_widgets |= node.attrs.contains_key("graph-src");
        if node.screen_marker.is_some() || node.space == UiPanelSpace::WorldPanel3D {
            self.has_screen_markers = true;
        }
        let mut tag_buf = [0; 64];
        let tag_low = folded(&node.tag, &mut tag_buf);
        if tag_low == "textinput"
            || tag_low == "input"
            || tag_low == "richtexteditor"
            || tag_low == "searchbox"
        {
            let is_multiline = tag_low == "richtexteditor";
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .or_else(|| node.attrs.get("vm-key"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Input_{}", node.id));
            if !self.view_model.strings.contains_key(&vm_key) {
                if let Some(ref raw) = node.text {
                    if !raw.is_empty() {
                        let interp = self.view_model.interpolate_text(raw);
                        self.view_model.set_string(vm_key.clone(), interp);
                    }
                }
            }
            let vm_val = self
                .view_model
                .strings
                .get(&vm_key)
                .cloned()
                .unwrap_or_default();
            let ed = self.text_editors.entry(node.id.clone()).or_insert_with(|| {
                RichTextEditor::with_text(node.id.clone(), is_multiline, &vm_val)
            });
            ed.multiline = is_multiline;
            if ed.ime_composition().is_none() && ed.text() != vm_val {
                ed.set_text_silent(&vm_val);
            }
        } else if tag_low == "treedatagrid" || tag_low == "virtualtreedatagrid" {
            self.sync_tree_grid_from_node(node);
        } else if tag_low == "nodegraphcanvas" {
            self.sync_node_graph_from_node(node);
        } else if tag_low == "timelinecanvas" {
            self.sync_timeline_from_node(node);
        } else {
            self.sync_specialized_wave1_node(node, &tag_low);
        }
        if node.children.is_empty() {
            return 1;
        }
        let mut count = 1;
        for ch in &node.children {
            count += self.sync_template_editors(ch);
        }
        if node.condition_expr.is_some()
            || node.screen_marker.is_some()
            || node.space == UiPanelSpace::WorldPanel3D
            || !node.variant_overrides.is_empty()
            || node.bindings.contains_key("style")
            || self
                .world_bindings
                .output(node)
                .is_some_and(|o| o.suppressed())
            || matches!(
                tag_low.as_ref(),
                "virtuallist"
                    | "collapsiblesection"
                    | "nodetemplate"
                    | "graphnodetemplate"
                    | "celltemplate"
                    | "rowtemplate"
            )
            || node
                .style_plan
                .as_ref()
                .is_some_and(|p| p.may_hide_children())
        {
            1
        } else {
            count
        }
    }

    fn sync_tree_grid_from_node(&mut self, node: &UiTemplateNode) {
        let source_attr = node
            .attrs
            .get("source")
            .or_else(|| node.attrs.get("grid-id"))
            .cloned();
        let grid_key = source_attr
            .as_ref()
            .filter(|k| {
                self.tree_grids.contains_key(*k)
                    || self.view_model.lists.contains_key(*k)
                    || self.view_model.strings.contains_key(*k)
            })
            .cloned()
            .unwrap_or_else(|| node.id.clone());

        let cols = parse_tree_columns_attr(node.attrs.get("columns").map(String::as_str));
        let row_h = node
            .attrs
            .get("row-height")
            .or_else(|| node.attrs.get("item-height"))
            .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
            .map(|v| v.clamp(16.0, 64.0));
        let hdr_h = node
            .attrs
            .get("header-height")
            .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
            .map(|v| v.clamp(0.0, 48.0));

        // Sync from ViewModel `lists` or `strings` when `source` points to a `Vm.*` entry
        if let Some(ref src_key) = source_attr {
            if let Some(rows) = self.view_model.lists.get(src_key).cloned() {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                rows.len().hash(&mut h);
                for r in &rows {
                    r.hash(&mut h);
                }
                if let Some(col_s) = node.attrs.get("columns") {
                    col_s.hash(&mut h);
                }
                let sig = h.finish();
                let changed = self.tree_grid_source_hashes.get(&grid_key).copied() != Some(sig);
                if changed {
                    self.tree_grid_source_hashes.insert(grid_key.clone(), sig);
                    let prev_expanded = self
                        .tree_grids
                        .get(&grid_key)
                        .map(|g| g.snapshot_expanded_map())
                        .unwrap_or_default();
                    let prev_col_widths = self
                        .tree_grids
                        .get(&grid_key)
                        .map(|g| g.snapshot_column_widths())
                        .unwrap_or_default();
                    let col_specs = cols
                        .unwrap_or_else(|| vec![TreeColumnSpec::proportional("name", "Name", 1.0)]);
                    let grid = self
                        .tree_grids
                        .entry(grid_key.clone())
                        .or_insert_with(|| VirtualTreeDataGrid::new(&grid_key, col_specs.clone()));
                    grid.columns = col_specs;
                    grid.restore_column_widths(&prev_col_widths);
                    let identity = |id: Option<TreeNodeId>| {
                        id.and_then(|i| grid.node(i)).map(|n| n.semantic_id.clone())
                    };
                    let anchor = identity(grid.selection_anchor());
                    let primary = identity(grid.selected_node());
                    grid.clear_nodes();
                    grid.reserve_nodes(rows.len());
                    let mut id_map: Vec<TreeNodeId> = Vec::with_capacity(rows.len());
                    let mut selected_ids = Vec::new();
                    for raw in &rows {
                        if let Some(rest) = raw.strip_prefix("@row|") {
                            // Format: @row|parent_idx_or_dash|expanded|selected|vis|semantic_id|col0|col1|...
                            let parts: Vec<&str> = rest.split('|').collect();
                            let parent_nid = parts
                                .first()
                                .and_then(|p| {
                                    if *p == "-" || p.is_empty() {
                                        None
                                    } else {
                                        p.parse::<usize>().ok()
                                    }
                                })
                                .and_then(|pi| id_map.get(pi).copied());
                            let default_exp = parts
                                .get(1)
                                .map(|v| *v != "0" && *v != "0!")
                                .unwrap_or(true);
                            let force_exp = parts
                                .get(1)
                                .map(|v| *v == "1!" || *v == "0!")
                                .unwrap_or(false);
                            let is_sel = parts.get(2).map(|v| *v == "1").unwrap_or(false);
                            let vis_flag = parts.get(3).map(|v| *v != "0").unwrap_or(true);
                            let sem_id = parts.get(4).copied().unwrap_or("").to_string();
                            let expanded = if force_exp {
                                default_exp
                            } else {
                                prev_expanded.get(&sem_id).copied().unwrap_or(default_exp)
                            };
                            let mut cells: Vec<TreeCellValue> = parts
                                .iter()
                                .skip(5)
                                .map(|c| TreeCellValue::Text((*c).to_string()))
                                .collect();
                            if grid
                                .columns
                                .iter()
                                .any(|c| c.id.eq_ignore_ascii_case("vis"))
                                && cells.len() < grid.columns.len()
                            {
                                cells.push(TreeCellValue::Text(if vis_flag {
                                    "@vis:1".into()
                                } else {
                                    "@vis:0".into()
                                }));
                            }
                            let nid = grid.add_node(parent_nid, sem_id, expanded, cells);
                            id_map.push(nid);
                            if is_sel {
                                selected_ids.push(nid);
                            }
                        } else {
                            let nid = grid.add_node(
                                None,
                                raw.clone(),
                                true,
                                vec![TreeCellValue::Text(raw.clone())],
                            );
                            id_map.push(nid);
                        }
                    }
                    grid.restore_selection(selected_ids, anchor.as_deref(), primary.as_deref());
                }
            } else if let Some(json_str) = self.view_model.strings.get(src_key).cloned() {
                if !json_str.trim().is_empty() {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    json_str.hash(&mut h);
                    let sig = h.finish();
                    if self.tree_grid_source_hashes.get(&grid_key).copied() != Some(sig) {
                        self.tree_grid_source_hashes.insert(grid_key.clone(), sig);
                        if let Ok(parsed_grid) =
                            VirtualTreeDataGrid::from_json_str(&grid_key, &json_str)
                        {
                            self.tree_grids.insert(grid_key.clone(), parsed_grid);
                        }
                    }
                }
            }
        }

        if let Some(grid) = self.tree_grids.get_mut(&grid_key) {
            grid.multi_select = node.attrs.get("multi-select").is_some_and(|v| v == "true");
            grid.drop_on_row = node.attrs.get("drop-on-row").is_some_and(|v| v == "true");
            if let Some(rh) = row_h {
                grid.row_height = rh;
            }
            if let Some(hh) = hdr_h {
                grid.header_height = hh;
            }
            if let Some(filter_expr) = node
                .attrs
                .get("filter")
                .or_else(|| node.attrs.get("filter-bind"))
            {
                let q = self
                    .view_model
                    .strings
                    .get(filter_expr)
                    .map(String::as_str)
                    .unwrap_or_else(|| {
                        if filter_expr.starts_with("Vm.") {
                            ""
                        } else {
                            filter_expr.as_str()
                        }
                    });
                grid.set_search_filter(q);
            }
        }

        if let Some(reveal_expr) = node.attrs.get("reveal-bind") {
            let token = self
                .view_model
                .strings
                .get(reveal_expr)
                .map(String::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if !token.is_empty()
                && self
                    .tree_grid_reveal_tokens
                    .get(&node.id)
                    .map(String::as_str)
                    != Some(token.as_str())
            {
                self.tree_grid_reveal_tokens
                    .insert(node.id.clone(), token.clone());
                let sem = token
                    .split_once(':')
                    .map(|(_, s)| s)
                    .unwrap_or(token.as_str())
                    .trim()
                    .to_string();
                if !sem.is_empty() {
                    if let Some(grid) = self.tree_grids.get_mut(&grid_key) {
                        grid.expand_ancestors_of_semantic(&sem);
                        grid.select_by_semantic_id(&sem);
                    }
                    self.pending_tree_grid_reveals.insert(node.id.clone(), sem);
                    self.touch_inertia.remove(&node.id);
                    self.scroll_velocities.remove(&node.id);
                    self.bump_ui_epoch();
                }
            }
        }
    }

    fn sync_node_graph_from_node(&mut self, node: &UiTemplateNode) {
        let key = node
            .attrs
            .get("source")
            .filter(|k| {
                self.node_graphs.contains_key(*k) || self.view_model.strings.contains_key(*k)
            })
            .cloned()
            .unwrap_or_else(|| node.id.clone());
        if let Some(src_key) = node.attrs.get("source") {
            if let Some(json_str) = self.view_model.strings.get(src_key).cloned() {
                if !json_str.trim().is_empty() {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    json_str.hash(&mut h);
                    let sig = h.finish();
                    if self.node_graph_source_hashes.get(&key).copied() != Some(sig) {
                        self.node_graph_source_hashes.insert(key.clone(), sig);
                        if let Ok(g) = NodeGraphState::from_json_str(&key, &json_str) {
                            self.node_graphs.insert(key.clone(), g);
                        }
                    }
                }
            }
        }
        self.node_graphs
            .entry(key.clone())
            .or_insert_with(|| NodeGraphState::new(&key));
    }

    fn sync_timeline_from_node(&mut self, node: &UiTemplateNode) {
        let key = node
            .attrs
            .get("source")
            .filter(|k| self.timelines.contains_key(*k) || self.view_model.strings.contains_key(*k))
            .cloned()
            .unwrap_or_else(|| node.id.clone());
        if let Some(src_key) = node.attrs.get("source") {
            if let Some(json_str) = self.view_model.strings.get(src_key).cloned() {
                if !json_str.trim().is_empty() {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    json_str.hash(&mut h);
                    let sig = h.finish();
                    if self.timeline_source_hashes.get(&key).copied() != Some(sig) {
                        self.timeline_source_hashes.insert(key.clone(), sig);
                        if let Ok(t) = TimelineState::from_json_str(&key, &json_str) {
                            self.timelines.insert(key.clone(), t);
                        }
                    }
                }
            }
        }
        self.timelines
            .entry(key.clone())
            .or_insert_with(|| TimelineState::new(&key));
    }

    pub fn desired_os_text_input_state(&self) -> (bool, Option<(TextInputAreaRect, f32)>) {
        let is_text_focused = self
            .focused_id
            .as_ref()
            .map(|fid| self.text_editors.contains_key(fid))
            .unwrap_or(false);
        (
            is_text_focused,
            if is_text_focused {
                self.active_ime_area
            } else {
                None
            },
        )
    }

    pub fn sync_os_ime_window_state(&mut self) {
        let is_text_focused = self
            .focused_id
            .as_ref()
            .map(|fid| self.text_editors.contains_key(fid))
            .unwrap_or(false);
        if is_text_focused {
            if !self.ime_os_active {
                if let Some(ref host) = self.display_host {
                    host.start_text_input(0);
                }
                self.ime_os_active = true;
            }
            if let Some((area, cur_off)) = self.active_ime_area {
                if let Some(ref host) = self.display_host {
                    host.set_text_input_area(0, area, cur_off);
                }
            }
        } else if self.ime_os_active {
            if let Some(ref host) = self.display_host {
                host.stop_text_input(0);
            }
            self.ime_os_active = false;
        }
    }
}

/// The painted part of an aspect-fitted texture, in the slot's original layout coordinates.
pub fn fit_preview_rect(rect: [f32; 4], width: u32, height: u32) -> [f32; 4] {
    let width = width.max(1) as f32;
    let height = height.max(1) as f32;
    let scale = (rect[2] / width).min(rect[3] / height);
    let (w, h) = (width * scale, height * scale);
    [
        rect[0] + (rect[2] - w) * 0.5,
        rect[1] + (rect[3] - h) * 0.5,
        w,
        h,
    ]
}

pub fn transform_rect_bounds(world_xf: &Mat4, rect: [f32; 4]) -> [f32; 4] {
    if mat4_is_pure_translation(world_xf) {
        let tx = world_xf.cols[3][0];
        let ty = world_xf.cols[3][1];
        return [rect[0] + tx, rect[1] + ty, rect[2], rect[3]];
    }
    let [x, y, w, h] = rect;
    let pts = [
        transform_point_2d(world_xf, x, y),
        transform_point_2d(world_xf, x + w, y),
        transform_point_2d(world_xf, x + w, y + h),
        transform_point_2d(world_xf, x, y + h),
    ];
    let min_x = pts.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
    let max_x = pts.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
    let min_y = pts.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let max_y = pts.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
    [
        min_x,
        min_y,
        (max_x - min_x).max(0.0),
        (max_y - min_y).max(0.0),
    ]
}

fn editor_gutter(tag: &str) -> f32 {
    if tag.eq_ignore_ascii_case("SearchBox") {
        20.0
    } else {
        0.0
    }
}

fn resolve_padding_px(style: &HitStyle, w: f32, h: f32) -> [f32; 4] {
    let conv = |len: crate::style::UiLength, basis: f32| match len {
        crate::style::UiLength::Px(p) => p,
        crate::style::UiLength::Percent(pct) => basis * (pct * 0.01),
        crate::style::UiLength::Auto => 0.0,
    };
    [
        conv(style.padding[0], h),
        conv(style.padding[1], w),
        conv(style.padding[2], h),
        conv(style.padding[3], w),
    ]
}

fn scale_rect(rect: [f32; 4], scale: f32) -> [f32; 4] {
    [
        rect[0] * scale,
        rect[1] * scale,
        rect[2] * scale,
        rect[3] * scale,
    ]
}

fn find_template_attr(node: &UiTemplateNode, target_id: &str, attr_key: &str) -> Option<String> {
    if node.id == target_id {
        return node.attrs.get(attr_key).cloned();
    }
    for ch in &node.children {
        if let Some(v) = find_template_attr(ch, target_id, attr_key) {
            return Some(v);
        }
    }
    None
}

fn find_template_attrs<'a>(
    node: &'a UiTemplateNode,
    target_id: &str,
) -> Option<&'a HashMap<String, String>> {
    if node.id == target_id {
        return Some(&node.attrs);
    }
    for ch in &node.children {
        if let Some(m) = find_template_attrs(ch, target_id) {
            return Some(m);
        }
    }
    None
}

fn find_template_path_and_reveals<'a>(
    node: &'a UiTemplateNode,
    query: &str,
    chain: &mut Vec<RevealStep>,
    found: &mut Option<&'a UiTemplateNode>,
) -> bool {
    let matches_self = node.guide_id.as_deref() == Some(query)
        || node.id == query
        || node.guide_i18n_key.as_deref() == Some(query)
        || node.text_en.as_deref() == Some(query);

    let saved_len = chain.len();
    if let Some(ref rc) = node.reveal_chain {
        chain.extend(parse_reveal_chain_str(rc));
    }

    if matches_self {
        *found = Some(node);
        return true;
    }

    for ch in &node.children {
        if find_template_path_and_reveals(ch, query, chain, found) {
            return true;
        }
    }

    chain.truncate(saved_len);
    false
}

fn mat4_is_pure_translation(m: &Mat4) -> bool {
    let c = &m.cols;
    (c[0][0] - 1.0).abs() < 1e-4
        && c[0][1].abs() < 1e-4
        && c[0][2].abs() < 1e-4
        && c[0][3].abs() < 1e-4
        && c[1][0].abs() < 1e-4
        && (c[1][1] - 1.0).abs() < 1e-4
        && c[1][2].abs() < 1e-4
        && c[1][3].abs() < 1e-4
        && c[2][0].abs() < 1e-4
        && c[2][1].abs() < 1e-4
        && (c[2][2] - 1.0).abs() < 1e-4
        && c[2][3].abs() < 1e-4
        && (c[3][3] - 1.0).abs() < 1e-4
}

pub(crate) fn intersect_rects(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]).max(a[0].max(b[0])),
        a[3].min(b[3]).max(a[1].max(b[1])),
    ]
}

#[allow(clippy::too_many_arguments)]
fn fit_text_to_width_scaled(
    atlas: &MsdfGlyphAtlas,
    text: &str,
    compact_text: Option<&str>,
    base_font_size: f32,
    line_height: f32,
    font_family: rh_text::FontFamilyKind,
    font_weight: u16,
    letter_spacing: f32,
    max_width: f32,
    mode: UiTextFit,
    dpi_scale: f32,
) -> (String, f32, f32, Option<String>) {
    let measure = |s: &str, sz: f32| -> f32 {
        measure_rich_text_bounds_scaled(
            atlas,
            s,
            None,
            sz,
            line_height,
            font_family,
            font_weight,
            letter_spacing,
            dpi_scale,
        )
        .0
    };
    let mut cur_text = text.to_string();
    let mut cur_size = base_font_size;
    let mut cur_w = measure(&cur_text, cur_size);
    let mut fit_tag: Option<String> = None;

    if cur_w <= max_width + 1.0 || mode == UiTextFit::None {
        return (cur_text, cur_size, cur_w, fit_tag);
    }

    match mode {
        UiTextFit::CompactFallback => {
            if let Some(ct) = compact_text {
                if !ct.is_empty() && ct != cur_text {
                    cur_text = ct.to_string();
                    cur_w = measure(&cur_text, cur_size);
                    fit_tag = Some("compact-fallback".to_string());
                }
            }
            if cur_w > max_width + 1.0 {
                let min_sz = (base_font_size * 0.55).max(9.0);
                let ratio = (max_width / cur_w.max(1.0)) * 0.95;
                cur_size = (cur_size * ratio).clamp(min_sz, cur_size);
                cur_w = measure(&cur_text, cur_size);
                fit_tag = Some(match fit_tag {
                    Some(prev) => format!("{prev}+shrink"),
                    None => "shrink".to_string(),
                });
            }
        }
        UiTextFit::Shrink => {
            let min_sz = (base_font_size * 0.50).max(9.0);
            let ratio = (max_width / cur_w.max(1.0)) * 0.95;
            cur_size = (base_font_size * ratio).clamp(min_sz, base_font_size);
            cur_w = measure(&cur_text, cur_size);
            fit_tag = Some("shrink".to_string());
        }
        UiTextFit::Ellipsis => {
            let chars: Vec<char> = cur_text.chars().collect();
            let mut keep = chars.len();
            while keep > 1 {
                keep -= 1;
                let mut cand: String = chars[..keep].iter().collect();
                cand.push('…');
                let cw = measure(&cand, cur_size);
                if cw <= max_width + 1.0 || keep == 1 {
                    cur_text = cand;
                    cur_w = cw;
                    fit_tag = Some("ellipsis".to_string());
                    break;
                }
            }
        }
        UiTextFit::None => {}
    }

    (cur_text, cur_size, cur_w, fit_tag)
}

#[cfg(test)]
mod guide_tests;
