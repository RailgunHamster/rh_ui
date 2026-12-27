//! Noesis Studio-inspired Artboard Stage Canvas (`<UiStageCanvas>`) for RHEngine Universal UI.
//!
//! Renders 4 Z-ordered GPU layers directly into `UiRenderPacket` (zero intermediate RT bloat):
//! 1. Outer Void (`#16181B` + subtle 16px `#1B1E22` micro-grid)
//! 2. Artboard (drop shadow, fill, `1px #3A3F47` border, `Page` badge, adaptive pixel grid, 5% safe area)
//! 3. Artboard-clipped Widgets (`bg`, `border`, `radius`, `opacity`/`dimmed`, kind-specific visuals, MSDF text, badges, `RT` chip, inline text edit)
//! 4. Razor-sharp Adorners (drop target, hover highlight, margin/padding bands, white selection border + 8 `6x6px` white handles, smart guides, Alt-measures, marquee/draw/drag-ghost, and Full-Stage context mode frame)

use crate::compositor::{
    UiPassCommand, UiRenderPacket, UiSdfInstance, UniversalUiRuntime, intersect_rects,
};
use crate::editor_widgets::{parse_color_or_default, push_aa_ring, push_aa_segment};
use crate::rhmotion::UiVectorBatch;
use crate::style::{UiBlendMode, UiStencilState};
use crate::text_atlas::measure_rich_text_bounds_scaled;
use serde::{Deserialize, Serialize};

fn default_one() -> f32 {
    1.0
}

fn default_art_w() -> f32 {
    1280.0
}

fn default_art_h() -> f32 {
    720.0
}

fn default_art_bg() -> String {
    "#2A2D32".to_string()
}

fn default_page_label() -> String {
    "Page".to_string()
}

fn default_grid_step() -> f32 {
    16.0
}

