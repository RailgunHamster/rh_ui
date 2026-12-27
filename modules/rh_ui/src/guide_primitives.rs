//! Native AI Guide Engine Primitives inside `rh_ui` (`native-ai-guide-spec.md` §2).
//!
//! Provides:
//! - `InputOrigin::Human | Agent` dual-channel input isolation (`RL-G01`, zero OS cursor hijack)
//! - `GuideVirtualTarget` registry for self-drawn regions (Viewport3D entities & Gizmo, RhMotion Studio,
//!   Repro Studio passes/wipe handle, Curve Editor)
//! - `GuideSpotlightOverlay` & `GuideSpotlightGpuParams` (`ui_guide_spotlight.slang` non-rectangular cutout)
//! - `solve_tooltip_avoidance_rect` (automatic popup/menu avoidance for Dual-Kawase tooltip bubbles)
//! - `plan_reveal_chain` (cross-language `guide_id`, hidden Tab/Accordion & 10k `VirtualList` auto-reveal)
//! - `GuideEventRecord` live event queue (for native DevRpc & MCP SSE `< 50 ms` push).

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// Unified input origin tag carried by pointer, wheel, drag, text & keyboard events (`RL-G01`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum InputOrigin {
    #[default]
    Human,
    Agent,
    /// Dev-only synthetic pointer/keyboard channel for automated UI verification (`EditorUiParity`).
    /// Completely stripped when `feature = "dev-tools"` is disabled in Shipping builds.
    #[cfg(feature = "dev-tools")]
    TestHarness,
}

/// Virtual target registered per-frame or on-demand by any self-drawn surface (`RL-G04`):
/// Viewport3D entities & Gizmo axes, RhMotion Studio states/bones/anchors, Repro Studio Pass EIDs, Curve keys.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuideVirtualTarget {
    pub guide_id: String,
    pub surface_id: String,
    /// `"entity_3d" | "gizmo" | "curve_key" | "motion_bone" | "motion_state" | "repro_pass"`
    pub kind: String,
    pub label: String,
    /// `[x, y, w, h]` in screen pixels
    pub screen_rect: [f32; 4],
    /// Optional non-rectangular polygon contour in screen pixels (up to 16 vertices for `ui_guide_spotlight.slang`)
    #[serde(default)]
    pub contour_pts: Vec<[f32; 2]>,
    pub visible: bool,
    #[serde(default)]
    pub reveal_hint: Option<String>,
}

/// Numbered non-rectangular highlight box rendered by `guide.ui_highlight` without blocking user clicks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuideHighlightBox {
    pub guide_id: String,
    pub badge_num: u32,
    pub rect: [f32; 4],
    /// `0=round_rect, 1=chamfer_45, 2=ring, 3=polygon`
    pub shape_kind: u32,
    pub shape_param: f32,
    #[serde(default)]
    pub contour_pts: Vec<[f32; 2]>,
    pub label: String,
    pub accent_rgba: [f32; 4],
}

/// GPU Uniform payload for `ui_guide_spotlight.slang` (matches std140 layout exactly!).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, Serialize, Deserialize)]
pub struct GuideSpotlightGpuParams {
    /// `[viewport_w, viewport_h, time_s, dim_alpha]`
    pub viewport_time_dim: [f32; 4],
    /// `[x, y, w, h]` of spotlight cutout in screen pixels
    pub cutout_rect: [f32; 4],
    /// `[shape_kind (0=round,1=chamfer,2=ring,3=polygon), radius_or_chamfer_px, ring_inner_ratio, contour_count]`
    pub shape_ctrl: [f32; 4],
    /// RGBA glow border color (breathing SDF outline)
    pub pulse_color: [f32; 4],
    /// Up to 16 screen-pixel polygon vertices packed as `[x0, y0, x1, y1]` (8 x vec4 = 16 points)
    pub contour_packed: [[f32; 4]; 8],
}

impl Default for GuideSpotlightGpuParams {
    fn default() -> Self {
        Self {
            viewport_time_dim: [1600.0, 920.0, 0.0, 0.66],
            cutout_rect: [0.0; 4],
            shape_ctrl: [0.0, 10.0, 0.55, 0.0],
            pulse_color: [0.0, 0.94, 1.0, 1.0],
            contour_packed: [[0.0; 4]; 8],
        }
    }
}

/// Top-level `GuideOverlayLayer` state composited above every popup/menu in `rh_ui`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GuideSpotlightOverlay {
    pub active: bool,
    pub target_guide_id: String,
    pub dim_alpha: f32,
    pub cutout_rect: [f32; 4],
    /// `0=round_rect, 1=chamfer_45, 2=ring, 3=polygon`
    pub cutout_shape_kind: u32,
    pub cutout_radius_or_chamfer: f32,
    pub cutout_ring_inner: f32,
    pub cutout_contour: Vec<[f32; 2]>,
    pub pulse_color: [f32; 4],
    pub tooltip_title: String,
    pub tooltip_body: String,
    pub tooltip_rect: [f32; 4],
    pub tooltip_placement: String,
    pub step_index: usize,
    pub step_total: usize,
    pub clipboard_hint: Option<String>,
    pub deviation_banner: Option<String>,
    pub highlights: Vec<GuideHighlightBox>,
}

impl GuideSpotlightOverlay {
    pub fn to_gpu_params(
        &self,
        viewport_w: f32,
        viewport_h: f32,
        time_s: f32,
    ) -> GuideSpotlightGpuParams {
        let mut packed = [[0.0f32; 4]; 8];
        let count = self.cutout_contour.len().min(16);
        for i in 0..count {
            let slot = i / 2;
            let p = self.cutout_contour[i];
            if i % 2 == 0 {
                packed[slot][0] = p[0];
                packed[slot][1] = p[1];
            } else {
                packed[slot][2] = p[0];
                packed[slot][3] = p[1];
            }
        }
        let shape_kind = if self.cutout_shape_kind == 3 && count >= 3 {
            3.0
        } else {
            self.cutout_shape_kind as f32
        };
        GuideSpotlightGpuParams {
            viewport_time_dim: [
                viewport_w.max(1.0),
                viewport_h.max(1.0),
                time_s,
                self.dim_alpha.clamp(0.0, 0.92),
            ],
            cutout_rect: self.cutout_rect,
            shape_ctrl: [
                shape_kind,
                self.cutout_radius_or_chamfer.max(0.0),
                self.cutout_ring_inner.clamp(0.0, 0.98),
                count as f32,
            ],
            pulse_color: if self.pulse_color[3] > 0.01 {
                self.pulse_color
            } else {
                [0.0, 0.94, 1.0, 1.0]
            },
            contour_packed: packed,
        }
    }

    /// Exact CPU hit test matching `ui_guide_spotlight.slang` cutout geometry:
    /// returns `true` if `(px, py)` falls INSIDE the clickable pass-through target hole!
    pub fn point_inside_cutout(&self, px: f32, py: f32) -> bool {
        if !self.active {
            return false;
        }
        if self.cutout_shape_kind == 3 && self.cutout_contour.len() >= 3 {
            return guide_point_in_polygon(px, py, &self.cutout_contour);
        }
        let [x, y, w, h] = self.cutout_rect;
        if px < x || py < y || px > x + w || py > y + h {
            return false;
        }
        let lx = px - x;
        let ly = py - y;
        match self.cutout_shape_kind {
            1 => {
                // 45-degree chamfer octagon
                let c = self.cutout_radius_or_chamfer.min(w * 0.49).min(h * 0.49);
                (lx + ly) >= c
                    && ((w - lx) + ly) >= c
                    && (lx + (h - ly)) >= c
                    && ((w - lx) + (h - ly)) >= c
            }
            2 => {
                // Annular ring
                let cx = w * 0.5;
                let cy = h * 0.5;
                let r_out = cx.min(cy).max(1.0);
                let r_in = r_out * self.cutout_ring_inner.clamp(0.0, 0.98);
                let d = ((lx - cx).powi(2) + (ly - cy).powi(2)).sqrt();
                d >= r_in && d <= r_out
            }
            _ => true,
        }
    }

    pub fn point_inside_tooltip(&self, px: f32, py: f32) -> bool {
        if !self.active {
            return false;
        }
        let [x, y, w, h] = self.tooltip_rect;
        w > 1.0 && h > 1.0 && px >= x && py >= y && px <= x + w && py <= y + h
    }
}

/// Ray-casting even-odd point-in-polygon test (used for arbitrary non-rectangular spotlight holes).
pub fn guide_point_in_polygon(px: f32, py: f32, poly: &[[f32; 2]]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let [xi, yi] = poly[i];
        let [xj, yj] = poly[j];
        let intersect = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi).abs().max(1e-6) * (yj - yi).signum()) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Computes an optimal Dual-Kawase tooltip bubble rect `[x, y, w, h]` around `target_rect`,
/// automatically avoiding all visible popup/menu/dropdown rects (`avoid_rects`) and viewport borders!
pub fn solve_tooltip_avoidance_rect(
    target_rect: [f32; 4],
    bubble_w: f32,
    bubble_h: f32,
    viewport_w: f32,
    viewport_h: f32,
    avoid_rects: &[[f32; 4]],
) -> ([f32; 4], String) {
    solve_tooltip_avoidance_rect_scaled(
        target_rect,
        bubble_w,
        bubble_h,
        viewport_w,
        viewport_h,
        avoid_rects,
        1.0,
    )
}