fn default_font_size() -> f32 {
    13.0
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct StageSceneJson {
    pub pan_x: f32,
    pub pan_y: f32,
    #[serde(default = "default_one")]
    pub zoom: f32,
    #[serde(default = "default_art_w")]
    pub art_w: f32,
    #[serde(default = "default_art_h")]
    pub art_h: f32,
    #[serde(default = "default_art_bg")]
    pub art_bg: String,
    #[serde(default = "default_page_label")]
    pub page_label: String,
    pub show_grid: bool,
    #[serde(default = "default_grid_step")]
    pub grid_step: f32,
    pub show_margin_guides: bool,
    pub show_safe_area: bool,
    pub show_retainer: bool,
    pub preview_mode: bool,
    pub recording_mode: bool,
    pub style_edit_mode: bool,
    pub adorner_only: bool,
    pub hovered_id: Option<String>,
    pub drop_target_id: Option<String>,
    pub inline_edit_id: Option<String>,
    pub inline_edit_text: Option<String>,
    pub selected_ids: Vec<String>,
    pub widgets: Vec<StageWidgetJson>,
    pub smart_x: Option<f32>,
    pub smart_y: Option<f32>,
    /// Artboard-space `[x, y, w, h]`
    pub marquee: Option<[f32; 4]>,
    /// Artboard-space `[x, y, w, h]`
    pub draw_rect: Option<[f32; 4]>,
    /// Artboard-space `[x, y, w, h]`
    pub drag_ghost: Option<[f32; 4]>,
    pub measures: Vec<StageMeasureJson>,
}

impl Default for StageSceneJson {
    fn default() -> Self {
        Self {
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
            art_w: 1280.0,
            art_h: 720.0,
            art_bg: default_art_bg(),
            page_label: default_page_label(),
            show_grid: false,
            grid_step: 16.0,
            show_margin_guides: false,
            show_safe_area: false,
            show_retainer: false,
            preview_mode: false,
            recording_mode: false,
            style_edit_mode: false,
            adorner_only: false,
            hovered_id: None,
            drop_target_id: None,
            inline_edit_id: None,
            inline_edit_text: None,
            selected_ids: Vec::new(),
            widgets: Vec::new(),
            smart_x: None,
            smart_y: None,
            marquee: None,
            draw_rect: None,
            drag_ghost: None,
            measures: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct StageWidgetJson {
    pub id: String,
    pub kind: String,
    pub type_label: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub bg: String,
    pub border_col: String,
    pub border_w: f32,
    pub radius: f32,
    #[serde(default = "default_one")]
    pub opacity: f32,
    pub text: String,
    pub text_col: String,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    pub badge: String,
    pub retainer: bool,
    pub progress: f32,
    pub toggled: bool,
    /// `[top, right, bottom, left]`
    pub pad: [f32; 4],
    /// `[top, right, bottom, left]`
    pub margin: [f32; 4],
    #[serde(default = "default_true")]
    pub visible: bool,
    pub dimmed: bool,
}

impl Default for StageWidgetJson {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: String::new(),
            type_label: String::new(),
            name: String::new(),
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            bg: String::new(),
            border_col: String::new(),
            border_w: 0.0,
            radius: 0.0,
            opacity: 1.0,
            text: String::new(),
            text_col: String::new(),
            font_size: 13.0,
            badge: String::new(),
            retainer: false,
            progress: 0.0,
            toggled: false,
            pad: [0.0; 4],
            margin: [0.0; 4],
            visible: true,
            dimmed: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StageMeasureJson {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub label: String,
}

#[inline]
fn commit_vector_batch(
    packet: &mut UiRenderPacket,
    v_base: u32,
    clip_rect: [f32; 4],
    transform: [[f32; 4]; 4],
    stencil: UiStencilState,
) {
    let v_cnt = packet.vector_vertices.len() as u32 - v_base;
    if v_cnt > 0 {
        let batch_index = packet.vector_batches.len() as u32;
        packet.vector_batches.push(UiVectorBatch {
            first_vertex: v_base,
            vertex_count: v_cnt,
            clip_rect,
            material_name: None,
            material_params: [0.0; 8],
            blend_additive: false,
            transform,
        });
        packet.commands.push(UiPassCommand::DrawVectorBatch {
            batch_index,
            stencil,
        });
    }
}

#[inline]
fn push_sdf(packet: &mut UiRenderPacket, instance: UiSdfInstance, stencil: UiStencilState) {
    let first = packet.sdf_instances.len() as u32;
    packet.sdf_instances.push(instance);
    match packet.commands.last_mut() {
        Some(UiPassCommand::DrawSdfRange {
            count,
            blend_mode,
            stencil: prev_st,
            ..
        }) if *blend_mode == UiBlendMode::Normal && *prev_st == stencil => {
            *count += 1;
        }
        _ => packet.commands.push(UiPassCommand::DrawSdfRange {
            first,
            count: 1,
            blend_mode: UiBlendMode::Normal,
            stencil,
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn make_sdf(
    rect: [f32; 4],
    radii: [f32; 4],
    fill: [f32; 4],
    border_color: [f32; 4],
    border_w: f32,
    opacity: f32,
    clip_rect: [f32; 4],
    transform: [[f32; 4]; 4],
) -> UiSdfInstance {
    UiSdfInstance {
        rect,
        radii,
        color0: fill,
        color1: fill,
        border_color,
        shadow_color: [0.0; 4],
        shape_params: [border_w, 0.0, 0.0, 0.0],
        shadow_grad: [0.0; 4],
        extra_fx: [0.0; 4],
        mat_ctrl: [0.0; 4],
        comp_ctrl: [0.0, opacity, 0.0, 0.0],
        clip_rect,
        transform,
        color2: [0.0; 4],
        border_color1: [0.0; 4],
        optical_fx: [0.0, 1.0, 0.0, 0.0],
    }
}

#[inline]
fn art_to_screen_rect(r: [f32; 4], ax: f32, ay: f32, zoom: f32) -> [f32; 4] {
    let x0 = r[0].min(r[0] + r[2]);
    let y0 = r[1].min(r[1] + r[3]);
    let w = r[2].abs();
    let h = r[3].abs();
    [ax + x0 * zoom, ay + y0 * zoom, w * zoom, h * zoom]
}

#[inline]
fn widget_screen_rect(w: &StageWidgetJson, ax: f32, ay: f32, zoom: f32) -> [f32; 4] {
    [
        ax + w.x * zoom,
        ay + w.y * zoom,
        (w.w * zoom).max(4.0),
        (w.h * zoom).max(4.0),
    ]
}

#[inline]
fn rect_has_area(r: [f32; 4]) -> bool {
    r[2] > r[0] && r[3] > r[1]
}

#[allow(clippy::too_many_arguments)]
pub fn emit_stage_canvas_scene(
    rt: &mut UniversalUiRuntime,
    _node_id: &str,
    source_key: &str,
    rect: [f32; 4],
    parent_clip: [f32; 4],
    world_cols: [[f32; 4]; 4],
    stencil: UiStencilState,
    packet: &mut UiRenderPacket,
) {
    let viewport_clip = intersect_rects(
        parent_clip,
        [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]],
    );
    if !rect_has_area(viewport_clip) {
        return;
    }

    let scene: StageSceneJson = rt
        .view_model
        .strings
        .get(source_key)
        .and_then(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                serde_json::from_str::<StageSceneJson>(trimmed).ok()
            }
        })
        .unwrap_or_default();

    let zoom = if scene.zoom.is_finite() && scene.zoom > 0.01 {
        scene.zoom
    } else {
        1.0
    };
    let art_w = if scene.art_w.is_finite() && scene.art_w > 1.0 {
        scene.art_w
    } else {
        1280.0
    };
    let art_h = if scene.art_h.is_finite() && scene.art_h > 1.0 {
        scene.art_h
    } else {
        720.0
    };
    let base_grid_step = if scene.grid_step.is_finite() && scene.grid_step > 0.1 {
        scene.grid_step
    } else {
        16.0
    };
    let pan_x = if scene.pan_x.is_finite() {
        scene.pan_x
    } else {
        0.0
    };
    let pan_y = if scene.pan_y.is_finite() {
        scene.pan_y
    } else {
        0.0
    };

    // =========================================================================
    // LAYER 1: Outer Void (#16181B + subtle micro-grid) — skipped in adorner_only mode
    // =========================================================================
    if !scene.adorner_only {
        let col_void = parse_color_or_default("#16181B", [0.086, 0.094, 0.106, 1.0]);
        UniversalUiRuntime::push_solid_sdf_quad(
            packet,
            rect,
            [0.0; 4],
            col_void,
            viewport_clip,
            world_cols,
            stencil,
        );

        let void_grid_col = parse_color_or_default("#1B1E22", [0.106, 0.118, 0.133, 1.0]);
        let v_base_void = packet.vector_vertices.len() as u32;
        let void_step = 24.0f32;
        let vx0 = rect[0];
        let vy0 = rect[1];
        let vx1 = rect[0] + rect[2];
        let vy1 = rect[1] + rect[3];
        let mut gx = (vx0 / void_step).ceil() * void_step;
        let mut guard = 0u32;
        while gx < vx1 && guard < 512 {
            push_aa_segment(
                &mut packet.vector_vertices,
                [gx, vy0],
                [gx, vy1],
                0.4,
                0.4,
                void_grid_col,
                0.0,
            );
            gx += void_step;
            guard += 1;
        }
        let mut gy = (vy0 / void_step).ceil() * void_step;
        guard = 0;
        while gy < vy1 && guard < 512 {
            push_aa_segment(
                &mut packet.vector_vertices,
                [vx0, gy],
                [vx1, gy],
                0.4,
                0.4,
                void_grid_col,
                0.0,
            );
            gy += void_step;
            guard += 1;
        }
        commit_vector_batch(packet, v_base_void, viewport_clip, world_cols, stencil);
    }

    // =========================================================================
    // LAYER 2: Artboard + Page badge + Pixel Grid underneath widgets + Safe Area
    // =========================================================================
    let ax = rect[0] + pan_x;
    let ay = rect[1] + pan_y;
    let aw = art_w * zoom;
    let ah = art_h * zoom;

    let art_fill = if scene.adorner_only {
        [0.0; 4]
    } else {
        parse_color_or_default(&scene.art_bg, [0.165, 0.176, 0.196, 1.0])
    };
    let art_border = parse_color_or_default("#3A3F47", [0.227, 0.247, 0.278, 1.0]);
    let mut art_sdf = make_sdf(
        [ax, ay, aw, ah],
        [0.0; 4],
        art_fill,
        art_border,
        1.0,
        1.0,
        viewport_clip,
        world_cols,
    );
    if !scene.adorner_only {
        art_sdf.shadow_color = [0.0, 0.0, 0.0, 0.45];
        art_sdf.shadow_grad = [0.0, 0.0, 4.0, 16.0];
    }
    push_sdf(packet, art_sdf, stencil);

    // Small #353A40 Page label pill directly above [ax, ay]
    let page_label = if scene.page_label.trim().is_empty() {
        "Page"
    } else {
        scene.page_label.trim()
    };
    let pill_w = (page_label.chars().count() as f32 * 6.0 + 16.0).max(44.0);
    let pill_rect = [ax, ay - 18.0, pill_w, 16.0];
    let pill_bg = parse_color_or_default("#353A40", [0.208, 0.227, 0.251, 1.0]);
    let pill_txt_col = parse_color_or_default("#D0D4DC", [0.816, 0.831, 0.863, 1.0]);
    UniversalUiRuntime::push_solid_sdf_quad(
        packet,
        pill_rect,
        [3.0; 4],
        pill_bg,
        viewport_clip,
        world_cols,
        stencil,
    );
    rt.emit_overlay_msdf_text(
        packet,
        page_label,
        pill_rect[0] + 6.0,
        pill_rect[1] + 2.0,
        pill_w - 8.0,
        pill_txt_col,
        9.5,
        false,
        viewport_clip,
    );

    let art_clip = intersect_rects(viewport_clip, [ax, ay, ax + aw, ay + ah]);

    // Pixel Grid inside [ax, ay, aw, ah] UNDERNEATH widgets
    if scene.show_grid && rect_has_area(art_clip) {
        let mut mult = 1.0f32;
        while base_grid_step * mult * zoom < 6.0 && mult < 1024.0 {
            mult *= 2.0;
        }
        let step_art = base_grid_step * mult;
        let step_px = step_art * zoom;
        if step_px >= 1.0 {
            let minor_col = [1.0, 1.0, 1.0, 12.0 / 255.0]; // #FFFFFF0C
            let major_col = [1.0, 1.0, 1.0, 24.0 / 255.0]; // #FFFFFF18
            let v_base_grid = packet.vector_vertices.len() as u32;

            let i_start = (((art_clip[0] - ax) / step_px).floor().max(1.0)) as i64;
            let i_end = (((art_clip[2] - ax) / step_px).ceil().min(art_w / step_art)) as i64;
            for i in i_start..=i_end.min(i_start + 1024) {
                let gx = ax + i as f32 * step_px;
                if gx > art_clip[0] && gx < art_clip[2] {
                    let col = if i % 5 == 0 { major_col } else { minor_col };
                    push_aa_segment(
                        &mut packet.vector_vertices,
                        [gx, art_clip[1]],
                        [gx, art_clip[3]],
                        0.5,
                        0.4,
                        col,
                        0.0,
                    );
                }
            }

            let j_start = (((art_clip[1] - ay) / step_px).floor().max(1.0)) as i64;
            let j_end = (((art_clip[3] - ay) / step_px).ceil().min(art_h / step_art)) as i64;
            for j in j_start..=j_end.min(j_start + 1024) {
                let gy = ay + j as f32 * step_px;
                if gy > art_clip[1] && gy < art_clip[3] {
                    let col = if j % 5 == 0 { major_col } else { minor_col };
                    push_aa_segment(
                        &mut packet.vector_vertices,
                        [art_clip[0], gy],
                        [art_clip[2], gy],
                        0.5,
                        0.4,
                        col,
                        0.0,
                    );
                }
            }

            commit_vector_batch(packet, v_base_grid, art_clip, world_cols, stencil);
        }
    }

    // Safe Area (5% inset 1px #1890E844 border quad)
    if scene.show_safe_area && rect_has_area(art_clip) {
        let inset_x = aw * 0.05;
        let inset_y = ah * 0.05;
        let safe_rect = [
            ax + inset_x,
            ay + inset_y,
            (aw - inset_x * 2.0).max(2.0),
            (ah - inset_y * 2.0).max(2.0),
        ];
        let safe_col = parse_color_or_default("#1890E844", [0.094, 0.565, 0.910, 0.267]);
        push_sdf(
            packet,
            make_sdf(
                safe_rect, [0.0; 4], [0.0; 4], safe_col, 1.0, 1.0, art_clip, world_cols,
            ),
            stencil,
        );
    }

    // =========================================================================
    // LAYER 3: Widgets clipped to art_clip (skipped in adorner_only mode where real rh_ui nodes render underneath)
    // =========================================================================
    let accent_blue = [0.094, 0.565, 0.910, 1.0]; // #1890E8
    if !scene.adorner_only && rect_has_area(art_clip) {
        for w in &scene.widgets {
            if !w.visible {
                continue;
            }
            let wrect = widget_screen_rect(w, ax, ay, zoom);
            let [wx, wy, ww, wh] = wrect;
            if wx + ww < art_clip[0]
                || wx > art_clip[2]
                || wy + wh < art_clip[1]
                || wy > art_clip[3]
            {
                continue;
            }
            let eff_opacity = w.opacity.clamp(0.0, 1.0) * if w.dimmed { 0.35 } else { 1.0 };
            if eff_opacity <= 0.001 {
                continue;
            }

            let bg_col = parse_color_or_default(&w.bg, [0.0; 4]);
            let border_col = parse_color_or_default(&w.border_col, [0.0; 4]);
            let rad = (w.radius * zoom).max(0.0).min(ww * 0.5).min(wh * 0.5);
            let bw = if w.border_w > 0.0 {
                (w.border_w * zoom).max(0.75)
            } else {
                0.0
            };

            if bg_col[3] > 0.001 || bw > 0.0 {
                push_sdf(
                    packet,
                    make_sdf(
                        wrect,
                        [rad; 4],
                        bg_col,
                        border_col,
                        bw,
                        eff_opacity,
                        art_clip,
                        world_cols,
                    ),
                    stencil,
                );
            }

            // Retainer faint green tint (#22C55E14)
            if scene.show_retainer && w.retainer {
                let ret_tint = parse_color_or_default("#22C55E14", [0.133, 0.773, 0.369, 0.078]);
                push_sdf(
                    packet,
                    make_sdf(
                        wrect,
                        [rad; 4],
                        ret_tint,
                        [0.0; 4],
                        0.0,
                        eff_opacity,
                        art_clip,
                        world_cols,
                    ),
                    stencil,
                );
            }

            // Kind-specific visuals
            let kind_low = w.kind.to_ascii_lowercase();
            let prog = w.progress.clamp(0.0, 1.0);
            match kind_low.as_str() {
                "progressbar" | "slider" => {
                    let is_slider = kind_low == "slider";
                    let track_h = (wh * 0.28).clamp(4.0, 8.0);
                    let knob_d = (wh * 0.58).clamp(8.0, 14.0);
                    let pad_x = if is_slider {
                        knob_d * 0.5
                    } else {
                        (4.0 * zoom).min(ww * 0.15)
                    };
                    let track_w = (ww - pad_x * 2.0).max(4.0);
                    let track_x = wx + pad_x;
                    let track_y = wy + (wh - track_h) * 0.5;
                    let track_bg = [0.09, 0.11, 0.14, 0.95 * eff_opacity];
                    let fill_col = [accent_blue[0], accent_blue[1], accent_blue[2], eff_opacity];
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        [track_x, track_y, track_w, track_h],
                        [track_h * 0.5; 4],
                        track_bg,
                        art_clip,
                        world_cols,
                        stencil,
                    );
                    if prog > 0.001 {
                        UniversalUiRuntime::push_solid_sdf_quad(
                            packet,
                            [track_x, track_y, (track_w * prog).max(2.0), track_h],
                            [track_h * 0.5; 4],
                            fill_col,
                            art_clip,
                            world_cols,
                            stencil,
                        );
                    }
                    if is_slider {
                        let kx = track_x + track_w * prog - knob_d * 0.5;
                        let ky = wy + (wh - knob_d) * 0.5;
                        push_sdf(
                            packet,
                            make_sdf(
                                [kx, ky, knob_d, knob_d],
                                [knob_d * 0.5; 4],
                                [1.0, 1.0, 1.0, eff_opacity],
                                fill_col,
                                1.2,
                                1.0,
                                art_clip,
                                world_cols,
                            ),
                            stencil,
                        );
                    }
                }
                "progressring" => {
                    let dim = ww.min(wh);
                    let radius = (dim * 0.38).max(4.0);
                    let thickness = (dim * 0.12).clamp(2.0, 6.0);
                    let cx = wx + ww * 0.5;
                    let cy = wy + wh * 0.5;
                    let v_base_ring = packet.vector_vertices.len() as u32;
                    push_aa_ring(
                        &mut packet.vector_vertices,
                        [cx, cy],
                        radius,
                        thickness,
                        [0.22, 0.25, 0.30, 0.85 * eff_opacity],
                        0.0,
                    );
                    if prog > 0.005 {
                        let segs = 24usize;
                        let arc_segs = ((segs as f32) * prog).ceil().max(1.0) as usize;
                        let start_a = -std::f32::consts::FRAC_PI_2;
                        let total_a = prog * std::f32::consts::TAU;
                        let fill_col =
                            [accent_blue[0], accent_blue[1], accent_blue[2], eff_opacity];
                        for s in 0..arc_segs {
                            let a0 = start_a + (s as f32 / arc_segs as f32) * total_a;
                            let a1 = start_a + ((s + 1) as f32 / arc_segs as f32) * total_a;
                            let p0 = [cx + a0.cos() * radius, cy + a0.sin() * radius];
                            let p1 = [cx + a1.cos() * radius, cy + a1.sin() * radius];
                            push_aa_segment(
                                &mut packet.vector_vertices,
                                p0,
                                p1,
                                (thickness * 0.5).max(0.8),
                                0.8,
                                fill_col,
                                0.0,
                            );
                        }
                    }
                    commit_vector_batch(packet, v_base_ring, art_clip, world_cols, stencil);
                }
                "toggleswitch" | "toggle" => {
                    let pill_h = (16.0 * zoom).clamp(10.0, (wh - 2.0).max(10.0));
                    let pill_w = (32.0 * zoom).clamp(18.0, (ww - 2.0).max(18.0));
                    let px = wx + (ww - pill_w).max(0.0) * 0.5;
                    let py = wy + (wh - pill_h).max(0.0) * 0.5;
                    let track_col = if w.toggled {
                        [accent_blue[0], accent_blue[1], accent_blue[2], eff_opacity]
                    } else {
                        let c = parse_color_or_default("#3A3D46", [0.227, 0.239, 0.275, 1.0]);
                        [c[0], c[1], c[2], c[3] * eff_opacity]
                    };
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        [px, py, pill_w, pill_h],
                        [pill_h * 0.5; 4],
                        track_col,
                        art_clip,
                        world_cols,
                        stencil,
                    );
                    let knob_d = (pill_h - 4.0).max(6.0);
                    let kx = if w.toggled {
                        px + pill_w - knob_d - 2.0
                    } else {
                        px + 2.0
                    };
                    let ky = py + (pill_h - knob_d) * 0.5;
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        [kx, ky, knob_d, knob_d],
                        [knob_d * 0.5; 4],
                        [1.0, 1.0, 1.0, eff_opacity],
                        art_clip,
                        world_cols,
                        stencil,
                    );
                }
                "textinput" | "input" | "searchbox" | "richtexteditor" => {
                    let inner_col = parse_color_or_default("#141618", [0.078, 0.086, 0.094, 1.0]);
                    let inner_b = parse_color_or_default("#454A54", [0.271, 0.290, 0.329, 1.0]);
                    let inset = 2.0f32.min(ww * 0.1).min(wh * 0.1);
                    let inner_r = [
                        wx + inset,
                        wy + inset,
                        (ww - inset * 2.0).max(2.0),
                        (wh - inset * 2.0).max(2.0),
                    ];
                    push_sdf(
                        packet,
                        make_sdf(
                            inner_r,
                            [(rad - 1.0).max(2.0); 4],
                            inner_col,
                            inner_b,
                            1.0,
                            eff_opacity,
                            art_clip,
                            world_cols,
                        ),
                        stencil,
                    );
                }
                "virtuallist" => {
                    let row_h = (20.0 * zoom).clamp(8.0, 28.0);
                    let mut ry = wy + 2.0;
                    let mut row_idx = 0u32;
                    while ry + 2.0 < wy + wh - 2.0 && row_idx < 64 {
                        if row_idx % 2 == 1 {
                            let h_draw = row_h.min((wy + wh - 2.0) - ry);
                            UniversalUiRuntime::push_solid_sdf_quad(
                                packet,
                                [wx + 2.0, ry, (ww - 4.0).max(2.0), h_draw],
                                [0.0; 4],
                                [1.0, 1.0, 1.0, 0.035 * eff_opacity],
                                art_clip,
                                world_cols,
                                stencil,
                            );
                        }
                        ry += row_h;
                        row_idx += 1;
                    }
                }
                _ => {}
            }

            let is_inline_editing = scene.inline_edit_id.as_deref() == Some(w.id.as_str());
            let is_container_kind = w.kind.eq_ignore_ascii_case("panel")
                || w.kind.eq_ignore_ascii_case("border")
                || w.kind.eq_ignore_ascii_case("scrollpanel")
                || w.kind.eq_ignore_ascii_case("stackpanel")
                || w.kind.eq_ignore_ascii_case("grid");
            let fs = if is_container_kind {
                (w.font_size * zoom * 0.85).clamp(8.0, 14.0)
            } else {
                (w.font_size * zoom).clamp(8.0, 36.0)
            };
            let tx = wx + (w.pad[3] * zoom).max(6.0);
            let ty = if is_container_kind {
                wy + (w.pad[0] * zoom * 0.35).clamp(3.0, 8.0)
            } else {
                wy + ((wh - fs * 1.25) * 0.5).max((w.pad[0] * zoom).max(2.0))
            };
            let max_tw = (ww - (w.pad[1] + w.pad[3]) * zoom - 10.0).max(16.0);

            if is_inline_editing {
                let edit_txt = scene.inline_edit_text.as_deref().unwrap_or(&w.text);
                let box_col = parse_color_or_default("#141618", [0.078, 0.086, 0.094, 1.0]);
                push_sdf(
                    packet,
                    make_sdf(
                        [wx + 1.0, wy + 1.0, (ww - 2.0).max(4.0), (wh - 2.0).max(4.0)],
                        [2.0; 4],
                        box_col,
                        accent_blue,
                        1.5,
                        1.0,
                        art_clip,
                        world_cols,
                    ),
                    stencil,
                );
                if !edit_txt.is_empty() {
                    rt.emit_overlay_msdf_text(
                        packet,
                        edit_txt,
                        tx,
                        ty,
                        max_tw,
                        [1.0, 1.0, 1.0, 1.0],
                        fs,
                        false,
                        art_clip,
                    );
                }
                let (tw, _) = if edit_txt.is_empty() {
                    (0.0, fs)
                } else {
                    measure_rich_text_bounds_scaled(
                        &rt.atlas,
                        edit_txt,
                        Some(max_tw.max(24.0)),
                        fs,
                        1.28,
                        rh_text::FontFamilyKind::Ui,
                        400,
                        0.0,
                        rt.dpi_scale,
                    )
                };
                let caret_x = (tx + tw + 1.0).min(wx + ww - 4.0);
                let caret_h = (fs * 1.25).min((wh - 6.0).max(8.0));
                let caret_y = wy + (wh - caret_h) * 0.5;
                UniversalUiRuntime::push_solid_sdf_quad(
                    packet,
                    [caret_x, caret_y, 1.5, caret_h],
                    [0.0; 4],
                    [1.0, 1.0, 1.0, 1.0],
                    art_clip,
                    world_cols,
                    stencil,
                );
            } else if !w.text.is_empty() {
                let mut tcol = parse_color_or_default(&w.text_col, [0.91, 0.93, 0.96, 1.0]);
                tcol[3] *= eff_opacity;
                let (draw_tx, draw_ty, draw_max_tw) = if w.kind.eq_ignore_ascii_case("progressring")
                {
                    let ring_max = (ww - 8.0).max(16.0);
                    let (tw, _) = measure_rich_text_bounds_scaled(
                        &rt.atlas,
                        &w.text,
                        Some(ring_max),
                        fs,
                        1.28,
                        rh_text::FontFamilyKind::Ui,
                        400,
                        0.0,
                        rt.dpi_scale,
                    );
                    let cx = wx + ((ww - tw) * 0.5).max(4.0);
                    let cy = wy + ((wh - fs * 1.25) * 0.5).max(2.0);
                    (cx, cy, ring_max)
                } else {
                    (tx, ty, max_tw)
                };
                if is_container_kind {
                    tcol[3] *= 0.65;
                }
                rt.emit_overlay_msdf_text(
                    packet,
                    &w.text,
                    draw_tx,
                    draw_ty,
                    draw_max_tw,
                    tcol,
                    fs,
                    false,
                    art_clip,
                );
            }

            // Optional badge chip (#0F172A fill + #93C5FD text) & Retainer RT chip
            let mut chip_right_x = wx + ww - 4.0;
            if scene.show_retainer && w.retainer && ww > 28.0 {
                let rt_w = 22.0f32;
                let rt_h = 13.0f32;
                let rt_rect = [chip_right_x - rt_w, wy + 3.0, rt_w, rt_h];
                let rt_bg = parse_color_or_default("#14532D", [0.078, 0.325, 0.176, 0.95]);
                let rt_border = parse_color_or_default("#22C55E", [0.133, 0.773, 0.369, 1.0]);
                let rt_txt = parse_color_or_default("#86EFAC", [0.525, 0.937, 0.675, 1.0]);
                push_sdf(
                    packet,
                    make_sdf(
                        rt_rect,
                        [3.0; 4],
                        rt_bg,
                        rt_border,
                        1.0,
                        eff_opacity,
                        art_clip,
                        world_cols,
                    ),
                    stencil,
                );
                rt.emit_overlay_msdf_text(
                    packet,
                    "RT",
                    rt_rect[0] + 4.0,
                    rt_rect[1] + 1.5,
                    rt_w - 4.0,
                    [rt_txt[0], rt_txt[1], rt_txt[2], rt_txt[3] * eff_opacity],
                    8.5,
                    true,
                    art_clip,
                );
                chip_right_x -= rt_w + 3.0;
            }
            if !w.badge.is_empty() && ww > 36.0 && !w.kind.eq_ignore_ascii_case("progressring") {
                let chip_w = (w.badge.chars().count() as f32 * 5.6 + 10.0)
                    .max(20.0)
                    .min((chip_right_x - wx - 4.0).max(20.0));
                let chip_h = 14.0f32;
                let chip_rect = [chip_right_x - chip_w, wy + 3.0, chip_w, chip_h];
                let chip_bg = parse_color_or_default("#0F172A", [0.059, 0.090, 0.165, 0.95]);
                let chip_txt = parse_color_or_default("#93C5FD", [0.576, 0.773, 0.992, 1.0]);
                UniversalUiRuntime::push_solid_sdf_quad(
                    packet,
                    chip_rect,
                    [3.0; 4],
                    [chip_bg[0], chip_bg[1], chip_bg[2], chip_bg[3] * eff_opacity],
                    art_clip,
                    world_cols,
                    stencil,
                );
                rt.emit_overlay_msdf_text(
                    packet,
                    &w.badge,
                    chip_rect[0] + 4.0,
                    chip_rect[1] + 2.0,
                    chip_w - 6.0,
                    [
                        chip_txt[0],
                        chip_txt[1],
                        chip_txt[2],
                        chip_txt[3] * eff_opacity,
                    ],
                    8.5,
                    false,
                    art_clip,
                );
            }
        }
    }

    // =========================================================================
    // LAYER 4: Razor-Sharp Noesis Studio Adorners (ZERO blurry halos!)
    // =========================================================================
    // 4a. Drop Target Highlight
    if let Some(ref drop_id) = scene.drop_target_id {
        if let Some(dw) = scene.widgets.iter().find(|w| w.visible && &w.id == drop_id) {
            let dr = widget_screen_rect(dw, ax, ay, zoom);
            push_sdf(
                packet,
                make_sdf(
                    dr,
                    [0.0; 4],
                    [0.094, 0.565, 0.910, 0.10],
                    accent_blue,
                    2.0,
                    1.0,
                    viewport_clip,
                    world_cols,
                ),
                stencil,
            );
            let target_name = if dw.name.is_empty() { &dw.id } else { &dw.name };
            let drop_lbl = format!("Drop in {target_name}");
            let pw = (drop_lbl.chars().count() as f32 * 5.8 + 12.0).max(60.0);
            let py = (dr[1] - 17.0).max(rect[1] + 2.0);
            let prect = [dr[0], py, pw, 16.0];
            UniversalUiRuntime::push_solid_sdf_quad(
                packet,
                prect,
                [3.0; 4],
                accent_blue,
                viewport_clip,
                world_cols,
                stencil,
            );
            rt.emit_overlay_msdf_text(
                packet,
                &drop_lbl,
                prect[0] + 5.0,
                prect[1] + 2.0,
                pw - 8.0,
                [1.0; 4],
                9.5,
                true,
                viewport_clip,
            );
        }
    }

    // 4b. Hover Highlight (!preview_mode, hovered & not selected)
    if !scene.preview_mode {
        if let Some(ref hid) = scene.hovered_id {
            if !scene.selected_ids.iter().any(|sid| sid == hid) {
                if let Some(hw) = scene.widgets.iter().find(|w| w.visible && &w.id == hid) {
                    let hr = widget_screen_rect(hw, ax, ay, zoom);
                    push_sdf(
                        packet,
                        make_sdf(
                            hr,
                            [0.0; 4],
                            [0.0; 4],
                            accent_blue,
                            1.0,
                            1.0,
                            viewport_clip,
                            world_cols,
                        ),
                        stencil,
                    );
                    let lbl = if hw.type_label.is_empty() {
                        if hw.kind.is_empty() {
                            "Element"
                        } else {
                            &hw.kind
                        }
                    } else {
                        &hw.type_label
                    };
                    let pw = (lbl.chars().count() as f32 * 5.8 + 12.0).max(40.0);
                    let py = (hr[1] - 17.0).max(rect[1] + 2.0);
                    let prect = [hr[0], py, pw, 16.0];
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        prect,
                        [3.0; 4],
                        accent_blue,
                        viewport_clip,
                        world_cols,
                        stencil,
                    );
                    rt.emit_overlay_msdf_text(
                        packet,
                        lbl,
                        prect[0] + 5.0,
                        prect[1] + 2.0,
                        pw - 8.0,
                        [1.0; 4],
                        9.5,
                        false,
                        viewport_clip,
                    );
                }
            }
        }
    }

    // 4c. Margin/Padding Adorners + Selection Adorners (!preview_mode)
    if !scene.preview_mode {
        let margin_col = [0.97, 0.45, 0.08, 0.22];
        let pad_col = [0.13, 0.77, 0.37, 0.22];
        let primary_sel = scene.selected_ids.first().map(String::as_str);

        for sid in &scene.selected_ids {
            let Some(sw) = scene.widgets.iter().find(|w| w.visible && &w.id == sid) else {
                continue;
            };
            let sr = widget_screen_rect(sw, ax, ay, zoom);
            let [wx, wy, ww, wh] = sr;

            if scene.show_margin_guides {
                let mt = (sw.margin[0] * zoom).max(0.0);
                let mr = (sw.margin[1] * zoom).max(0.0);
                let mb = (sw.margin[2] * zoom).max(0.0);
                let ml = (sw.margin[3] * zoom).max(0.0);
                if mt > 0.5 {
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        [wx - ml, wy - mt, ww + ml + mr, mt],
                        [0.0; 4],
                        margin_col,
                        viewport_clip,
                        world_cols,
                        stencil,
                    );
                }
                if mb > 0.5 {
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        [wx - ml, wy + wh, ww + ml + mr, mb],
                        [0.0; 4],
                        margin_col,
                        viewport_clip,
                        world_cols,
                        stencil,
                    );
                }
                if ml > 0.5 {
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        [wx - ml, wy, ml, wh],
                        [0.0; 4],
                        margin_col,
                        viewport_clip,
                        world_cols,
                        stencil,
                    );
                }
                if mr > 0.5 {
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        [wx + ww, wy, mr, wh],
                        [0.0; 4],
                        margin_col,
                        viewport_clip,
                        world_cols,
                        stencil,
                    );
                }

                let pt = (sw.pad[0] * zoom).max(0.0).min(wh);
                let pr = (sw.pad[1] * zoom).max(0.0).min(ww);
                let pb = (sw.pad[2] * zoom).max(0.0).min(wh);
                let pl = (sw.pad[3] * zoom).max(0.0).min(ww);
                if pt > 0.5 {
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        [wx, wy, ww, pt],
                        [0.0; 4],
                        pad_col,
                        viewport_clip,
                        world_cols,
                        stencil,
                    );
                }
                if pb > 0.5 {
                    UniversalUiRuntime::push_solid_sdf_quad(
                        packet,
                        [wx, wy + wh - pb, ww, pb],
                        [0.0; 4],
                        pad_col,
                        viewport_clip,
                        world_cols,
                        stencil,
                    );
                }
                let inner_h = (wh - pt - pb).max(0.0);
                if inner_h > 0.5 {
                    if pl > 0.5 {
                        UniversalUiRuntime::push_solid_sdf_quad(
                            packet,
                            [wx, wy + pt, pl, inner_h],
                            [0.0; 4],
                            pad_col,
                            viewport_clip,
                            world_cols,
                            stencil,
                        );
                    }
                    if pr > 0.5 {
                        UniversalUiRuntime::push_solid_sdf_quad(
                            packet,
                            [wx + ww - pr, wy + pt, pr, inner_h],
                            [0.0; 4],
                            pad_col,
                            viewport_clip,
                            world_cols,
                            stencil,
                        );
                    }
                }
            }

            // Crisp 1px #FFFFFF pure white selection border (ZERO shadow/halo!)
            push_sdf(
                packet,
                make_sdf(
                    sr,
                    [0.0; 4],
                    [0.0; 4],
                    [1.0, 1.0, 1.0, 1.0],
                    1.2,
                    1.0,
                    viewport_clip,
                    world_cols,
                ),
                stencil,
            );

            // 8 crisp 6x6px pure white square handles at N/NE/E/SE/S/SW/W/NW
            let handle_centers = [
                [wx + ww * 0.5, wy],      // N
                [wx + ww, wy],            // NE
                [wx + ww, wy + wh * 0.5], // E
                [wx + ww, wy + wh],       // SE
                [wx + ww * 0.5, wy + wh], // S
                [wx, wy + wh],            // SW
                [wx, wy + wh * 0.5],      // W
                [wx, wy],                 // NW
            ];
            for [cx, cy] in handle_centers {
                push_sdf(
                    packet,
                    make_sdf(
                        [cx - 3.0, cy - 3.0, 6.0, 6.0],
                        [0.0; 4],
                        [1.0, 1.0, 1.0, 1.0],
                        accent_blue,
                        1.0,
                        1.0,
                        viewport_clip,
                        world_cols,
                    ),
                    stencil,
                );
            }

            // Primary selected widget floating #1890E8 pill above top-left
            if primary_sel == Some(sw.id.as_str()) {
                let tlabel = if sw.type_label.is_empty() {
                    if sw.kind.is_empty() {
                        "Element"
                    } else {
                        &sw.kind
                    }
                } else {
                    &sw.type_label
                };
                let pill_txt = format!("{tlabel} · {:.0}×{:.0}", sw.w, sw.h);
                let pw = (pill_txt.chars().count() as f32 * 5.6 + 14.0).max(54.0);
                let py = (wy - 19.0).max(rect[1] + 2.0);
                let prect = [wx, py, pw, 16.0];
                UniversalUiRuntime::push_solid_sdf_quad(
                    packet,
                    prect,
                    [3.0; 4],
                    accent_blue,
                    viewport_clip,
                    world_cols,
                    stencil,
                );
                rt.emit_overlay_msdf_text(
                    packet,
                    &pill_txt,
                    prect[0] + 6.0,
                    prect[1] + 2.0,
                    pw - 8.0,
                    [1.0; 4],
                    9.5,
                    true,
                    viewport_clip,
                );
            }
        }
    }

    // 4d. Smart Guides & Alt-Measures (AA segments + #FF4D6A measure distance pills)
    let measure_col = parse_color_or_default("#FF4D6A", [1.0, 0.302, 0.416, 1.0]);
    let v_base_guides = packet.vector_vertices.len() as u32;
    if !scene.preview_mode {
        if let Some(sx) = scene.smart_x {
            let x_px = ax + sx * zoom;
            push_aa_segment(
                &mut packet.vector_vertices,
                [x_px, ay],
                [x_px, ay + ah],
                0.65,
                0.45,
                measure_col,
                0.0,
            );
        }
        if let Some(sy) = scene.smart_y {
            let y_px = ay + sy * zoom;
            push_aa_segment(
                &mut packet.vector_vertices,
                [ax, y_px],
                [ax + aw, y_px],
                0.65,
                0.45,
                measure_col,
                0.0,
            );
        }
        for m in &scene.measures {
            let p0 = [ax + m.x0 * zoom, ay + m.y0 * zoom];
            let p1 = [ax + m.x1 * zoom, ay + m.y1 * zoom];
            push_aa_segment(
                &mut packet.vector_vertices,
                p0,
                p1,
                0.75,
                0.5,
                measure_col,
                0.0,
            );
            // Perpendicular end-cap ticks
            let dx = p1[0] - p0[0];
            let dy = p1[1] - p0[1];
            let len = (dx * dx + dy * dy).sqrt();
            if len > 1e-3 {
                let nx = (-dy / len) * 3.5;
                let ny = (dx / len) * 3.5;
                push_aa_segment(
                    &mut packet.vector_vertices,
                    [p0[0] - nx, p0[1] - ny],
                    [p0[0] + nx, p0[1] + ny],
                    0.65,
                    0.4,
                    measure_col,
                    0.0,
                );
                push_aa_segment(
                    &mut packet.vector_vertices,
                    [p1[0] - nx, p1[1] - ny],
                    [p1[0] + nx, p1[1] + ny],
                    0.65,
                    0.4,
                    measure_col,
                    0.0,
                );
            }
        }
    }
    commit_vector_batch(packet, v_base_guides, viewport_clip, world_cols, stencil);

    if !scene.preview_mode {
        for m in &scene.measures {
            if !m.label.is_empty() {
                let mx = ax + (m.x0 + m.x1) * 0.5 * zoom;
                let my = ay + (m.y0 + m.y1) * 0.5 * zoom;
                let pw = (m.label.chars().count() as f32 * 5.8 + 10.0).max(26.0);
                let ph = 15.0f32;
                let prect = [mx - pw * 0.5, my - ph * 0.5, pw, ph];
                UniversalUiRuntime::push_solid_sdf_quad(
                    packet,
                    prect,
                    [3.0; 4],
                    measure_col,
                    viewport_clip,
                    world_cols,
                    stencil,
                );
                rt.emit_overlay_msdf_text(
                    packet,
                    &m.label,
                    prect[0] + 4.0,
                    prect[1] + 1.5,
                    pw - 6.0,
                    [1.0; 4],
                    9.5,
                    true,
                    viewport_clip,
                );
            }
        }

        // Marquee, DrawRect, DragGhost (all in ARTBOARD coords)
        let box_fill = [0.094, 0.565, 0.910, 0.14];
        for opt_rect in [scene.marquee, scene.draw_rect, scene.drag_ghost] {
            if let Some(r_art) = opt_rect {
                let sr = art_to_screen_rect(r_art, ax, ay, zoom);
                if sr[2] > 0.5 || sr[3] > 0.5 {
                    push_sdf(
                        packet,
                        make_sdf(
                            sr,
                            [0.0; 4],
                            box_fill,
                            accent_blue,
                            1.0,
                            1.0,
                            viewport_clip,
                            world_cols,
                        ),
                        stencil,
                    );
                }
            }
        }
    }

    // 4e. Full-Stage Context Mode Frame around `rect`
    if scene.recording_mode {
        let rec_red = parse_color_or_default("#E53935", [0.898, 0.224, 0.208, 1.0]);
        push_sdf(
            packet,
            make_sdf(
                rect,
                [0.0; 4],
                [0.0; 4],
                rec_red,
                1.5,
                1.0,
                viewport_clip,
                world_cols,
            ),
            stencil,
        );
        let pill = [rect[0] + 8.0, rect[1] + 8.0, 52.0, 18.0];
        UniversalUiRuntime::push_solid_sdf_quad(
            packet,
            pill,
            [4.0; 4],
            rec_red,
            viewport_clip,
            world_cols,
            stencil,
        );
        rt.emit_overlay_msdf_text(
            packet,
            "● REC",
            pill[0] + 6.0,
            pill[1] + 3.0,
            pill[2] - 8.0,
            [1.0; 4],
            10.0,
            true,
            viewport_clip,
        );
    }
    if scene.style_edit_mode {
        let style_orange = parse_color_or_default("#F97316", [0.976, 0.451, 0.086, 1.0]);
        push_sdf(
            packet,
            make_sdf(
                rect,
                [0.0; 4],
                [0.0; 4],
                style_orange,
                1.5,
                1.0,
                viewport_clip,
                world_cols,
            ),
            stencil,
        );
    }
    if scene.preview_mode {
        let play_green = parse_color_or_default("#22C55E", [0.133, 0.773, 0.369, 1.0]);
        push_sdf(
            packet,
            make_sdf(
                rect,
                [0.0; 4],
                [0.0; 4],
                play_green,
                1.5,
                1.0,
                viewport_clip,
                world_cols,
            ),
            stencil,
        );
        let pill = [rect[0] + rect[2] - 114.0, rect[1] + 8.0, 106.0, 18.0];
        UniversalUiRuntime::push_solid_sdf_quad(
            packet,
            pill,
            [4.0; 4],
            play_green,
            viewport_clip,
            world_cols,
            stencil,
        );
        rt.emit_overlay_msdf_text(
            packet,
            "PLAYING · Ctrl+P",
            pill[0] + 6.0,
            pill[1] + 3.0,
            pill[2] - 8.0,
            [0.05, 0.09, 0.07, 1.0],
            10.0,
            true,
            viewport_clip,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accessibility::AccessibilityAction;

    fn has_focus_ring_sdf(packet: &UiRenderPacket) -> bool {
        packet.sdf_instances.iter().any(|s| {
            s.color0 == [0.0; 4]
                && (s.border_color[0] - 0.23).abs() < 1e-4
                && (s.border_color[1] - 0.58).abs() < 1e-4
                && (s.border_color[2] - 0.99).abs() < 1e-4
                && (s.border_color[3] - 0.88).abs() < 1e-4
                && (s.shape_params[0] - 1.6).abs() < 1e-4
        })
    }

    #[test]
    fn focus_ring_hidden_on_mouse_click_and_shown_on_keyboard_tab() {
        let mut rt = UniversalUiRuntime::new(800.0, 600.0);
        let rhui = r#"
        <Panel id="root">
            <Panel id="topbar" />
            <Button id="btn">Go</Button>
            <TextInput id="txt" />
        </Panel>
        "#;
        let rhss = r#"
        #root { width: 800px; height: 600px; flex-direction: column; gap: 10px; padding: 12px; }
        #topbar { width: 400px; height: 36px; background: #22262C; }
        #btn { width: 120px; height: 32px; background: #303640; }
        #txt { width: 220px; height: 32px; background: #141618; }
        "#;
        rt.hot_reload_rhss(rhss);
        rt.hot_reload_rhui(rhui).unwrap();
        let pkt0 = rt.build_frame(0.016).clone();

        let topbar_r = pkt0.nodes.iter().find(|n| n.id == "topbar").unwrap().rect;
        let btn_r = pkt0.nodes.iter().find(|n| n.id == "btn").unwrap().rect;
        let txt_r = pkt0.nodes.iter().find(|n| n.id == "txt").unwrap().rect;

        // Mouse click on #topbar -> focus_ring_visible == false, NO focus ring SDF emitted
        rt.hit_test_click(topbar_r[0] + 10.0, topbar_r[1] + 10.0);
        assert!(!rt.focus_ring_visible);
        let pkt_top = rt.build_frame(0.016).clone();
        assert!(
            !has_focus_ring_sdf(&pkt_top),
            "clicking #topbar must not emit focus ring SDF"
        );

        // Mouse click on #btn -> focus_ring_visible == false, NO focus ring SDF emitted
        rt.hit_test_click(btn_r[0] + 10.0, btn_r[1] + 10.0);
        assert!(!rt.focus_ring_visible);
        let pkt_btn = rt.build_frame(0.016).clone();
        assert!(
            !has_focus_ring_sdf(&pkt_btn),
            "clicking #btn must not emit focus ring SDF"
        );

        // Mouse click on #txt -> focus_ring_visible == true and focus ring SDF emitted
        rt.hit_test_click(txt_r[0] + 10.0, txt_r[1] + 10.0);
        assert!(rt.focus_ring_visible);
        let pkt_txt = rt.build_frame(0.016).clone();
        assert!(
            has_focus_ring_sdf(&pkt_txt),
            "clicking #txt must emit focus ring SDF"
        );

        // Reset via clicking #topbar, then call rt.focus_widget(Some("btn")) -> shown
        rt.hit_test_click(topbar_r[0] + 10.0, topbar_r[1] + 10.0);
        assert!(!rt.focus_ring_visible);
        rt.focus_widget(Some("btn"));
        assert!(rt.focus_ring_visible);
        let pkt_fw = rt.build_frame(0.016).clone();
        assert!(
            has_focus_ring_sdf(&pkt_fw),
            "focus_widget must emit focus ring SDF"
        );

        // Reset via clicking #topbar, then AccessibilityAction::FocusNext -> shown
        rt.hit_test_click(topbar_r[0] + 10.0, topbar_r[1] + 10.0);
        assert!(!rt.focus_ring_visible);
        rt.perform_accessibility_action(0, AccessibilityAction::FocusNext)
            .unwrap();
        assert!(rt.focus_ring_visible);
        let pkt_tab = rt.build_frame(0.016).clone();
        assert!(
            has_focus_ring_sdf(&pkt_tab),
            "AccessibilityAction::FocusNext must emit focus ring SDF"
        );
    }

    #[test]
    fn stage_canvas_renders_artboard_widgets_white_handles_and_skips_layout() {
        let mut rt = UniversalUiRuntime::new(1280.0, 720.0);
        let rhui = r#"
        <Panel id="root" style="width: 1280px; height: 720px;">
            <UiStageCanvas id="stage" source="Vm.UiSt.StageJson" />
        </Panel>
        "#;
        let scene1 = serde_json::json!({
            "pan_x": 40.0,
            "pan_y": 30.0,
            "zoom": 1.0,
            "art_w": 800.0,
            "art_h": 600.0,
            "art_bg": "#2A2D32",
            "page_label": "MainHUD",
            "show_grid": true,
            "grid_step": 16.0,
            "show_margin_guides": true,
            "show_safe_area": true,
            "show_retainer": true,
            "recording_mode": true,
            "selected_ids": ["w1"],
            "widgets": [
                {
                    "id": "w1",
                    "kind": "Button",
                    "type_label": "Button",
                    "name": "PlayBtn",
                    "x": 100.0,
                    "y": 80.0,
                    "w": 180.0,
                    "h": 48.0,
                    "bg": "#2563EB",
                    "border_col": "#60A5FA",
                    "border_w": 1.0,
                    "radius": 6.0,
                    "text": "PLAY",
                    "text_col": "#FFFFFF",
                    "font_size": 26.0,
                    "badge": "HOT",
                    "retainer": true,
                    "pad": [4.0, 6.0, 4.0, 6.0],
                    "margin": [8.0, 8.0, 8.0, 8.0]
                },
                {
                    "id": "w2",
                    "kind": "ProgressRing",
                    "type_label": "ProgressRing",
                    "name": "HpRing",
                    "x": 340.0,
                    "y": 80.0,
                    "w": 64.0,
                    "h": 64.0,
                    "bg": "#1F242D",
                    "border_col": "#3A3F47",
                    "border_w": 1.0,
                    "radius": 32.0,
                    "progress": 0.72,
                    "text": "72%",
                    "text_col": "#D0D4DC",
                    "font_size": 12.0
                }
            ],
            "measures": [
                { "x0": 100.0, "y0": 60.0, "x1": 280.0, "y1": 60.0, "label": "180px" }
            ]
        });
        rt.view_model
            .set_string("Vm.UiSt.StageJson", scene1.to_string());
        rt.hot_reload_rhui(rhui).unwrap();

        let pkt1 = rt.build_frame(0.016).clone();
        assert!(
            !pkt1.sdf_instances.is_empty(),
            "expected non-empty SDF instances"
        );
        assert!(
            !pkt1.vector_batches.is_empty(),
            "expected non-empty vector batches"
        );
        assert!(
            !pkt1.vector_glyphs.is_empty() || !pkt1.msdf_glyphs.is_empty(),
            "expected non-empty stage text glyphs"
        );

        // Verify 8 crisp 6x6px pure white square handles for selected w1
        let white_handles = pkt1
            .sdf_instances
            .iter()
            .filter(|s| {
                (s.rect[2] - 6.0).abs() < 1e-4
                    && (s.rect[3] - 6.0).abs() < 1e-4
                    && s.color0 == [1.0, 1.0, 1.0, 1.0]
                    && s.shadow_color == [0.0; 4]
            })
            .count();
        assert_eq!(white_handles, 8, "expected 8 white 6x6 selection handles");

        // Mutate Vm.UiSt.StageJson (move w1 by +20px) and verify PaintOnly skips layout!
        let mut scene2 = scene1;
        scene2["widgets"][0]["x"] = serde_json::json!(120.0);
        rt.view_model
            .set_string("Vm.UiSt.StageJson", scene2.to_string());
        let pkt2 = rt.build_frame(0.016);
        assert!(
            pkt2.retainer_stats.layout_skipped_frames >= 1,
            "mutating Vm.UiSt.StageJson must skip Taffy layout (got layout_skipped_frames={})",
            pkt2.retainer_stats.layout_skipped_frames
        );
    }

    #[test]
    fn stage_canvas_adorner_only_skips_opaque_fills_and_renders_handles() {
        let mut rt = UniversalUiRuntime::new(1280.0, 720.0);
        let rhui = r#"
        <Panel id="root" style="width: 1280px; height: 720px;">
            <UiStageCanvas id="stage" source="Vm.UiSt.StageJson" />
        </Panel>
        "#;
        let scene = serde_json::json!({
            "pan_x": 40.0,
            "pan_y": 30.0,
            "zoom": 1.0,
            "art_w": 800.0,
            "art_h": 600.0,
            "art_bg": "#2A2D32",
            "adorner_only": true,
            "selected_ids": ["w1"],
            "widgets": [
                {
                    "id": "w1",
                    "kind": "Panel",
                    "type_label": "Panel",
                    "name": "Card",
                    "x": 100.0,
                    "y": 80.0,
                    "w": 180.0,
                    "h": 48.0,
                    "bg": "#FF00FF",
                    "text": "SHOULD_NOT_DRAW"
                }
            ]
        });
        rt.view_model
            .set_string("Vm.UiSt.StageJson", scene.to_string());
        rt.hot_reload_rhui(rhui).unwrap();
        let pkt = rt.build_frame(0.016);
        assert!(
            !pkt.sdf_instances
                .iter()
                .any(|s| s.color0 == [1.0, 0.0, 1.0, 1.0]),
            "adorner_only must not emit Layer 3 fake widget fills"
        );
        let white_handles = pkt
            .sdf_instances
            .iter()
            .filter(|s| {
                (s.rect[2] - 6.0).abs() < 1e-4
                    && (s.rect[3] - 6.0).abs() < 1e-4
                    && s.color0 == [1.0, 1.0, 1.0, 1.0]
            })
            .count();
        assert_eq!(
            white_handles, 8,
            "adorner_only must still render 8 selection handles"
        );
    }
}