/// DPI-aware variant of `solve_tooltip_avoidance_rect` that quantizes bubble bounds to physical pixels
/// and clamps strictly inside `[0, viewport_w] x [0, viewport_h]`.
pub fn solve_tooltip_avoidance_rect_scaled(
    target_rect: [f32; 4],
    bubble_w: f32,
    bubble_h: f32,
    viewport_w: f32,
    viewport_h: f32,
    avoid_rects: &[[f32; 4]],
    dpi_scale: f32,
) -> ([f32; 4], String) {
    let margin = 14.0f32;
    let gap = 16.0f32;
    let [tx, ty, tw, th] = target_rect;
    let tcx = tx + tw * 0.5;
    let tcy = ty + th * 0.5;

    let clamp_rect = |x: f32, y: f32| -> [f32; 4] {
        crate::style::clamp_and_snap_popup_rect(
            x, y, bubble_w, bubble_h, margin, margin, viewport_w, viewport_h, dpi_scale,
        )
    };

    let candidates: [(&str, [f32; 4]); 8] = [
        ("right", clamp_rect(tx + tw + gap, tcy - bubble_h * 0.5)),
        ("bottom", clamp_rect(tcx - bubble_w * 0.5, ty + th + gap)),
        (
            "left",
            clamp_rect(tx - bubble_w - gap, tcy - bubble_h * 0.5),
        ),
        ("top", clamp_rect(tcx - bubble_w * 0.5, ty - bubble_h - gap)),
        // Corner fallback candidates when a tall popup/menu sits directly next to target
        (
            "top_right",
            clamp_rect(viewport_w - bubble_w - margin, margin + 60.0),
        ),
        (
            "bottom_right",
            clamp_rect(
                viewport_w - bubble_w - margin,
                viewport_h - bubble_h - margin,
            ),
        ),
        ("top_left", clamp_rect(margin, margin + 60.0)),
        (
            "bottom_left",
            clamp_rect(margin, viewport_h - bubble_h - margin),
        ),
    ];

    let mut best_name = "right";
    let mut best_rect = candidates[0].1;
    let mut best_score = f32::INFINITY;

    for (idx, (name, rect)) in candidates.iter().enumerate() {
        let mut penalty = overlap_area(*rect, target_rect) * 10.0;
        for ar in avoid_rects {
            penalty += overlap_area(*rect, *ar) * 8.0;
        }
        // Slight preference for closer placements when both have zero overlap
        let rcx = rect[0] + rect[2] * 0.5;
        let rcy = rect[1] + rect[3] * 0.5;
        let dist = ((rcx - tcx).powi(2) + (rcy - tcy).powi(2)).sqrt();
        let score = penalty + dist * 0.01 + (idx as f32) * 0.5;
        if score < best_score {
            best_score = score;
            best_rect = *rect;
            best_name = name;
        }
    }
    (best_rect, best_name.to_string())
}

pub fn overlap_area(a: [f32; 4], b: [f32; 4]) -> f32 {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    (x1 - x0).max(0.0) * (y1 - y0).max(0.0)
}

/// One concrete reveal precondition step generated by `guide.reveal_plan` / `guide.ui_describe`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RevealStep {
    pub action: String, // "click" | "expand" | "scroll_to_row" | "switch_workspace"
    pub target_guide_id: String,
    #[serde(default)]
    pub row_index: Option<usize>,
    #[serde(default)]
    pub scroll_y: Option<f32>,
    pub reason: String,
}

/// Parses declarative `guide-reveal="click:tab_x -> click:grp_y"` syntax into ordered `RevealStep`s.
pub fn parse_reveal_chain_str(spec: &str) -> Vec<RevealStep> {
    let mut out = Vec::new();
    for raw in spec.split("->") {
        let part = raw.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((act, target)) = part.split_once(':') {
            out.push(RevealStep {
                action: act.trim().to_string(),
                target_guide_id: target.trim().to_string(),
                row_index: None,
                scroll_y: None,
                reason: "declarative guide-reveal precondition".into(),
            });
        } else {
            out.push(RevealStep {
                action: "click".into(),
                target_guide_id: part.to_string(),
                row_index: None,
                scroll_y: None,
                reason: "declarative guide-reveal precondition".into(),
            });
        }
    }
    out
}

/// Receipt emitted by `UniversalUiRuntime::dispatch_key_with_origin` (`RL-G01`: zero fake device IDs!).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeyDispatchReceipt {
    pub key_combo: String,
    pub origin: InputOrigin,
    pub cursor_moved: bool,
    pub focused_id: Option<String>,
    pub matched_command: Option<String>,
    pub accepted: bool,
}

/// Live engine event emitted into the DevRpc / MCP SSE bus (`< 50 ms` delivery).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuideEventRecord {
    pub seq: u64,
    pub topic: String,
    pub timestamp_ms: u64,
    pub payload: serde_json::Value,
}
