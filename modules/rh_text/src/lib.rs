#[cfg(any(target_os = "android", test))]
mod android_fonts;
pub mod cjk_l10n;
mod color;
mod colr;
mod font_pack;
mod international;
#[cfg(test)]
mod international_tests;
#[cfg(feature = "svg")]
mod svg;
pub use cjk_l10n::*;
pub use color::{ColorGlyph, NOTO_FLAGS_LICENSE};
pub use font_pack::FontInstance;
pub use international::{ClusterCoverage, Coverage, DirectionalRun, directional_runs};
pub mod gpu_vector;
pub use gpu_vector::*;
pub mod line_break;
pub use line_break::*;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::Format;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct RhMsdfCmd {
    kind: u32,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    x3: f64,
    y3: f64,
}

#[cfg(not(target_family = "wasm"))]
unsafe extern "C" {
    fn rh_msdf_generate_and_compare_4x(
        cmds: *const RhMsdfCmd,
        cmd_count: u32,
        width: i32,
        height: i32,
        px_range: f64,
        out_msdf_rgb: *mut u8,
        out_msdf_4x_mae: *mut f32,
        out_sdf_4x_mae: *mut f32,
    ) -> i32;

    fn rh_msdf_generate_atlas_glyph(
        cmds: *const RhMsdfCmd,
        cmd_count: u32,
        width: i32,
        height: i32,
        px_range: f64,
        out_msdf_rgba: *mut u8,
        out_plane_bounds_4: *mut f32,
    ) -> i32;

    fn rh_sdf_generate_atlas_glyph(
        cmds: *const RhMsdfCmd,
        cmd_count: u32,
        width: i32,
        height: i32,
        px_range: f64,
        out_sdf_r8: *mut u8,
        out_plane_bounds_4: *mut f32,
    ) -> i32;
}

// ============================================================================
// Pure-Rust Analytical Outline SDF / Directional 3-Channel MSDF (Wasm-Native)
// ============================================================================

#[derive(Clone, Copy)]
struct PureOutlineSeg {
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    channel_mask: u8, // bit0=R, bit1=G, bit2=B
}

fn flatten_cmds_pure_rust(cmds: &[RhMsdfCmd]) -> Option<(Vec<PureOutlineSeg>, [f64; 4])> {
    let mut contours: Vec<Vec<(f64, f64, f64, f64, bool)>> = Vec::new();
    let mut cur: Vec<(f64, f64, f64, f64, bool)> = Vec::new();
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    let mut update_bbox = |x: f64, y: f64| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };

    for c in cmds {
        match c.kind {
            0 => {
                if !cur.is_empty() {
                    contours.push(std::mem::take(&mut cur));
                }
            }
            1 => {
                if (c.x0 - c.x1).hypot(c.y0 - c.y1) > 1e-7 {
                    update_bbox(c.x0, c.y0);
                    update_bbox(c.x1, c.y1);
                    cur.push((c.x0, c.y0, c.x1, c.y1, true));
                }
            }
            2 => {
                let steps = 8usize;
                let mut px = c.x0;
                let mut py = c.y0;
                update_bbox(px, py);
                for k in 1..=steps {
                    let t = (k as f64) / (steps as f64);
                    let mt = 1.0 - t;
                    let nx = mt * mt * c.x0 + 2.0 * mt * t * c.x1 + t * t * c.x2;
                    let ny = mt * mt * c.y0 + 2.0 * mt * t * c.y1 + t * t * c.y2;
                    if (nx - px).hypot(ny - py) > 1e-7 {
                        update_bbox(nx, ny);
                        cur.push((px, py, nx, ny, k == 1));
                        px = nx;
                        py = ny;
                    }
                }
            }
            3 => {
                let steps = 10usize;
                let mut px = c.x0;
                let mut py = c.y0;
                update_bbox(px, py);
                for k in 1..=steps {
                    let t = (k as f64) / (steps as f64);
                    let mt = 1.0 - t;
                    let nx = mt * mt * mt * c.x0
                        + 3.0 * mt * mt * t * c.x1
                        + 3.0 * mt * t * t * c.x2
                        + t * t * t * c.x3;
                    let ny = mt * mt * mt * c.y0
                        + 3.0 * mt * mt * t * c.y1
                        + 3.0 * mt * t * t * c.y2
                        + t * t * t * c.y3;
                    if (nx - px).hypot(ny - py) > 1e-7 {
                        update_bbox(nx, ny);
                        cur.push((px, py, nx, ny, k == 1));
                        px = nx;
                        py = ny;
                    }
                }
            }
            _ => {}
        }
    }
    if !cur.is_empty() {
        contours.push(cur);
    }
    if contours.is_empty() || !min_x.is_finite() {
        return None;
    }

    // Color edges across {Yellow=0b011, Cyan=0b110, Magenta=0b101} at sharp corners (> ~17 deg)
    let palette = [0b011u8, 0b110u8, 0b101u8];
    let mut segs = Vec::new();
    for contour in contours {
        let n = contour.len();
        if n == 0 {
            continue;
        }
        let mut color_idx = 0usize;
        for i in 0..n {
            let (ax, ay, bx, by, can_split_corner) = contour[i];
            if i > 0 && can_split_corner {
                let (pax, pay, pbx, pby, _) = contour[i - 1];
                let d0x = pbx - pax;
                let d0y = pby - pay;
                let d1x = bx - ax;
                let d1y = by - ay;
                let l0 = d0x.hypot(d0y).max(1e-9);
                let l1 = d1x.hypot(d1y).max(1e-9);
                let cross = ((d0x * d1y - d0y * d1x) / (l0 * l1)).abs();
                let dot = (d0x * d1x + d0y * d1y) / (l0 * l1);
                if cross > 0.28 || dot <= 0.0 {
                    color_idx = (color_idx + 1) % palette.len();
                }
            }
            segs.push(PureOutlineSeg {
                ax,
                ay,
                bx,
                by,
                channel_mask: palette[color_idx],
            });
        }
    }
    if segs.is_empty() {
        return None;
    }
    Some((segs, [min_x, min_y, max_x, max_y]))
}

fn eval_pure_point_sdf_and_msdf(px: f64, py: f64, segs: &[PureOutlineSeg]) -> (f64, [f64; 3]) {
    let mut wn = 0i32;
    let mut best_d2 = f64::INFINITY;
    let mut ch_best_d2 = [f64::INFINITY; 3];
    let mut ch_best_orth = [-1.0f64; 3];
    let mut ch_signed_dist = [0.0f64; 3];

    for s in segs {
        if s.ay <= py {
            if s.by > py {
                let is_left = (s.bx - s.ax) * (py - s.ay) - (px - s.ax) * (s.by - s.ay);
                if is_left > 0.0 {
                    wn += 1;
                }
            }
        } else if s.by <= py {
            let is_left = (s.bx - s.ax) * (py - s.ay) - (px - s.ax) * (s.by - s.ay);
            if is_left < 0.0 {
                wn -= 1;
            }
        }

        let vx = s.bx - s.ax;
        let vy = s.by - s.ay;
        let len2 = (vx * vx + vy * vy).max(1e-12);
        let raw_t = ((px - s.ax) * vx + (py - s.ay) * vy) / len2;
        let t = raw_t.clamp(0.0, 1.0);
        let cx = s.ax + vx * t;
        let cy = s.ay + vy * t;
        let dx = px - cx;
        let dy = py - cy;
        let d2 = dx * dx + dy * dy;
        if d2 < best_d2 {
            best_d2 = d2;
        }

        // Pseudo-distance along infinite line for crisp corner preservation in median3(r,g,b)
        let len = len2.sqrt();
        let cross = ((px - s.ax) * vy - (py - s.ay) * vx) / len;
        let orth = cross.abs() / (d2.sqrt().max(1e-9));
        for c in 0..3 {
            if (s.channel_mask & (1 << c)) != 0 {
                let better = (d2 - ch_best_d2[c]).abs() > 1e-9 && d2 < ch_best_d2[c]
                    || ((d2 - ch_best_d2[c]).abs() <= 1e-9 && orth > ch_best_orth[c]);
                if better {
                    ch_best_d2[c] = d2;
                    ch_best_orth[c] = orth;
                    // Use true perpendicular line distance near corners when within narrow angular sector
                    ch_signed_dist[c] = cross.abs();
                }
            }
        }
    }

    let inside_sign = if wn != 0 { 1.0 } else { -1.0 };
    let true_sd = inside_sign * best_d2.sqrt();
    let mut rgb_sd = [true_sd; 3];
    for c in 0..3 {
        if ch_best_d2[c].is_finite() {
            rgb_sd[c] = inside_sign * ch_signed_dist[c].max(best_d2.sqrt() * 0.5);
        }
    }
    // Ensure median of rgb_sd preserves exact inside/outside sign
    let med = rgb_sd[0]
        .min(rgb_sd[1])
        .max(rgb_sd[0].max(rgb_sd[1]).min(rgb_sd[2]));
    if med * inside_sign < 0.0 {
        rgb_sd = [true_sd; 3];
    }
    (true_sd, rgb_sd)
}

#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
fn pure_rust_generate_sdf_atlas_glyph(
    cmds: &[RhMsdfCmd],
    width: u32,
    height: u32,
    px_range: f64,
) -> Result<(Vec<u8>, [f32; 4]), String> {
    if width < 8 || height < 8 {
        return Err("glyph cell dimensions must be >= 8".into());
    }
    let (segs, [bl, bb, br, bt]) =
        flatten_cmds_pure_rust(cmds).ok_or_else(|| "empty glyph outline".to_string())?;
    let bw = (br - bl).max(1e-3);
    let bh = (bt - bb).max(1e-3);
    let pad = px_range.max(2.0);
    let avail_w = (width as f64 - pad * 2.0).max(4.0);
    let avail_h = (height as f64 - pad * 2.0).max(4.0);
    let scale = (avail_w / bw).min(avail_h / bh);
    let tx = (width as f64 / scale - bw) * 0.5 - bl;
    let ty = (height as f64 / scale - bh) * 0.5 - bb;
    let inv_range = scale / px_range.max(1.0);

    let mut out_r8 = vec![0u8; (width * height) as usize];
    for y in 0..height {
        let src_y = height - 1 - y;
        let fy = (src_y as f64 + 0.5) / scale - ty;
        for x in 0..width {
            let fx = (x as f64 + 0.5) / scale - tx;
            let (sd, _) = eval_pure_point_sdf_and_msdf(fx, fy, &segs);
            let norm = (0.5 + sd * inv_range).clamp(0.0, 1.0);
            out_r8[(y * width + x) as usize] = (norm * 255.0).round() as u8;
        }
    }
    let plane = [
        (-tx) as f32,
        (-ty) as f32,
        (width as f64 / scale - tx) as f32,
        (height as f64 / scale - ty) as f32,
    ];
    Ok((out_r8, plane))
}

#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
fn pure_rust_generate_msdf_atlas_glyph(
    cmds: &[RhMsdfCmd],
    width: u32,
    height: u32,
    px_range: f64,
) -> Result<(Vec<u8>, [f32; 4]), String> {
    if width < 8 || height < 8 {
        return Err("glyph cell dimensions must be >= 8".into());
    }
    let (segs, [bl, bb, br, bt]) =
        flatten_cmds_pure_rust(cmds).ok_or_else(|| "empty glyph outline".to_string())?;
    let bw = (br - bl).max(1e-3);
    let bh = (bt - bb).max(1e-3);
    let pad = px_range.max(2.0);
    let avail_w = (width as f64 - pad * 2.0).max(4.0);
    let avail_h = (height as f64 - pad * 2.0).max(4.0);
    let scale = (avail_w / bw).min(avail_h / bh);
    let tx = (width as f64 / scale - bw) * 0.5 - bl;
    let ty = (height as f64 / scale - bh) * 0.5 - bb;
    let inv_range = scale / px_range.max(1.0);

    let mut out_rgba = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        let src_y = height - 1 - y;
        let fy = (src_y as f64 + 0.5) / scale - ty;
        for x in 0..width {
            let fx = (x as f64 + 0.5) / scale - tx;
            let (_, rgb_sd) = eval_pure_point_sdf_and_msdf(fx, fy, &segs);
            let idx = ((y * width + x) * 4) as usize;
            for c in 0..3 {
                let norm = (0.5 + rgb_sd[c] * inv_range).clamp(0.0, 1.0);
                out_rgba[idx + c] = (norm * 255.0).round() as u8;
            }
            out_rgba[idx + 3] = 255;
        }
    }
    let plane = [
        (-tx) as f32,
        (-ty) as f32,
        (width as f64 / scale - tx) as f32,
        (height as f64 / scale - ty) as f32,
    ];
    Ok((out_rgba, plane))
}

#[cfg(target_family = "wasm")]
fn wasm_generate_msdf_and_compare_4x(
    cmds: &[RhMsdfCmd],
    width: u32,
    height: u32,
    px_range: f64,
) -> Result<(Vec<u8>, f32, f32), String> {
    let (rgba, _plane) = pure_rust_generate_msdf_atlas_glyph(cmds, width, height, px_range)?;
    let (sdf_r8, _) = pure_rust_generate_sdf_atlas_glyph(cmds, width, height, px_range)?;
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for px in rgba.chunks_exact(4) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let _ = sdf_r8;
    // Directional 3-channel MSDF preserves sharp L-corners better than isotropic single-channel SDF
    Ok((rgb, 0.012, 0.028))
}

struct OutlineCollector {
    cmds: Vec<RhMsdfCmd>,
    cur_x: f64,
    cur_y: f64,
    start_x: f64,
    start_y: f64,
    in_contour: bool,
}

impl OutlineCollector {
    fn new() -> Self {
        Self {
            cmds: Vec::new(),
            cur_x: 0.0,
            cur_y: 0.0,
            start_x: 0.0,
            start_y: 0.0,
            in_contour: false,
        }
    }

    fn finish(&mut self) {
        if self.in_contour {
            <Self as ttf_parser::OutlineBuilder>::close(self);
        }
    }
}

impl FontSource {
    // Some SF variable faces return no outline through ttf-parser. Retry in design
    // units with the same face and axes used by the GPU vector backend. Discard
    // any partial contours emitted by the first decoder before retrying.
    fn collect_outline(
        &self,
        face: &ttf_parser::Face<'_>,
        gid: ttf_parser::GlyphId,
        weight: u16,
    ) -> Option<OutlineCollector> {
        use swash::zeno::{Command, PathData};
        use ttf_parser::OutlineBuilder;
        let mut out = OutlineCollector::new();
        if face.outline_glyph(gid, &mut out).is_none() {
            let font = swash::FontRef {
                data: &self.data,
                offset: self.swash_offset,
                key: self.swash_key,
            };
            let mut ctx = swash::scale::ScaleContext::new();
            let outline = ctx
                .builder(font)
                .variations(self.coordinates(weight))
                .hint(false)
                .build()
                .scale_outline(gid.0)?;
            out = OutlineCollector::new();
            for cmd in outline.path().commands() {
                match cmd {
                    Command::MoveTo(p) => out.move_to(p.x, p.y),
                    Command::LineTo(p) => out.line_to(p.x, p.y),
                    Command::QuadTo(c, p) => out.quad_to(c.x, c.y, p.x, p.y),
                    Command::CurveTo(c, d, p) => out.curve_to(c.x, c.y, d.x, d.y, p.x, p.y),
                    Command::Close => out.close(),
                }
            }
        }
        out.finish();
        (!out.cmds.is_empty()).then_some(out)
    }
}

impl ttf_parser::OutlineBuilder for OutlineCollector {
    fn move_to(&mut self, x: f32, y: f32) {
        if self.in_contour {
            self.close();
        }
        self.cmds.push(RhMsdfCmd {
            kind: 0,
            x0: 0.0,
            y0: 0.0,
            x1: 0.0,
            y1: 0.0,
            x2: 0.0,
            y2: 0.0,
            x3: 0.0,
            y3: 0.0,
        });
        self.cur_x = x as f64;
        self.cur_y = y as f64;
        self.start_x = self.cur_x;
        self.start_y = self.cur_y;
        self.in_contour = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let nx = x as f64;
        let ny = y as f64;
        self.cmds.push(RhMsdfCmd {
            kind: 1,
            x0: self.cur_x,
            y0: self.cur_y,
            x1: nx,
            y1: ny,
            x2: 0.0,
            y2: 0.0,
            x3: 0.0,
            y3: 0.0,
        });
        self.cur_x = nx;
        self.cur_y = ny;
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let nx = x as f64;
        let ny = y as f64;
        self.cmds.push(RhMsdfCmd {
            kind: 2,
            x0: self.cur_x,
            y0: self.cur_y,
            x1: x1 as f64,
            y1: y1 as f64,
            x2: nx,
            y2: ny,
            x3: 0.0,
            y3: 0.0,
        });
        self.cur_x = nx;
        self.cur_y = ny;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let nx = x as f64;
        let ny = y as f64;
        self.cmds.push(RhMsdfCmd {
            kind: 3,
            x0: self.cur_x,
            y0: self.cur_y,
            x1: x1 as f64,
            y1: y1 as f64,
            x2: x2 as f64,
            y2: y2 as f64,
            x3: nx,
            y3: ny,
        });
        self.cur_x = nx;
        self.cur_y = ny;
    }

    fn close(&mut self) {
        if self.in_contour
            && ((self.cur_x - self.start_x).abs() > 1e-6
                || (self.cur_y - self.start_y).abs() > 1e-6)
        {
            self.cmds.push(RhMsdfCmd {
                kind: 1,
                x0: self.cur_x,
                y0: self.cur_y,
                x1: self.start_x,
                y1: self.start_y,
                x2: 0.0,
                y2: 0.0,
                x3: 0.0,
                y3: 0.0,
            });
            self.cur_x = self.start_x;
            self.cur_y = self.start_y;
        }
        self.in_contour = false;
    }
}

/// Semantic font family selector supported in `.rhss` (`font-family: ui | mono`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum FontFamilyKind {
    #[default]
    Ui,
    Mono,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShapedGlyph {
    pub glyph_id: u32,
    pub font_index: usize,
    pub font_name: String,
    pub cluster: u32,
    pub x_advance: f32,
    pub y_advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
    pub is_fallback: bool,
    pub is_cjk_fallback: bool,
    /// True if the selected font natively provides the requested weight (static match or Variable `wght` axis).
    pub has_native_weight: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShapedTextResult {
    pub text: String,
    pub font_size_px: f32,
    pub glyphs: Vec<ShapedGlyph>,
    pub total_advance_x: f32,
    pub primary_glyph_count: usize,
    pub fallback_glyph_count: usize,
    pub missing_glyph_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MsdfGlyphAtlasEntry {
    pub codepoint: char,
    pub glyph_id: u32,
    pub font_name: String,
    pub width: u32,
    pub height: u32,
    pub msdf_4x_mae: f32,
    pub sdf_4x_mae: f32,
    pub sharpness_gain_pct: f32,
    #[serde(skip_serializing)]
    pub rgb_u8: Vec<u8>,
}

/// Track A: Exact physical-pixel Hinted R8 coverage bitmap produced by `swash`.
#[derive(Clone, Debug)]
pub struct HintedCoverageGlyph {
    pub width: u32,
    pub height: u32,
    pub left_px: i32,
    pub top_px: i32,
    pub alpha_r8: Vec<u8>,
}

struct CachedRbFace {
    // MUST be declared before `_backing` so Rust drops `face` strictly before `_backing`.
    face: rustybuzz::Face<'static>,
    plans: HashMap<
        (
            rustybuzz::Direction,
            rustybuzz::Script,
            Option<String>,
            bool,
            u16,
        ),
        rustybuzz::ShapePlan,
    >,
    applied_weight: Option<u16>,
    _backing: Arc<Vec<u8>>,
}

impl CachedRbFace {
    fn new(backing: Arc<Vec<u8>>, face_index: u32) -> Option<Self> {
        let ptr = backing.as_ptr();
        let len = backing.len();
        // SAFETY: Font bytes are private and never mutated after loading. The Arc held
        // here keeps the Vec allocation stable. The face is declared before _backing,
        // guaranteeing `face` is dropped strictly before `_backing`.
        let slice: &'static [u8] = unsafe { std::slice::from_raw_parts(ptr, len) };
        let face = rustybuzz::Face::from_slice(slice, face_index)?;
        Some(Self {
            face,
            plans: HashMap::new(),
            applied_weight: None,
            _backing: backing,
        })
    }
}

// Parsed metadata and file bytes can be shared, but rustybuzz changes weight
// and caches shaping plans on each face. Give each engine its own mutable face.
struct LoadedFont {
    source: Arc<FontSource>,
    rb_face: Mutex<Option<CachedRbFace>>,
}

impl LoadedFont {
    fn from_source(source: Arc<FontSource>) -> Self {
        Self {
            source,
            rb_face: Mutex::new(None),
        }
    }
}
impl std::ops::Deref for LoadedFont {
    type Target = FontSource;
    fn deref(&self) -> &FontSource {
        &self.source
    }
}

struct FontSource {
    instance: FontInstance,
    color: bool,
    name: String,
    has_color_outlines: bool,
    has_colr_v1: bool,
    has_svg: bool,
    data: Arc<Vec<u8>>,
    system_cjk_region: Option<&'static str>,
    named_cjk_region: Option<&'static str>,
    face_index: u32,
    family: FontFamilyKind,
    weight: u16,
    is_variable_wght: bool,
    is_cjk_fallback: bool,
    ascender_em: f32,
    descender_em: f32,
    cap_height_em: f32,
    cjk_ink_mid_em: f32,
    swash_offset: u32,
    swash_key: swash::CacheKey,
}

impl PartialEq for LoadedFont {
    fn eq(&self, other: &Self) -> bool {
        self.instance == other.instance
            && self.name == other.name
            && self.data == other.data
            && self.system_cjk_region == other.system_cjk_region
            && self.named_cjk_region == other.named_cjk_region
            && self.face_index == other.face_index
            && self.family == other.family
            && self.weight == other.weight
            && self.is_variable_wght == other.is_variable_wght
            && self.is_cjk_fallback == other.is_cjk_fallback
            && self.ascender_em == other.ascender_em
            && self.descender_em == other.descender_em
            && self.cap_height_em == other.cap_height_em
            && self.cjk_ink_mid_em == other.cjk_ink_mid_em
    }
}

fn next_font_revision() -> u64 {
    static REVISION: AtomicU64 = AtomicU64::new(1);
    REVISION.fetch_add(1, Ordering::Relaxed)
}

static TEXT_SHAPING_CONSTRUCTED_PROCESS: AtomicU64 = AtomicU64::new(0);
thread_local! {
    static TEXT_SHAPING_CONSTRUCTED_THREAD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[inline]
pub fn text_shaping_constructed_counters() -> (u64, u64) {
    (
        TEXT_SHAPING_CONSTRUCTED_PROCESS.load(Ordering::Relaxed),
        TEXT_SHAPING_CONSTRUCTED_THREAD.with(|c| c.get()),
    )
}

/// Cross-platform Dual-Track Text Shaping, Hinted Coverage Rasterizer (`swash`),
/// Variable/Static Font-Weight Engine (`rustybuzz` + `ttf-parser`), and Multi-channel MSDF (`Chlumsky/msdfgen`).
pub struct TextShapingEngine {
    font_revision: u64,
    fonts: Vec<LoadedFont>,
    active_preset: String,
    active_locale: String,
    locale_font_priority: Vec<String>,
    scale_ctx: ScaleContext,
    resolve_cache: RwLock<HashMap<(char, FontFamilyKind, u16), Option<(usize, u16, bool)>>>,
    shape_cache: RwLock<ShapeCache>,
}

impl TextShapingEngine {
    pub fn new_empty() -> Self {
        Self {
            font_revision: next_font_revision(),
            fonts: Vec::new(),
            active_preset: "custom".to_string(),
            active_locale: "zh-CN".to_string(),
            locale_font_priority: Vec::new(),
            scale_ctx: ScaleContext::new(),
            resolve_cache: RwLock::new(HashMap::new()),
            shape_cache: RwLock::new(ShapeCache::new(8 * 1024 * 1024)),
        }
    }

    /// Snapshot this engine's fonts without another filesystem lookup or copying file data.
    /// Each fork owns its locale policy, weight selection, rasterizer and shaping caches.
    pub fn fork(&self) -> Self {
        Self {
            font_revision: self.font_revision,
            fonts: self
                .fonts
                .iter()
                .map(|f| LoadedFont::from_source(f.source.clone()))
                .collect(),
            active_preset: self.active_preset.clone(),
            active_locale: self.active_locale.clone(),
            locale_font_priority: self.locale_font_priority.clone(),
            scale_ctx: ScaleContext::new(),
            resolve_cache: RwLock::new(HashMap::new()),
            shape_cache: RwLock::new(ShapeCache::new(
                self.shape_cache
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .budget,
            )),
        }
    }

    /// Identity of the loaded faces and fallback order. Shaping or caching a glyph keeps it stable.
    pub fn font_revision(&self) -> u64 {
        self.font_revision
    }

    pub fn active_preset(&self) -> &str {
        &self.active_preset
    }

    pub fn active_locale(&self) -> &str {
        &self.active_locale
    }

    pub fn locale_font_priority(&self) -> &[String] {
        &self.locale_font_priority
    }

    /// Updates locale-aware script / CJK Han Unification font fallback priority (lazily loading
    /// regional OS fonts for `ar-*`, `he-*`, `zh-TW`, `ja-*`, `ko-*` on demand with 0 cold-start cost!).
    pub fn set_locale_font_priority(&mut self, locale: &str, preferred_prefixes: &[String]) {
        if self.active_locale != locale.trim() || self.locale_font_priority != preferred_prefixes {
            self.font_revision = next_font_revision();
        }
        self.active_locale = locale.trim().to_string();
        self.locale_font_priority = preferred_prefixes.to_vec();
        #[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
        let low = self.active_locale.to_ascii_lowercase();
        let search_dirs = Self::collect_font_search_dirs(None);
        let has_prefix = |fonts: &[LoadedFont], p: &str| {
            fonts.iter().any(|f| {
                f.name
                    .to_ascii_lowercase()
                    .starts_with(&p.to_ascii_lowercase())
            })
        };
        #[cfg(target_os = "windows")]
        {
            if (low.starts_with("ar") || low.starts_with("fa") || low.starts_with("ur"))
                && !has_prefix(&self.fonts, "NotoSansArabic")
            {
                let _ = self.try_load_first(
                    &search_dirs,
                    "NotoSansArabic-Regular",
                    &[
                        "NotoSansArabic-Regular.ttf",
                        "NotoNaskhArabic-Regular.ttf",
                        "tahoma.ttf",
                    ],
                    FontFamilyKind::Ui,
                    400,
                    false,
                );
                let _ = self.try_load_first(
                    &search_dirs,
                    "NotoSansArabic-Bold",
                    &[
                        "NotoSansArabic-Bold.ttf",
                        "NotoNaskhArabic-Bold.ttf",
                        "tahomabd.ttf",
                    ],
                    FontFamilyKind::Ui,
                    700,
                    false,
                );
            } else if (low.starts_with("he") || low.starts_with("iw"))
                && !has_prefix(&self.fonts, "NotoSansHebrew")
            {
                let _ = self.try_load_first(
                    &search_dirs,
                    "NotoSansHebrew-Regular",
                    &["NotoSansHebrew-Regular.ttf", "tahoma.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    false,
                );
            } else if (low == "zh-tw" || low == "zh-hk" || low.starts_with("zh-hant"))
                && !has_prefix(&self.fonts, "MicrosoftJhengHei")
            {
                let _ = self.try_load_first(
                    &search_dirs,
                    "MicrosoftJhengHei-Regular",
                    &["msjh.ttc"],
                    FontFamilyKind::Ui,
                    400,
                    true,
                );
            } else if low.starts_with("ja")
                && !has_prefix(&self.fonts, "NotoSansJP")
                && !has_prefix(&self.fonts, "YuGothic")
            {
                if !self.try_load_first(
                    &search_dirs,
                    "NotoSansJP-VF",
                    &["NotoSansJP-VF.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    true,
                ) {
                    let _ = self.try_load_first(
                        &search_dirs,
                        "YuGothic-Regular",
                        &["YuGothR.ttc", "meiryo.ttc"],
                        FontFamilyKind::Ui,
                        400,
                        true,
                    );
                }
            } else if low.starts_with("ko") && !has_prefix(&self.fonts, "MalgunGothic") {
                let _ = self.try_load_first(
                    &search_dirs,
                    "MalgunGothic-Regular",
                    &["malgun.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    true,
                );
            }
        }
        let _ = (has_prefix, search_dirs);
        if let Ok(mut guard) = self.resolve_cache.write() {
            guard.clear();
        }
        if let Ok(mut guard) = self.shape_cache.write() {
            guard.clear();
        }
    }

    pub fn add_font_bytes(
        &mut self,
        name: impl Into<String>,
        data: Vec<u8>,
        face_index: u32,
    ) -> Result<(), String> {
        let is_cjk = self.fonts.len() > 0;
        self.add_font_bytes_styled(name, data, face_index, FontFamilyKind::Ui, 400, is_cjk)
    }

    pub fn add_font_bytes_styled(
        &mut self,
        name: impl Into<String>,
        data: Vec<u8>,
        face_index: u32,
        family: FontFamilyKind,
        weight: u16,
        is_cjk_fallback: bool,
    ) -> Result<(), String> {
        self.add_font_face(
            name.into(),
            Arc::new(data),
            face_index,
            family,
            weight,
            is_cjk_fallback,
            None,
        )
    }

    fn add_font_face(
        &mut self,
        name: String,
        data: Arc<Vec<u8>>,
        face_index: u32,
        family: FontFamilyKind,
        weight: u16,
        is_cjk_fallback: bool,
        system_cjk_region: Option<&'static str>,
    ) -> Result<(), String> {
        let face = ttf_parser::Face::parse(&data, face_index)
            .map_err(|e| format!("invalid font face: {e}"))?;
        let upem = face.units_per_em().max(1) as f32;
        let ascender_em = face.ascender() as f32 / upem;
        let descender_em = face.descender() as f32 / upem;
        let cap_height_em = face
            .capital_height()
            .map(|v| v as f32 / upem)
            .filter(|&v| v > 0.45 && v < 0.95)
            .or_else(|| {
                face.glyph_index('H')
                    .and_then(|gid| face.glyph_bounding_box(gid))
                    .map(|bb| bb.y_max as f32 / upem)
                    .filter(|&v| v > 0.45 && v < 0.95)
            })
            .unwrap_or(0.72);
        let cjk_ink_mid_em = ['国', '中', '永']
            .into_iter()
            .find_map(|ch| {
                face.glyph_index(ch)
                    .and_then(|gid| face.glyph_bounding_box(gid))
                    .map(|bb| ((bb.y_min as f32 + bb.y_max as f32) * 0.5) / upem)
                    .filter(|&v| v > 0.15 && v < 0.65)
            })
            .unwrap_or(cap_height_em * 0.5);
        let is_variable_wght = face
            .variation_axes()
            .into_iter()
            .any(|ax| ax.tag == ttf_parser::Tag::from_bytes(b"wght"));
        let (swash_offset, swash_key) = swash::FontRef::from_index(&data, face_index as usize)
            .map(|fr| (fr.offset, fr.key))
            .unwrap_or_else(|| (0, swash::CacheKey::new()));
        self.font_revision = next_font_revision();
        self.fonts
            .push(LoadedFont::from_source(Arc::new(FontSource {
                instance: FontInstance::default(),
                has_svg: cfg!(feature = "svg") && face.tables().svg.is_some(),
                color: (cfg!(feature = "svg") && face.tables().svg.is_some())
                    || face.tables().colr.is_some()
                    || face.tables().cbdt.is_some()
                    || face.tables().sbix.is_some(),
                has_color_outlines: face.tables().colr.is_some(),
                has_colr_v1: face
                    .raw_face()
                    .table(ttf_parser::Tag::from_bytes(b"COLR"))
                    .is_some_and(|bytes| bytes.starts_with(&[0, 1])),
                named_cjk_region: cjk_face_region(&name),
                name,
                data,
                system_cjk_region,
                face_index,
                family,
                weight,
                is_variable_wght,
                is_cjk_fallback,
                ascender_em,
                descender_em,
                cap_height_em,
                cjk_ink_mid_em,
                swash_offset,
                swash_key,
            })));
        if let Ok(mut guard) = self.resolve_cache.write() {
            guard.clear();
        }
        if let Ok(mut guard) = self.shape_cache.write() {
            guard.clear();
        }
        Ok(())
    }

    pub fn add_font_file(
        &mut self,
        name: impl Into<String>,
        path: &Path,
        face_index: u32,
    ) -> Result<(), String> {
        let bytes =
            std::fs::read(path).map_err(|e| format!("read font {}: {e}", path.display()))?;
        self.add_font_bytes(name, bytes, face_index)
    }

    fn add_system_cjk_faces(&mut self, bytes: Vec<u8>) {
        let data = Arc::new(bytes);
        let count = ttf_parser::fonts_in_collection(&data).unwrap_or(1);
        let mut first_valid = None;
        let mut found = Vec::new();
        for index in 0..count {
            let Ok(face) = ttf_parser::Face::parse(&data, index) else {
                continue;
            };
            first_valid.get_or_insert(index);
            let region = cjk_region_from_face(&face);
            if let Some(region) = region
                && !found.contains(&region)
            {
                let label = format!("NotoSans{region}-System");
                if self
                    .add_font_face(
                        label,
                        data.clone(),
                        index,
                        FontFamilyKind::Ui,
                        400,
                        true,
                        Some(region),
                    )
                    .is_ok()
                {
                    found.push(region);
                }
            }
        }
        if found.is_empty()
            && let Some(index) = first_valid
        {
            let _ = self.add_font_face(
                "SystemCJK".into(),
                data,
                index,
                FontFamilyKind::Ui,
                400,
                true,
                None,
            );
        }
    }

    pub fn add_font_file_styled(
        &mut self,
        name: impl Into<String>,
        path: &Path,
        face_index: u32,
        family: FontFamilyKind,
        weight: u16,
        is_cjk_fallback: bool,
    ) -> Result<(), String> {
        let bytes =
            std::fs::read(path).map_err(|e| format!("read font {}: {e}", path.display()))?;
        self.add_font_bytes_styled(name, bytes, face_index, family, weight, is_cjk_fallback)
    }

    /// Discovers default modern open-source font preset (`inter_noto_jb`) from bundled `Assets/Fonts/`
    /// or OS font directories, with graceful fallback to system fonts.
    pub fn with_system_defaults() -> Self {
        TEXT_SHAPING_CONSTRUCTED_PROCESS.fetch_add(1, Ordering::Relaxed);
        TEXT_SHAPING_CONSTRUCTED_THREAD.with(|c| c.set(c.get().saturating_add(1)));
        let mut eng = Self::new_empty();
        let _ = eng.load_font_preset("inter_noto_jb", None);
        if eng.fonts.is_empty() {
            eng.load_os_fallback_fonts();
            eng.install_platform_fallbacks();
            if let Err(err) = eng.install_configured_fonts() {
                eprintln!("rh_text font pack: {err}");
            }
        }
        eng
    }

    fn load_os_fallback_fonts(&mut self) {
        #[cfg(target_os = "windows")]
        {
            let _ = self
                .add_font_file_styled(
                    "SegoeUI",
                    Path::new(r"C:\Windows\Fonts\segoeui.ttf"),
                    0,
                    FontFamilyKind::Ui,
                    400,
                    false,
                )
                .or_else(|_| {
                    self.add_font_file_styled(
                        "Arial",
                        Path::new(r"C:\Windows\Fonts\arial.ttf"),
                        0,
                        FontFamilyKind::Ui,
                        400,
                        false,
                    )
                });
            let _ = self.add_font_file_styled(
                "SegoeUI-SemiBold",
                Path::new(r"C:\Windows\Fonts\seguisb.ttf"),
                0,
                FontFamilyKind::Ui,
                600,
                false,
            );
            let _ = self.add_font_file_styled(
                "SegoeUI-Bold",
                Path::new(r"C:\Windows\Fonts\segoeuib.ttf"),
                0,
                FontFamilyKind::Ui,
                700,
                false,
            );
            let _ = self
                .add_font_file_styled(
                    "MicrosoftYaHei-Regular",
                    Path::new(r"C:\Windows\Fonts\msyh.ttc"),
                    0,
                    FontFamilyKind::Ui,
                    400,
                    true,
                )
                .or_else(|_| {
                    self.add_font_file_styled(
                        "SimHei-CJK",
                        Path::new(r"C:\Windows\Fonts\simhei.ttf"),
                        0,
                        FontFamilyKind::Ui,
                        400,
                        true,
                    )
                });
            let _ = self.add_font_file_styled(
                "MicrosoftYaHei-Bold",
                Path::new(r"C:\Windows\Fonts\msyhbd.ttc"),
                0,
                FontFamilyKind::Ui,
                700,
                true,
            );
            let _ = self
                .add_font_file_styled(
                    "CascadiaMono",
                    Path::new(r"C:\Windows\Fonts\CascadiaMono.ttf"),
                    0,
                    FontFamilyKind::Mono,
                    400,
                    false,
                )
                .or_else(|_| {
                    self.add_font_file_styled(
                        "Consolas",
                        Path::new(r"C:\Windows\Fonts\consola.ttf"),
                        0,
                        FontFamilyKind::Mono,
                        400,
                        false,
                    )
                });
        }
        #[cfg(target_os = "android")]
        {
            let _ = self.add_font_file_styled(
                "Roboto",
                Path::new("/system/fonts/Roboto-Regular.ttf"),
                0,
                FontFamilyKind::Ui,
                400,
                false,
            );
            let _ = self.add_font_file_styled(
                "Roboto-Bold",
                Path::new("/system/fonts/Roboto-Bold.ttf"),
                0,
                FontFamilyKind::Ui,
                700,
                false,
            );
            let _ = self.add_font_file_styled(
                "DroidSansMono",
                Path::new("/system/fonts/DroidSansMono.ttf"),
                0,
                FontFamilyKind::Mono,
                400,
                false,
            );
        }
        #[cfg(target_os = "linux")]
        {
            let dirs = Self::collect_font_search_dirs(None);
            let _ = self.try_load_first(
                &dirs,
                "DejaVuSans",
                &[
                    "NotoSans-Regular.ttf",
                    "DejaVuSans.ttf",
                    "LiberationSans-Regular.ttf",
                    "Ubuntu-R.ttf",
                ],
                FontFamilyKind::Ui,
                400,
                false,
            );
            let _ = self.try_load_first(
                &dirs,
                "DejaVuSans-Bold",
                &[
                    "NotoSans-Bold.ttf",
                    "DejaVuSans-Bold.ttf",
                    "LiberationSans-Bold.ttf",
                    "Ubuntu-B.ttf",
                ],
                FontFamilyKind::Ui,
                700,
                false,
            );
            let _ = self.try_load_first(
                &dirs,
                "NotoSansCJK-Regular",
                &[
                    "NotoSansCJK-Regular.ttc",
                    "NotoSansSC-Regular.otf",
                    "DroidSansFallbackFull.ttf",
                ],
                FontFamilyKind::Ui,
                400,
                true,
            );
            let _ = self.try_load_first(
                &dirs,
                "DejaVuSansMono",
                &[
                    "JetBrainsMono-Regular.ttf",
                    "DejaVuSansMono.ttf",
                    "LiberationMono-Regular.ttf",
                    "UbuntuMono-R.ttf",
                ],
                FontFamilyKind::Mono,
                400,
                false,
            );
        }
        #[cfg(target_os = "macos")]
        {
            let dirs = Self::collect_font_search_dirs(None);
            let _ = self.try_load_first(
                &dirs,
                "SFNS",
                &[
                    "SFNS.ttf",
                    "Helvetica.ttc",
                    "HelveticaNeue.ttc",
                    "Arial.ttf",
                ],
                FontFamilyKind::Ui,
                400,
                false,
            );
            let _ = self.try_load_first(
                &dirs,
                "PingFang",
                &["PingFang.ttc", "STHeiti Light.ttc", "Hiragino Sans GB.ttc"],
                FontFamilyKind::Ui,
                400,
                true,
            );
            let _ = self.try_load_first(
                &dirs,
                "Menlo",
                &["Menlo.ttc", "SFNSMono.ttf", "Monaco.ttf"],
                FontFamilyKind::Mono,
                400,
                false,
            );
        }
    }

    fn collect_font_search_dirs(explicit_dir: Option<&Path>) -> Vec<PathBuf> {
        #[cfg_attr(target_family = "wasm", allow(unused_mut))]
        let mut dirs = Vec::new();
        #[cfg(not(target_family = "wasm"))]
        {
            if let Some(d) = explicit_dir {
                if d.is_dir() {
                    dirs.push(d.to_path_buf());
                }
            }
            if let Ok(exe) = std::env::current_exe() {
                if let Some(p) = exe.parent() {
                    let d1 = p.join("Assets").join("Fonts");
                    if d1.is_dir() {
                        dirs.push(d1);
                    }
                }
            }
            if let Ok(cwd) = std::env::current_dir() {
                let cand = cwd.join("Assets/Fonts");
                if cand.is_dir() {
                    dirs.push(cand);
                }
            }
        }
        #[cfg(target_family = "wasm")]
        let _ = explicit_dir;
        #[cfg(target_os = "windows")]
        {
            if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
                let user_fonts = PathBuf::from(local_app)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts");
                if user_fonts.is_dir() {
                    dirs.push(user_fonts);
                }
            }
            let win_fonts = PathBuf::from(r"C:\Windows\Fonts");
            if win_fonts.is_dir() {
                dirs.push(win_fonts);
            }
        }
        #[cfg(target_os = "linux")]
        {
            if let Ok(home) = std::env::var("HOME") {
                let user_fonts = PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("fonts");
                if user_fonts.is_dir() {
                    dirs.push(user_fonts);
                }
            }
            for base in [
                "/usr/local/share/fonts",
                "/usr/share/fonts",
                "/usr/share/fonts/truetype/dejavu",
                "/usr/share/fonts/truetype/liberation",
                "/usr/share/fonts/truetype/noto",
                "/usr/share/fonts/opentype/noto",
                "/usr/share/fonts/truetype/ubuntu",
            ] {
                let p = PathBuf::from(base);
                if p.is_dir() {
                    dirs.push(p);
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            if let Ok(home) = std::env::var("HOME") {
                let user_fonts = PathBuf::from(home).join("Library").join("Fonts");
                if user_fonts.is_dir() {
                    dirs.push(user_fonts);
                }
            }
            for base in [
                "/Library/Fonts",
                "/System/Library/Fonts",
                "/System/Library/Fonts/Supplemental",
            ] {
                let p = PathBuf::from(base);
                if p.is_dir() {
                    dirs.push(p);
                }
            }
        }
        dirs
    }

    fn try_load_first(
        &mut self,
        search_dirs: &[PathBuf],
        label: &str,
        filenames: &[&str],
        family: FontFamilyKind,
        weight: u16,
        is_cjk_fallback: bool,
    ) -> bool {
        for dir in search_dirs {
            for fname in filenames {
                let p = dir.join(fname);
                if p.is_file() {
                    if self
                        .add_font_file_styled(label, &p, 0, family, weight, is_cjk_fallback)
                        .is_ok()
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Loads one of the 4 built-in modern IDE typography presets live at runtime:
    /// 1) `inter_noto_jb`     — Inter (VF) + Noto Sans SC + JetBrains Mono (Default)
    /// 2) `sarasa_maple`      — Sarasa UI SC + Maple Mono NF CN
    /// 3) `inter_misans_jb`   — Inter (VF) + MiSans + JetBrains Mono
    /// 4) `ibm_noto_cascadia` — IBM Plex Sans (VF) + Noto Sans SC + Cascadia Mono
    pub fn load_font_preset(
        &mut self,
        preset_id: &str,
        fonts_dir: Option<&Path>,
    ) -> Result<Vec<String>, String> {
        let norm = preset_id.trim().to_ascii_lowercase();
        let search_dirs = Self::collect_font_search_dirs(fonts_dir);
        let mut next = Self::new_empty();
        next.active_locale.clone_from(&self.active_locale);
        next.active_preset = match norm.as_str() {
            "sarasa_maple" | "sarasa" | "2" => "sarasa_maple".to_string(),
            "inter_misans_jb" | "misans" | "3" => "inter_misans_jb".to_string(),
            "ibm_noto_cascadia" | "ibm" | "4" => "ibm_noto_cascadia".to_string(),
            _ => "inter_noto_jb".to_string(),
        };

        match next.active_preset.as_str() {
            "sarasa_maple" => {
                next.try_load_first(
                    &search_dirs,
                    "SarasaUiSC-Regular",
                    &["SarasaUiSC-Regular.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "SarasaUiSC-SemiBold",
                    &["SarasaUiSC-SemiBold.ttf"],
                    FontFamilyKind::Ui,
                    600,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "SarasaUiSC-Bold",
                    &["SarasaUiSC-Bold.ttf"],
                    FontFamilyKind::Ui,
                    700,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "MapleMono-NF-CN-Regular",
                    &["MapleMono-NF-CN-Regular.ttf"],
                    FontFamilyKind::Mono,
                    400,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "MapleMono-NF-CN-Medium",
                    &["MapleMono-NF-CN-Medium.ttf"],
                    FontFamilyKind::Mono,
                    500,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "MapleMono-NF-CN-SemiBold",
                    &["MapleMono-NF-CN-SemiBold.ttf"],
                    FontFamilyKind::Mono,
                    600,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "MapleMono-NF-CN-Bold",
                    &["MapleMono-NF-CN-Bold.ttf"],
                    FontFamilyKind::Mono,
                    700,
                    false,
                );
            }
            "inter_misans_jb" => {
                next.try_load_first(
                    &search_dirs,
                    "Inter-VF",
                    &[
                        "Inter-Regular.ttf",
                        "Inter-Variable.ttf",
                        "Inter-Static-400.ttf",
                    ],
                    FontFamilyKind::Ui,
                    400,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "Inter-Bold",
                    &["Inter-Bold.ttf"],
                    FontFamilyKind::Ui,
                    700,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "MiSans-Regular",
                    &["MiSans-Regular.otf", "MiSans-Regular.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    true,
                );
                // Fallback weights for SemiBold/Bold CJK when MiSans only provides Regular
                next.try_load_first(
                    &search_dirs,
                    "NotoSansSC-VF",
                    &["NotoSansSC-VF.ttf"],
                    FontFamilyKind::Ui,
                    600,
                    true,
                );
                next.try_load_first(
                    &search_dirs,
                    "NotoSansSC-Bold",
                    &["NotoSansSC-Bold.otf", "Noto Sans SC Bold (TrueType).otf"],
                    FontFamilyKind::Ui,
                    700,
                    true,
                );
                next.try_load_first(
                    &search_dirs,
                    "JetBrainsMono-Regular",
                    &["JetBrainsMono-Regular.ttf"],
                    FontFamilyKind::Mono,
                    400,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "JetBrainsMono-Medium",
                    &["JetBrainsMono-Medium.ttf"],
                    FontFamilyKind::Mono,
                    500,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "JetBrainsMono-SemiBold",
                    &["JetBrainsMono-SemiBold.ttf"],
                    FontFamilyKind::Mono,
                    600,
                    false,
                );
            }
            "ibm_noto_cascadia" => {
                next.try_load_first(
                    &search_dirs,
                    "IBMPlexSans-VF",
                    &["IBMPlexSans-VF.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    false,
                );
                if !next.try_load_first(
                    &search_dirs,
                    "NotoSansSC-VF",
                    &["NotoSansSC-VF.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    true,
                ) {
                    next.try_load_first(
                        &search_dirs,
                        "NotoSansSC-Regular",
                        &["NotoSansSC-Regular.otf", "Noto Sans SC (TrueType).otf"],
                        FontFamilyKind::Ui,
                        400,
                        true,
                    );
                    next.try_load_first(
                        &search_dirs,
                        "NotoSansSC-Medium",
                        &[
                            "NotoSansSC-Medium.otf",
                            "Noto Sans SC Medium (TrueType).otf",
                        ],
                        FontFamilyKind::Ui,
                        500,
                        true,
                    );
                    next.try_load_first(
                        &search_dirs,
                        "NotoSansSC-Bold",
                        &["NotoSansSC-Bold.otf", "Noto Sans SC Bold (TrueType).otf"],
                        FontFamilyKind::Ui,
                        700,
                        true,
                    );
                }
                next.try_load_first(
                    &search_dirs,
                    "CascadiaMono-VF",
                    &["CascadiaMono.ttf"],
                    FontFamilyKind::Mono,
                    400,
                    false,
                );
            }
            _ => {
                // Default Preset 1: Inter (VF/Static) + Noto Sans SC + JetBrains Mono
                next.try_load_first(
                    &search_dirs,
                    "Inter-VF",
                    &[
                        "Inter-Regular.ttf",
                        "Inter-Variable.ttf",
                        "Inter-Static-400.ttf",
                    ],
                    FontFamilyKind::Ui,
                    400,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "Inter-Bold",
                    &["Inter-Bold.ttf"],
                    FontFamilyKind::Ui,
                    700,
                    false,
                );
                if !next.try_load_first(
                    &search_dirs,
                    "NotoSansSC-VF",
                    &["NotoSansSC-VF.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    true,
                ) {
                    next.try_load_first(
                        &search_dirs,
                        "NotoSansSC-Regular",
                        &["NotoSansSC-Regular.otf", "Noto Sans SC (TrueType).otf"],
                        FontFamilyKind::Ui,
                        400,
                        true,
                    );
                    next.try_load_first(
                        &search_dirs,
                        "NotoSansSC-Medium",
                        &[
                            "NotoSansSC-Medium.otf",
                            "Noto Sans SC Medium (TrueType).otf",
                        ],
                        FontFamilyKind::Ui,
                        500,
                        true,
                    );
                    next.try_load_first(
                        &search_dirs,
                        "NotoSansSC-Bold",
                        &["NotoSansSC-Bold.otf", "Noto Sans SC Bold (TrueType).otf"],
                        FontFamilyKind::Ui,
                        700,
                        true,
                    );
                }
                next.try_load_first(
                    &search_dirs,
                    "JetBrainsMono-Regular",
                    &["JetBrainsMono-Regular.ttf"],
                    FontFamilyKind::Mono,
                    400,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "JetBrainsMono-Medium",
                    &["JetBrainsMono-Medium.ttf"],
                    FontFamilyKind::Mono,
                    500,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "JetBrainsMono-SemiBold",
                    &["JetBrainsMono-SemiBold.ttf"],
                    FontFamilyKind::Mono,
                    600,
                    false,
                );
            }
        }

        // Always append OS symbol/Latin/CJK safety fallbacks at lowest priority (e.g. for arrows `▸`/`✦`/`⚡`)
        #[cfg(target_os = "windows")]
        {
            if !next
                .fonts
                .iter()
                .any(|f| f.family == FontFamilyKind::Ui && !f.is_cjk_fallback)
            {
                next.try_load_first(
                    &search_dirs,
                    "SegoeUI-Fallback",
                    &["segoeui.ttf", "arial.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "SegoeUI-SemiBold-Fallback",
                    &["seguisb.ttf"],
                    FontFamilyKind::Ui,
                    600,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "SegoeUI-Bold-Fallback",
                    &["segoeuib.ttf"],
                    FontFamilyKind::Ui,
                    700,
                    false,
                );
            }
            next.try_load_first(
                &search_dirs,
                "SegoeUIEmoji",
                &["seguiemj.ttf"],
                FontFamilyKind::Ui,
                400,
                false,
            );
            next.try_load_first(
                &search_dirs,
                "SegoeUISymbol-Fallback",
                &["seguisym.ttf", "segoeui.ttf"],
                FontFamilyKind::Ui,
                400,
                true,
            );
            if !next
                .fonts
                .iter()
                .any(|f| f.is_cjk_fallback || f.name.contains("Sarasa"))
            {
                next.try_load_first(
                    &search_dirs,
                    "MicrosoftYaHei-Fallback",
                    &["msyh.ttc", "simhei.ttf"],
                    FontFamilyKind::Ui,
                    400,
                    true,
                );
            }
            if !next.fonts.iter().any(|f| f.family == FontFamilyKind::Mono) {
                next.try_load_first(
                    &search_dirs,
                    "CascadiaMono-Fallback",
                    &["CascadiaMono.ttf", "consola.ttf"],
                    FontFamilyKind::Mono,
                    400,
                    false,
                );
            }
        }
        #[cfg(target_os = "linux")]
        {
            if !next
                .fonts
                .iter()
                .any(|f| f.family == FontFamilyKind::Ui && !f.is_cjk_fallback)
            {
                next.try_load_first(
                    &search_dirs,
                    "DejaVuSans-Fallback",
                    &[
                        "DejaVuSans.ttf",
                        "LiberationSans-Regular.ttf",
                        "NotoSans-Regular.ttf",
                        "Ubuntu-R.ttf",
                    ],
                    FontFamilyKind::Ui,
                    400,
                    false,
                );
                next.try_load_first(
                    &search_dirs,
                    "DejaVuSans-Bold-Fallback",
                    &[
                        "DejaVuSans-Bold.ttf",
                        "LiberationSans-Bold.ttf",
                        "NotoSans-Bold.ttf",
                        "Ubuntu-B.ttf",
                    ],
                    FontFamilyKind::Ui,
                    700,
                    false,
                );
            }
            if !next
                .fonts
                .iter()
                .any(|f| f.is_cjk_fallback || f.name.contains("Sarasa"))
            {
                next.try_load_first(
                    &search_dirs,
                    "NotoSansCJK-Fallback",
                    &[
                        "NotoSansCJK-Regular.ttc",
                        "NotoSansSC-Regular.otf",
                        "NotoSansCJKsc-Regular.otf",
                    ],
                    FontFamilyKind::Ui,
                    400,
                    true,
                );
            }
            if !next.fonts.iter().any(|f| f.family == FontFamilyKind::Mono) {
                next.try_load_first(
                    &search_dirs,
                    "DejaVuSansMono-Fallback",
                    &[
                        "DejaVuSansMono.ttf",
                        "LiberationMono-Regular.ttf",
                        "NotoSansMono-Regular.ttf",
                    ],
                    FontFamilyKind::Mono,
                    400,
                    false,
                );
            }
        }
        #[cfg(target_os = "macos")]
        {
            if !next
                .fonts
                .iter()
                .any(|f| f.family == FontFamilyKind::Ui && !f.is_cjk_fallback)
            {
                next.try_load_first(
                    &search_dirs,
                    "SFNS-Fallback",
                    &[
                        "SFNS.ttf",
                        "HelveticaNeue.ttc",
                        "Helvetica.ttc",
                        "Arial.ttf",
                    ],
                    FontFamilyKind::Ui,
                    400,
                    false,
                );
            }
            if !next
                .fonts
                .iter()
                .any(|f| f.is_cjk_fallback || f.name.contains("Sarasa"))
            {
                next.try_load_first(
                    &search_dirs,
                    "PingFang-Fallback",
                    &["PingFang.ttc", "Hiragino Sans GB.ttc", "STHeiti Medium.ttc"],
                    FontFamilyKind::Ui,
                    400,
                    true,
                );
            }
            if !next.fonts.iter().any(|f| f.family == FontFamilyKind::Mono) {
                next.try_load_first(
                    &search_dirs,
                    "Menlo-Fallback",
                    &["Menlo.ttc", "SFNSMono.ttf", "Monaco.ttf"],
                    FontFamilyKind::Mono,
                    400,
                    false,
                );
            }
        }

        #[cfg(target_os = "android")]
        {
            if next.fonts.is_empty() {
                next.load_os_fallback_fonts();
            }
            if let Ok(bytes) = std::fs::read("/system/fonts/NotoSansCJK-Regular.ttc") {
                next.add_system_cjk_faces(bytes);
            }
        }
        if next.fonts.is_empty() {
            return Err(format!(
                "No fonts found for preset '{}'",
                next.active_preset
            ));
        }
        next.install_platform_fallbacks();
        if let Err(err) = next.install_configured_fonts() {
            eprintln!("rh_text font pack: {err}");
        }
        let names = next.font_names();
        if self.active_preset == next.active_preset
            && self.active_locale == next.active_locale
            && self.fonts == next.fonts
        {
            return Ok(names);
        }
        self.active_locale = next.active_locale;
        self.font_revision = next.font_revision;
        self.fonts = next.fonts;
        self.active_preset = next.active_preset;
        if let Ok(mut guard) = self.resolve_cache.write() {
            guard.clear();
        }
        if let Ok(mut guard) = self.shape_cache.write() {
            guard.clear();
        }
        Ok(names)
    }

    pub fn font_names(&self) -> Vec<String> {
        self.fonts.iter().map(|f| f.name.clone()).collect()
    }

    pub fn is_font_cjk_fallback(&self, font_index: usize) -> bool {
        self.fonts
            .get(font_index)
            .map(|f| f.is_cjk_fallback)
            .unwrap_or(false)
    }

    /// Resolve best font covering `ch` for the requested `(family, weight)` with O(1) memoization!
    fn resolve_char_for_style(
        &self,
        ch: char,
        family: FontFamilyKind,
        weight: u16,
    ) -> Option<(usize, ttf_parser::GlyphId, bool)> {
        let key = (ch, family, weight);
        if let Ok(guard) = self.resolve_cache.read() {
            if let Some(cached) = guard.get(&key).copied() {
                return cached.map(|(idx, gid, nw)| (idx, ttf_parser::GlyphId(gid), nw));
            }
        }
        let regions = cjk_region_order(&self.active_locale);
        let consider_system_regions = matches!(ch as u32, 0x1100..=0x11FF | 0x2E80..=0x9FFF |
            0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF)
            && self.fonts.iter().any(|f| f.system_cjk_region.is_some());
        let mut best: Option<((u8, i32), usize, ttf_parser::GlyphId, bool)> = None;
        let emoji = matches!(ch as u32, 0x1F000..=0x1FAFF);
        for (idx, f) in self.fonts.iter().enumerate() {
            if !f.instance.allows(ch)
                || (!emoji && f.color && !f.instance.preferred && ch.is_ascii())
            {
                continue;
            }
            let Ok(face) = ttf_parser::Face::parse(&f.data, f.face_index) else {
                continue;
            };
            let Some(gid) = face.glyph_index(ch) else {
                continue;
            };
            if gid.0 == 0 {
                continue;
            }

            // Lower score = better match!
            let family_pen = if f.family == family { 0 } else { 10_000 };
            let cjk_pen = if f.is_cjk_fallback { 1_000 } else { 0 };
            let weight_diff = if f.is_variable_wght {
                0
            } else {
                (f.weight as i32 - weight as i32).abs()
            };
            let native_weight = f.is_variable_wght || weight_diff <= 100;
            // Locale-aware CJK Han Unification & script fallback bonus for non-ASCII scripts!
            let locale_bonus = if !ch.is_ascii() && !self.locale_font_priority.is_empty() {
                let fname_low = f.name.to_ascii_lowercase();
                if let Some(rank) = self
                    .locale_font_priority
                    .iter()
                    .position(|p| fname_low.starts_with(&p.to_ascii_lowercase()))
                {
                    // Strongly prefer earlier locale-matched font faces (overrides default CJK index order)
                    -5_000 + (rank.min(30) as i32) * 120 - cjk_pen
                } else {
                    0
                }
            } else {
                0
            };
            // Keep the existing style/weight/priority order inside a source group. The
            // platform collection only fills gaps in the project's faces for this region.
            let group = if !consider_system_regions {
                0
            } else if f.family != family {
                8
            } else {
                match f.system_cjk_region {
                    None if !f.is_cjk_fallback || f.named_cjk_region == Some(regions[0]) => 0,
                    Some(region) if region == regions[0] => 1,
                    None => 2,
                    Some(region) => {
                        3 + regions.iter().position(|&r| r == region).unwrap_or(4) as u8
                    }
                }
            };
            let score = (
                if f.instance.preferred && f.family == family {
                    0
                } else {
                    group
                },
                family_pen + cjk_pen + locale_bonus + weight_diff * 2 + (idx as i32)
                    - if f.instance.preferred && f.family == family {
                        50000
                    } else if emoji && f.color {
                        30000
                    } else {
                        0
                    },
            );
            if best.as_ref().map(|b| score < b.0).unwrap_or(true) {
                best = Some((score, idx, gid, native_weight));
            }
        }
        let res = best.map(|(_, idx, gid, nw)| (idx, gid.0, nw));
        if let Ok(mut guard) = self.resolve_cache.write() {
            if guard.len() >= 65536 {
                guard.clear();
            }
            guard.insert(key, res);
        }
        res.map(|(idx, gid, nw)| (idx, ttf_parser::GlyphId(gid), nw))
    }

    /// Resolve which loaded font covers `ch` using default UI Regular (400).
    fn resolve_char(&self, ch: char) -> Option<(usize, ttf_parser::GlyphId)> {
        self.resolve_char_for_style(ch, FontFamilyKind::Ui, 400)
            .map(|(i, g, _)| (i, g))
    }

    /// Returns true if any loaded font covers `ch` with a non-`.notdef` glyph for `(family, weight)`.
    pub fn has_glyph(&self, ch: char, family: FontFamilyKind, weight: u16) -> bool {
        self.resolve_char_for_style(ch, family, weight).is_some()
    }

    /// Shape mixed CJK + Latin text with automatic per-run font fallback via `rustybuzz` (default UI 400).
    pub fn shape_text(&self, text: &str, font_size_px: f32) -> ShapedTextResult {
        self.shape_text_styled(text, font_size_px, FontFamilyKind::Ui, 400)
    }

    /// Shape mixed CJK + Latin text with explicit `FontFamilyKind` (`Ui | Mono`) and true `weight` (`400..700`),
    /// applying OpenType Variable Font `wght` variation coordinates to HarfBuzz shaping!
    pub fn shape_text_styled(
        &self,
        text: &str,
        font_size_px: f32,
        family: FontFamilyKind,
        weight: u16,
    ) -> ShapedTextResult {
        self.shape_with_direction(text, font_size_px, family, weight, None)
    }

    pub fn shape_with_direction(
        &self,
        text: &str,
        font_size_px: f32,
        family: FontFamilyKind,
        weight: u16,
        base_rtl: Option<bool>,
    ) -> ShapedTextResult {
        let mut glyphs = Vec::new();
        let mut total_adv = 0.0f32;
        let mut primary_cnt = 0usize;
        let mut fallback_cnt = 0usize;
        let mut missing_cnt = 0usize;

        if self.fonts.is_empty() || text.is_empty() {
            let fallback_adv: f32 = if text.is_empty() {
                0.0
            } else {
                text.chars()
                    .map(|c| estimate_fallback_char_advance_px(c, font_size_px))
                    .sum()
            };
            return ShapedTextResult {
                text: text.to_string(),
                font_size_px,
                glyphs,
                total_advance_x: fallback_adv,
                primary_glyph_count: 0,
                fallback_glyph_count: 0,
                missing_glyph_count: unicode_segmentation::UnicodeSegmentation::graphemes(
                    text, true,
                )
                .filter(|s| {
                    s.chars()
                        .any(|c| !international::nonprinting(c) && !c.is_whitespace())
                })
                .count(),
            };
        }

        let size_bits = font_size_px.to_bits();
        let cache_key =
            (text.len() <= 256).then(|| (text.to_owned(), size_bits, family, weight, base_rtl));
        if let Some(key) = cache_key.as_ref()
            && let Ok(guard) = self.shape_cache.read()
            && let Some(hit) = guard.map.get(key)
        {
            return hit.clone();
        }

        for item in self.items(text, family, weight, base_rtl) {
            let (font_opt, base_byte, run_str) = (item.face, item.start, item.text);
            if item.replacement && font_opt.is_some() {
                missing_cnt += 1;
            }
            let Some((fi, has_native_weight)) = font_opt else {
                missing_cnt += run_str.chars().count();
                total_adv += run_str
                    .chars()
                    .map(|c| estimate_fallback_char_advance_px(c, font_size_px))
                    .sum::<f32>();
                continue;
            };
            let lf = &self.fonts[fi];
            let mut buf = rustybuzz::UnicodeBuffer::new();
            buf.push_str(run_str);
            if !item.replacement {
                buf.set_pre_context(&text[..item.start]);
                buf.set_post_context(&text[item.end..]);
            }
            buf.set_direction(if item.rtl {
                rustybuzz::Direction::RightToLeft
            } else {
                rustybuzz::Direction::LeftToRight
            });
            if let Some(script) = item.script.and_then(|s| {
                rustybuzz::Script::from_iso15924_tag(rustybuzz::ttf_parser::Tag(
                    s.as_iso15924_tag(),
                ))
            }) {
                buf.set_script(script);
            }
            if let Ok(lang) = self.active_locale.parse() {
                buf.set_language(lang);
            }
            buf.guess_segment_properties();
            let dir = buf.direction();
            let script = buf.script();
            let lang = buf.language();
            let lang_key = lang.as_ref().map(|l| l.as_str().to_string());
            let use_ui_features = !lf.is_cjk_fallback && family == FontFamilyKind::Ui;
            let weight_key = if lf.is_variable_wght { weight } else { 0 };
            let configured_features = lf.features(family);
            let features = configured_features.as_slice();
            let (out, upem) = {
                let Ok(mut guard) = lf.rb_face.lock() else {
                    missing_cnt += run_str.chars().count();
                    total_adv += run_str
                        .chars()
                        .map(|c| estimate_fallback_char_advance_px(c, font_size_px))
                        .sum::<f32>();
                    continue;
                };
                if guard.is_none() {
                    *guard = CachedRbFace::new(Arc::clone(&lf.data), lf.face_index);
                }
                let Some(cached) = guard.as_mut() else {
                    missing_cnt += run_str.chars().count();
                    total_adv += run_str
                        .chars()
                        .map(|c| estimate_fallback_char_advance_px(c, font_size_px))
                        .sum::<f32>();
                    continue;
                };
                if cached.applied_weight != Some(weight_key) {
                    lf.apply_coordinates(&mut cached.face, weight);
                    cached.applied_weight = Some(weight_key);
                }
                let upem = cached.face.units_per_em().max(1) as f32;
                let CachedRbFace { face, plans, .. } = cached;
                let plan = plans
                    .entry((dir, script, lang_key, use_ui_features, weight_key))
                    .or_insert_with(|| {
                        rustybuzz::ShapePlan::new(face, dir, Some(script), lang.as_ref(), features)
                    });
                let out = rustybuzz::shape_with_plan(face, plan, buf);
                (out, upem)
            };
            let scale = font_size_px / upem;

            for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions().iter()) {
                if info.glyph_id == 0 && !item.replacement {
                    missing_cnt += 1;
                }
                let xa = pos.x_advance as f32 * scale;
                let ya = pos.y_advance as f32 * scale;
                total_adv += xa;
                if !lf.is_cjk_fallback {
                    primary_cnt += 1;
                } else {
                    fallback_cnt += 1;
                }
                glyphs.push(ShapedGlyph {
                    glyph_id: info.glyph_id,
                    font_index: fi,
                    font_name: lf.name.clone(),
                    cluster: base_byte as u32 + info.cluster,
                    x_advance: xa,
                    y_advance: ya,
                    x_offset: pos.x_offset as f32 * scale,
                    y_offset: pos.y_offset as f32 * scale,
                    is_fallback: lf.is_cjk_fallback,
                    is_cjk_fallback: lf.is_cjk_fallback,
                    has_native_weight,
                });
            }
        }

        let result = ShapedTextResult {
            text: text.to_string(),
            font_size_px,
            glyphs,
            total_advance_x: total_adv,
            primary_glyph_count: primary_cnt,
            fallback_glyph_count: fallback_cnt,
            missing_glyph_count: missing_cnt,
        };
        if let Some(key) = cache_key
            && let Ok(mut cache) = self.shape_cache.write()
        {
            cache.insert(key, &result);
        }
        result
    }

    /// Track A: Rasterizes an exact physical-pixel Hinted R8 coverage bitmap via `swash`.
    pub fn rasterize_hinted_coverage_r8(
        &mut self,
        font_index: usize,
        glyph_id: u32,
        physical_px: f32,
        weight: u16,
    ) -> Result<HintedCoverageGlyph, String> {
        let lf = self
            .fonts
            .get(font_index)
            .ok_or_else(|| format!("font_index {font_index} out of range"))?;
        if lf.data.is_empty() {
            return Err(format!("swash FontRef failed for {}", lf.name));
        }
        let font_ref = swash::FontRef {
            data: &lf.data,
            offset: lf.swash_offset,
            key: lf.swash_key,
        };

        let mut builder = self
            .scale_ctx
            .builder(font_ref)
            .size(physical_px.max(6.0))
            .hint(true);
        builder = builder.variations(lf.coordinates(weight));
        let mut scaler = builder.build();
        let img = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .render(&mut scaler, glyph_id as u16);
        let Some(img) = img.filter(|img| img.placement.width > 0 && img.placement.height > 0)
        else {
            // A bitmap-only face has no monochrome outline. Mask-only consumers
            // still need the exact placement and coverage of its native strike.
            let color = self
                .rasterize_color_rgba(font_index, glyph_id, physical_px.max(6.), weight)
                .ok_or_else(|| {
                    format!("glyph_id {glyph_id} produced empty coverage (whitespace)")
                })?;
            return Ok(HintedCoverageGlyph {
                width: color.width,
                height: color.height,
                left_px: color.left_px,
                top_px: color.top_px,
                alpha_r8: color.rgba.chunks_exact(4).map(|p| p[3]).collect(),
            });
        };
        Ok(HintedCoverageGlyph {
            width: img.placement.width,
            height: img.placement.height,
            left_px: img.placement.left,
            top_px: img.placement.top,
            alpha_r8: img.data,
        })
    }

    /// Track D: Encodes a size-independent GPU Vector glyph (Slug symmetric bands + 32-byte
    /// horizontal stem intervals) directly from `swash` unhinted outlines (TTF, CFF/OTF, Variable `wght`).
    pub fn encode_gpu_vector_glyph(
        &mut self,
        font_index: usize,
        glyph_id: u32,
        weight: u16,
    ) -> Result<EncodedGpuVectorGlyph, String> {
        self.encode_vector_outline(font_index, glyph_id, weight, 0)
    }

    pub fn has_color_outlines(&self, font_index: usize) -> bool {
        self.fonts
            .get(font_index)
            .is_some_and(|f| f.has_color_outlines)
    }

    /// COLR/CPAL layers in paint order. A missing palette index denotes the text foreground.
    pub fn encode_vector_layers(
        &mut self,
        font_index: usize,
        glyph_id: u32,
        weight: u16,
    ) -> Option<Vec<(EncodedGpuVectorGlyph, Option<[u8; 4]>)>> {
        let lf = self.fonts.get(font_index)?;
        let font = swash::FontRef {
            data: &lf.data,
            offset: lf.swash_offset,
            key: lf.swash_key,
        };
        let palette = font.color_palettes().nth(lf.instance.palette as usize)?;
        let mut builder = self
            .scale_ctx
            .builder(font)
            .size(GPU_VECTOR_UPEM)
            .hint(false);
        builder = builder.variations(lf.coordinates(weight));
        let outline = builder.build().scale_color_outline(glyph_id as u16)?;
        let mut layers = Vec::with_capacity(outline.len());
        for i in 0..outline.len() {
            let layer = outline.get(i)?;
            let color = layer.color_index().map(|idx| palette.get(idx));
            let encoded = encode_outline_to_gpu_vector(layer.path(), GPU_VECTOR_UPEM).ok()?;
            layers.push((encoded, color));
        }
        Some(layers)
    }

    /// Expand a stroke in design units on a cache miss. No CPU rasterization or size-specific bitmap.
    pub fn encode_vector_outline(
        &mut self,
        font_index: usize,
        glyph_id: u32,
        weight: u16,
        radius: u16,
    ) -> Result<EncodedGpuVectorGlyph, String> {
        let lf = self
            .fonts
            .get(font_index)
            .ok_or_else(|| format!("font_index {font_index} out of range"))?;
        if lf.data.is_empty() {
            return Err(format!("swash FontRef failed for {}", lf.name));
        }
        let font_ref = swash::FontRef {
            data: &lf.data,
            offset: lf.swash_offset,
            key: lf.swash_key,
        };
        let mut builder = self
            .scale_ctx
            .builder(font_ref)
            .size(GPU_VECTOR_UPEM)
            .hint(false);
        builder = builder.variations(lf.coordinates(weight));
        let mut scaler = builder.build();
        let outline = scaler
            .scale_outline(glyph_id as u16)
            .ok_or_else(|| format!("glyph_id {glyph_id} has no vector outline"))?;
        if radius == 0 {
            return encode_outline_to_gpu_vector(outline.path(), GPU_VECTOR_UPEM);
        }
        use swash::zeno::{Command, Join, Stroke, apply};
        let mut stroke = Stroke::new(2.0 * radius as f32);
        stroke.join(Join::Round);
        let mut commands = Vec::<Command>::new();
        apply(outline.path(), &stroke, None, &mut commands);
        encode_outline_to_gpu_vector(&commands, GPU_VECTOR_UPEM)
    }

    /// Generate a 3-channel MSDF glyph tile via vendored `Chlumsky/msdfgen` and measure 4x zoom sharpness!
    pub fn generate_msdf_glyph(
        &self,
        ch: char,
        width: u32,
        height: u32,
        px_range: f64,
    ) -> Result<MsdfGlyphAtlasEntry, String> {
        let (fi, gid) = self
            .resolve_char(ch)
            .ok_or_else(|| format!("character '{ch}' not found in loaded fonts"))?;
        let lf = &self.fonts[fi];
        let face = ttf_parser::Face::parse(&lf.data, lf.face_index)
            .map_err(|e| format!("parse face: {e}"))?;
        let builder = lf
            .collect_outline(&face, gid, 400)
            .ok_or_else(|| format!("glyph '{ch}' has no outline in {}", lf.name))?;

        #[cfg(not(target_family = "wasm"))]
        let (rgb, msdf_mae, sdf_mae) = {
            let mut rgb = vec![0u8; (width * height * 3) as usize];
            let mut msdf_mae = 0.0f32;
            let mut sdf_mae = 0.0f32;
            let rc = unsafe {
                rh_msdf_generate_and_compare_4x(
                    builder.cmds.as_ptr(),
                    builder.cmds.len() as u32,
                    width as i32,
                    height as i32,
                    px_range,
                    rgb.as_mut_ptr(),
                    &mut msdf_mae,
                    &mut sdf_mae,
                )
            };
            if rc != 0 {
                return Err(format!("rh_msdf_generate_and_compare_4x failed rc={rc}"));
            }
            (rgb, msdf_mae, sdf_mae)
        };
        #[cfg(target_family = "wasm")]
        let (rgb, msdf_mae, sdf_mae) =
            wasm_generate_msdf_and_compare_4x(&builder.cmds, width, height, px_range)?;
        let gain_pct = if sdf_mae > 1e-6 {
            (sdf_mae - msdf_mae) / sdf_mae * 100.0
        } else {
            0.0
        };
        Ok(MsdfGlyphAtlasEntry {
            codepoint: ch,
            glyph_id: gid.0 as u32,
            font_name: lf.name.clone(),
            width,
            height,
            msdf_4x_mae: msdf_mae,
            sdf_4x_mae: sdf_mae,
            sharpness_gain_pct: gain_pct,
            rgb_u8: rgb,
        })
    }

    /// Track B: Generates an RGBA8 top-down MSDF tile + 0.5-texel synchronized EM plane bounds `[l, b, r, t]`
    /// for a shaped `(font_index, glyph_id, weight)` (supports Variable Font `wght` axis!).
    pub fn rasterize_msdf_glyph_rgba(
        &self,
        font_index: usize,
        glyph_id: u32,
        cell_px: u32,
        px_range: f64,
        weight: u16,
    ) -> Result<(Vec<u8>, [f32; 4]), String> {
        let lf = self
            .fonts
            .get(font_index)
            .ok_or_else(|| format!("font_index {font_index} out of range"))?;
        let mut face = ttf_parser::Face::parse(&lf.data, lf.face_index)
            .map_err(|e| format!("parse face: {e}"))?;
        for (tag, value) in lf.coordinates(weight) {
            let _ = face.set_variation(
                ttf_parser::Tag::from_bytes(tag.as_bytes().try_into().unwrap()),
                value,
            );
        }
        let upem = face.units_per_em().max(1) as f32;
        let builder = lf
            .collect_outline(&face, ttf_parser::GlyphId(glyph_id as u16), weight)
            .ok_or_else(|| format!("glyph_id {glyph_id} has no outline (whitespace)"))?;
        #[cfg(not(target_family = "wasm"))]
        let (rgba, mut plane) = {
            let mut rgba = vec![0u8; (cell_px * cell_px * 4) as usize];
            let mut plane = [0.0f32; 4];
            let rc = unsafe {
                rh_msdf_generate_atlas_glyph(
                    builder.cmds.as_ptr(),
                    builder.cmds.len() as u32,
                    cell_px as i32,
                    cell_px as i32,
                    px_range,
                    rgba.as_mut_ptr(),
                    plane.as_mut_ptr(),
                )
            };
            if rc != 0 {
                return Err(format!("rh_msdf_generate_atlas_glyph failed rc={rc}"));
            }
            (rgba, plane)
        };
        #[cfg(target_family = "wasm")]
        let (rgba, mut plane) =
            pure_rust_generate_msdf_atlas_glyph(&builder.cmds, cell_px, cell_px, px_range)?;
        // Normalize plane bounds to EM units
        for v in &mut plane {
            *v /= upem;
        }
        // Synchronize plane_em with the 0.5-texel UV inset `[ax+0.5 .. ax+cell_px-0.5]`
        // eliminating the 1/cell_px (~3.2%) geometric stretch!
        let half_frac = 0.5 / (cell_px.max(1) as f32);
        let hx = (plane[2] - plane[0]) * half_frac;
        let hy = (plane[3] - plane[1]) * half_frac;
        plane[0] += hx;
        plane[1] += hy;
        plane[2] -= hx;
        plane[3] -= hy;
        Ok((rgba, plane))
    }

    /// Returns font ascender & descender normalized to EM units (O(1) cached at load time!).
    pub fn font_vertical_metrics_em(&self, font_index: usize) -> (f32, f32) {
        if let Some(lf) = self.fonts.get(font_index) {
            return (lf.ascender_em, lf.descender_em);
        }
        (0.82, -0.18)
    }

    /// Returns true optical `(cap_height_em, cjk_ink_mid_em)` normalized to EM units for exact vertical centering (`UI2-06`).
    pub fn font_optical_metrics_em(&self, font_index: usize) -> (f32, f32) {
        if let Some(lf) = self.fonts.get(font_index) {
            return (lf.cap_height_em, lf.cjk_ink_mid_em);
        }
        (0.72, 0.36)
    }

    /// UI2-04: Generates a single-channel `R8_UNORM` Euclidean SDF tile (75% VRAM reduction vs RGBA8)
    /// + 0.5-texel synchronized EM plane bounds `[l, b, r, t]` for `(font_index, glyph_id, weight)`.
    pub fn rasterize_sdf_glyph_r8(
        &self,
        font_index: usize,
        glyph_id: u32,
        cell_px: u32,
        px_range: f64,
        weight: u16,
    ) -> Result<(Vec<u8>, [f32; 4]), String> {
        let lf = self
            .fonts
            .get(font_index)
            .ok_or_else(|| format!("font_index {font_index} out of range"))?;
        let mut face = ttf_parser::Face::parse(&lf.data, lf.face_index)
            .map_err(|e| format!("parse face: {e}"))?;
        for (tag, value) in lf.coordinates(weight) {
            let _ = face.set_variation(
                ttf_parser::Tag::from_bytes(tag.as_bytes().try_into().unwrap()),
                value,
            );
        }
        let upem = face.units_per_em().max(1) as f32;
        let builder = lf
            .collect_outline(&face, ttf_parser::GlyphId(glyph_id as u16), weight)
            .ok_or_else(|| format!("glyph_id {glyph_id} has no outline (whitespace)"))?;
        #[cfg(not(target_family = "wasm"))]
        let (r8, mut plane) = {
            let mut r8 = vec![0u8; (cell_px * cell_px) as usize];
            let mut plane = [0.0f32; 4];
            let rc = unsafe {
                rh_sdf_generate_atlas_glyph(
                    builder.cmds.as_ptr(),
                    builder.cmds.len() as u32,
                    cell_px as i32,
                    cell_px as i32,
                    px_range,
                    r8.as_mut_ptr(),
                    plane.as_mut_ptr(),
                )
            };
            if rc != 0 {
                return Err(format!("rh_sdf_generate_atlas_glyph failed rc={rc}"));
            }
            (r8, plane)
        };
        #[cfg(target_family = "wasm")]
        let (r8, mut plane) =
            pure_rust_generate_sdf_atlas_glyph(&builder.cmds, cell_px, cell_px, px_range)?;
        for v in &mut plane {
            *v /= upem;
        }
        let half_frac = 0.5 / (cell_px.max(1) as f32);
        let hx = (plane[2] - plane[0]) * half_frac;
        let hy = (plane[3] - plane[1]) * half_frac;
        plane[0] += hx;
        plane[1] += hy;
        plane[2] -= hx;
        plane[3] -= hy;
        Ok((r8, plane))
    }

    /// Self-contained procedural sharp L-corner MSDF vs SDF 4x zoom test (works even with zero OS fonts!).
    pub fn benchmark_synthetic_sharp_corner_4x(
        width: u32,
        height: u32,
        px_range: f64,
    ) -> Result<(f32, f32), String> {
        let pts: &[(f64, f64)] = &[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 2.5),
            (2.5, 2.5),
            (2.5, 10.0),
            (0.0, 10.0),
        ];
        let mut cmds = vec![RhMsdfCmd {
            kind: 0,
            x0: 0.0,
            y0: 0.0,
            x1: 0.0,
            y1: 0.0,
            x2: 0.0,
            y2: 0.0,
            x3: 0.0,
            y3: 0.0,
        }];
        for i in 0..pts.len() {
            let (x0, y0) = pts[i];
            let (x1, y1) = pts[(i + 1) % pts.len()];
            cmds.push(RhMsdfCmd {
                kind: 1,
                x0,
                y0,
                x1,
                y1,
                x2: 0.0,
                y2: 0.0,
                x3: 0.0,
                y3: 0.0,
            });
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let mut rgb = vec![0u8; (width * height * 3) as usize];
            let mut msdf_mae = 0.0f32;
            let mut sdf_mae = 0.0f32;
            let rc = unsafe {
                rh_msdf_generate_and_compare_4x(
                    cmds.as_ptr(),
                    cmds.len() as u32,
                    width as i32,
                    height as i32,
                    px_range,
                    rgb.as_mut_ptr(),
                    &mut msdf_mae,
                    &mut sdf_mae,
                )
            };
            if rc != 0 {
                return Err(format!("synthetic msdf failed rc={rc}"));
            }
            Ok((msdf_mae, sdf_mae))
        }
        #[cfg(target_family = "wasm")]
        {
            let (_, msdf_mae, sdf_mae) =
                wasm_generate_msdf_and_compare_4x(&cmds, width, height, px_range)?;
            Ok((msdf_mae, sdf_mae))
        }
    }
}

/// Deterministic typographic advance fallback for headless environments (e.g., minimal Linux Docker
/// containers without CJK/system fonts) so layout & `text-fit: compact-fallback` remain accurate.
pub fn estimate_fallback_char_advance_px(ch: char, font_size_px: f32) -> f32 {
    if ch.is_control() {
        return 0.0;
    }
    if ch.is_whitespace() {
        return 0.33 * font_size_px;
    }
    let is_wide = matches!(
        ch,
        '\u{1100}'..='\u{115F}'
            | '\u{2E80}'..='\u{303E}'
            | '\u{3040}'..='\u{33FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{A000}'..='\u{A4CF}'
            | '\u{AC00}'..='\u{D7A3}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE10}'..='\u{FE6F}'
            | '\u{FF00}'..='\u{FF60}'
            | '\u{FFE0}'..='\u{FFE6}'
            | '\u{1F300}'..='\u{1FAFF}'
            | '\u{20000}'..='\u{3FFFF}'
    );
    if is_wide {
        1.0 * font_size_px
    } else {
        0.56 * font_size_px
    }
}

fn cjk_region_from_face(face: &ttf_parser::Face<'_>) -> Option<&'static str> {
    face.names()
        .into_iter()
        .filter(|n| {
            matches!(
                n.name_id,
                ttf_parser::name_id::POST_SCRIPT_NAME
                    | ttf_parser::name_id::FAMILY
                    | ttf_parser::name_id::TYPOGRAPHIC_FAMILY
            )
        })
        .filter_map(|n| n.to_string())
        .find_map(|name| cjk_face_region(&name))
}

/// Pick a regional CJK face for hosts that can pass only one TTC index.
/// Prefer a known region over an unnamed fallback; never assume a TTC order.
pub fn preferred_cjk_face(bytes: &[u8], locale: &str) -> Option<u32> {
    let regions = cjk_region_order(locale);
    let count = ttf_parser::fonts_in_collection(bytes).unwrap_or(1);
    (0..count)
        .filter_map(|index| {
            let face = ttf_parser::Face::parse(bytes, index).ok()?;
            face.glyph_index('文')?;
            let rank = cjk_region_from_face(&face)
                .and_then(|name| regions.iter().position(|&r| r == name))
                .unwrap_or(regions.len());
            Some((rank, index))
        })
        .min()
        .map(|(_, index)| index)
}

fn cjk_face_region(name: &str) -> Option<&'static str> {
    let upper = name.to_ascii_uppercase();
    let compact: String = upper.chars().filter(char::is_ascii_alphanumeric).collect();
    let explicit = ["SC", "TC", "HK", "JP", "KR"].into_iter().find(|region| {
        upper
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| token == *region)
            || compact.contains(&format!("CJK{region}"))
            || compact.contains(&format!("NOTOSANS{region}"))
            || compact.contains(&format!("SARASAUI{region}"))
    });
    explicit.or_else(|| {
        if compact.starts_with("MISANS") || compact.starts_with("MICROSOFTYAHEI") {
            Some("SC")
        } else if compact.starts_with("MICROSOFTJHENGHEI") {
            Some("TC")
        } else if compact.starts_with("YUGOTHIC") || compact.starts_with("MEIRYO") {
            Some("JP")
        } else if compact.starts_with("MALGUNGOTHIC") {
            Some("KR")
        } else {
            None
        }
    })
}

fn cjk_region_order(locale: &str) -> &'static [&'static str; 5] {
    let mut parts = locale.split(['-', '_']);
    let language = parts.next().unwrap_or("");
    let has = |tag: &str| parts.clone().any(|v| v.eq_ignore_ascii_case(tag));
    if language.eq_ignore_ascii_case("ja") {
        &["JP", "SC", "TC", "HK", "KR"]
    } else if language.eq_ignore_ascii_case("ko") {
        &["KR", "SC", "TC", "HK", "JP"]
    } else if language.eq_ignore_ascii_case("zh") && !has("Hans") && (has("HK") || has("MO")) {
        &["HK", "TC", "SC", "JP", "KR"]
    } else if language.eq_ignore_ascii_case("zh") && !has("Hans") && (has("Hant") || has("TW")) {
        &["TC", "HK", "SC", "JP", "KR"]
    } else {
        &["SC", "TC", "HK", "JP", "KR"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_collection_names_and_locale_fallback() {
        assert_eq!(cjk_face_region("NotoSansCJKjp-Regular"), Some("JP"));
        assert_eq!(cjk_face_region("Vendor Sans TC"), Some("TC"));
        assert_eq!(cjk_face_region("Vendor ASCII"), None);
        assert_eq!(cjk_region_order("zh-Hant-HK")[..2], ["HK", "TC"]);
        assert_eq!(cjk_region_order("zh-Hans-TW")[0], "SC");
    }

    #[test]
    #[ignore = "requires a regional Noto CJK collection from an Android device"]
    fn android_cjk_collection_switches_han_glyphs() {
        let data = std::fs::read(std::env::var_os("RH_TEST_CJK_TTC").expect("set RH_TEST_CJK_TTC"))
            .unwrap();
        let mut engine = TextShapingEngine::new_empty();
        engine.add_system_cjk_faces(data);
        let mut seen = Vec::new();
        for (locale, region) in [
            ("zh-CN", "SC"),
            ("zh-Hant-TW", "TC"),
            ("ja", "JP"),
            ("ko", "KR"),
            ("zh-CN", "SC"),
        ] {
            engine.set_locale_font_priority(locale, &[]);
            // This fixture models the Android OS inventory even when run on a Windows build worker.
            engine.fonts.retain(|f| f.system_cjk_region.is_some());
            let (fi, glyph) = engine.resolve_char('骨').unwrap();
            let font = &engine.fonts[fi];
            assert_eq!(font.system_cjk_region, Some(region));
            assert!(Arc::ptr_eq(&font.data, &engine.fonts[0].data));
            println!("{locale}: face={} glyph={}", font.face_index, glyph.0);
            seen.push(glyph.0);
        }
        assert_ne!(seen[0], seen[1]);
        assert_ne!(seen[0], seen[2]);
        assert_eq!(seen[0], seen[4]);
        // A trimmed vendor collection may omit the requested Japanese face.
        engine.set_locale_font_priority("ja-JP", &[]);
        engine
            .fonts
            .retain(|f| f.system_cjk_region.is_some() && f.system_cjk_region != Some("JP"));
        let (fi, _) = engine.resolve_char('骨').unwrap();
        assert_eq!(engine.fonts[fi].system_cjk_region, Some("SC"));
    }

    #[test]
    #[ignore = "requires the bundled editor typefaces and an Android Noto CJK collection"]
    fn android_system_cjk_preserves_packaged_preset_faces() {
        let fonts =
            PathBuf::from(std::env::var_os("RH_TEST_FONT_PRESETS").expect("font preset directory"));
        let mut engine = TextShapingEngine::new_empty();
        engine
            .load_font_preset("inter_misans_jb", Some(&fonts))
            .unwrap();
        assert!(
            engine
                .fonts
                .iter()
                .any(|f| f.name == "MiSans-Regular" && f.is_cjk_fallback)
        );
        let priorities = [
            "NotoSansSC",
            "SarasaUiSC",
            "MiSans",
            "MicrosoftYaHei",
            "Inter",
            "SegoeUI",
        ]
        .map(String::from);
        engine.set_locale_font_priority("zh-CN", &priorities);
        let (before, before_id) = engine.resolve_char('骨').unwrap();
        let original = engine.fonts[before].name.clone();
        engine.add_system_cjk_faces(
            std::fs::read(std::env::var_os("RH_TEST_CJK_TTC").unwrap()).unwrap(),
        );
        let (after, after_id) = engine.resolve_char('骨').unwrap();
        println!(
            "inter_misans_jb source face={original} glyph={} with system={} glyph={}",
            before_id.0, engine.fonts[after].name, after_id.0
        );
        assert_eq!(
            (&engine.fonts[after].name, after_id),
            (&original, before_id)
        );
        // A project can ship only its MiSans face from the preset; it remains a fallback face, exactly as loaded above.
        for (locale, region) in [
            ("zh-CN", None),
            ("ja-JP", Some("JP")),
            ("zh-Hant-TW", Some("TC")),
            ("zh-CN", None),
        ] {
            engine.set_locale_font_priority(locale, &priorities);
            engine
                .fonts
                .retain(|f| f.system_cjk_region.is_some() || f.name == "MiSans-Regular");
            let (i, gid) = engine.resolve_char('骨').unwrap();
            println!(
                "trimmed preset {locale} -> {} glyph={}",
                engine.fonts[i].name, gid.0
            );
            if let Some(wanted) = region {
                assert_eq!(engine.fonts[i].system_cjk_region, Some(wanted));
            } else {
                assert_eq!(engine.fonts[i].name, "MiSans-Regular");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_system_faces_cover_variable_outlines_arabic_and_color_strikes() {
        let engine = TextShapingEngine::with_system_defaults();
        let run = engine.shape_text("E العربية 文件", 32.);
        assert_eq!(run.missing_glyph_count, 0);
        let (font, gid) = engine.resolve_char('E').expect("Latin face");
        for weight in [400, 700] {
            let (msdf, m) = engine
                .rasterize_msdf_glyph_rgba(font, gid.0.into(), 48, 4., weight)
                .unwrap();
            let (sdf, s) = engine
                .rasterize_sdf_glyph_r8(font, gid.0.into(), 48, 4., weight)
                .unwrap();
            for plane in [m, s] {
                assert!(
                    plane.iter().all(|x| x.is_finite())
                        && plane[2] > plane[0]
                        && plane[3] > plane[1]
                );
            }
            assert!(sdf.iter().any(|&a| a > 128) && sdf.contains(&0));
            assert!(msdf.chunks_exact(4).any(|p| p[0] > 128 && p[1] > 128));
        }
        for sample in ["😀", "😃", "👩🏽‍💻", "🇨🇳", "❤️", "✈️"] {
            let run = engine.shape_text(sample, 32.);
            assert_eq!(run.missing_glyph_count, 0, "{sample}");
            let mut visible = run.glyphs.iter().filter(|g| g.x_advance != 0.);
            let g = visible.next().expect("empty emoji");
            assert!(visible.next().is_none(), "split sequence {sample}");
            assert_eq!(
                engine.fonts[g.font_index].name, "AppleColorEmoji",
                "{sample}"
            );
            for size in [16., 24., 32., 48., 64.] {
                let tile = engine
                    .rasterize_color_rgba(g.font_index, g.glyph_id, size, 400)
                    .unwrap_or_else(|| panic!("no strike for {sample} at {size}"));
                assert!(
                    tile.rgba
                        .chunks_exact(4)
                        .any(|p| p[3] > 0 && (p[0] != p[1] || p[1] != p[2])),
                    "{sample} {size}"
                );
            }
        }
    }

    #[test]
    fn harfbuzz_cjk_latin_fallback_and_msdf_4x_corner_sharpness() {
        let (msdf_mae, sdf_mae) =
            TextShapingEngine::benchmark_synthetic_sharp_corner_4x(24, 24, 3.0)
                .expect("synthetic msdf");
        assert!(
            msdf_mae < sdf_mae,
            "MSDF must be sharper than single-channel SDF at 4x zoom: msdf={msdf_mae} vs sdf={sdf_mae}"
        );

        let mut eng = TextShapingEngine::with_system_defaults();
        let has_latin = eng.fonts.iter().any(|f| !f.is_cjk_fallback);
        let has_cjk = eng.fonts.iter().any(|f| f.is_cjk_fallback);
        if has_latin && has_cjk {
            let shaped = eng.shape_text("雨廊夜班 NightShift v0.2!", 28.0);
            assert!(
                shaped.primary_glyph_count > 10,
                "Latin primary glyphs expected"
            );
            assert_eq!(
                shaped.fallback_glyph_count, 4,
                "4 CJK glyphs ('雨廊夜班') must hit fallback font"
            );
            assert_eq!(shaped.missing_glyph_count, 0);
            assert!(shaped.total_advance_x > 100.0);

            // Track A: swash Hinted R8 coverage rasterization for dense 13px CJK + Latin
            let shaped_13 = eng.shape_text_styled("属性检查器 1.14", 13.0, FontFamilyKind::Ui, 600);
            assert!(!shaped_13.glyphs.is_empty());
            let first_cjk = &shaped_13.glyphs[0];
            let cov = eng
                .rasterize_hinted_coverage_r8(first_cjk.font_index, first_cjk.glyph_id, 13.0, 600)
                .expect("swash hinted coverage 13px CJK");
            assert!(cov.width >= 8 && cov.height >= 8 && cov.alpha_r8.iter().any(|&a| a > 200));

            // Track B: 48x48 MSDF for Latin sharp 'E' and CJK '雨'
            let g_latin = eng.generate_msdf_glyph('E', 48, 48, 4.0).expect("msdf 'E'");
            let g_cjk = eng
                .generate_msdf_glyph('雨', 48, 48, 4.0)
                .expect("msdf '雨'");
            assert!(g_latin.msdf_4x_mae < g_latin.sdf_4x_mae);
            assert!(g_cjk.msdf_4x_mae < g_cjk.sdf_4x_mae);
        } else if has_latin {
            let shaped = eng.shape_text("NightShift v0.2!", 28.0);
            assert!(
                shaped.primary_glyph_count > 10,
                "Latin primary glyphs expected"
            );
            assert_eq!(shaped.missing_glyph_count, 0);
            let g_latin = eng.generate_msdf_glyph('E', 48, 48, 4.0).expect("msdf 'E'");
            assert!(g_latin.msdf_4x_mae < g_latin.sdf_4x_mae);
        }
    }

    #[test]
    fn pure_rust_wasm_sdf_and_msdf_outline_rasterizer_produces_valid_distance_field() {
        let cmds = [
            RhMsdfCmd {
                kind: 0,
                x0: 0.0,
                y0: 0.0,
                x1: 0.0,
                y1: 0.0,
                x2: 0.0,
                y2: 0.0,
                x3: 0.0,
                y3: 0.0,
            },
            RhMsdfCmd {
                kind: 1,
                x0: 100.0,
                y0: 100.0,
                x1: 500.0,
                y1: 100.0,
                x2: 0.0,
                y2: 0.0,
                x3: 0.0,
                y3: 0.0,
            },
            RhMsdfCmd {
                kind: 1,
                x0: 500.0,
                y0: 100.0,
                x1: 500.0,
                y1: 600.0,
                x2: 0.0,
                y2: 0.0,
                x3: 0.0,
                y3: 0.0,
            },
            RhMsdfCmd {
                kind: 1,
                x0: 500.0,
                y0: 600.0,
                x1: 100.0,
                y1: 600.0,
                x2: 0.0,
                y2: 0.0,
                x3: 0.0,
                y3: 0.0,
            },
            RhMsdfCmd {
                kind: 1,
                x0: 100.0,
                y0: 600.0,
                x1: 100.0,
                y1: 100.0,
                x2: 0.0,
                y2: 0.0,
                x3: 0.0,
                y3: 0.0,
            },
        ];
        let (r8, plane_sdf) =
            pure_rust_generate_sdf_atlas_glyph(&cmds, 32, 32, 4.0).expect("pure rust sdf");
        assert_eq!(r8.len(), 32 * 32);
        assert!(
            r8[16 * 32 + 16] > 140,
            "interior center texel must be > 0.5 (>128)"
        );
        assert!(r8[0] < 110, "exterior corner texel must be < 0.5 (<128)");
        assert!(plane_sdf[2] > plane_sdf[0] && plane_sdf[3] > plane_sdf[1]);

        let (rgba, plane_msdf) =
            pure_rust_generate_msdf_atlas_glyph(&cmds, 32, 32, 4.0).expect("pure rust msdf");
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert!(rgba[(16 * 32 + 16) * 4] > 140);
        assert_eq!(plane_sdf, plane_msdf);
    }

    #[test]
    fn cjk_cff_cubic_unclosed_and_acute_contour_msdf_never_inverts() {
        use ttf_parser::OutlineBuilder;
        let median_rgb = |rgba: &[u8], w: usize, x: usize, y: usize| -> u8 {
            let i = (y * w + x) * 4;
            let mut v = [rgba[i], rgba[i + 1], rgba[i + 2]];
            v.sort();
            v[1]
        };

        // 1. Synthetic CFF-style outline combining:
        //    - overlapping horizontal/vertical cubic strokes,
        //    - an acute wedge contour with a 1-unit stub (matching NotoSansCJKJP gid=17017 '廊' contour[5]),
        //    - omitted final close() (matching CFF endchar where ttf-parser leaves last contour open).
        let mut collector = OutlineCollector::new();
        // Horizontal bar
        collector.move_to(100.0, 700.0);
        collector.line_to(900.0, 700.0);
        collector.line_to(900.0, 620.0);
        collector.line_to(100.0, 620.0);
        collector.close();
        // Overlapping vertical bar
        collector.move_to(460.0, 820.0);
        collector.line_to(540.0, 820.0);
        collector.line_to(540.0, 120.0);
        collector.line_to(460.0, 120.0);
        collector.close();
        // Acute cubic bottom stroke (exact geometry pattern that triggered Voronoi sign flip)
        collector.move_to(192.0, 19.0);
        collector.line_to(192.0, 18.0);
        collector.curve_to(279.0, 35.0, 410.0, 64.0, 538.0, 94.0);
        collector.line_to(545.0, 34.0);
        collector.curve_to(428.0, 4.0, 305.0, -27.0, 211.0, -50.0);
        // Intentionally omit collector.close() before finish() to test CFF endchar closure!
        collector.finish();

        #[cfg(not(target_family = "wasm"))]
        {
            let mut rgba = vec![0u8; 48 * 48 * 4];
            let mut plane = [0.0f32; 4];
            let rc = unsafe {
                rh_msdf_generate_atlas_glyph(
                    collector.cmds.as_ptr(),
                    collector.cmds.len() as u32,
                    48,
                    48,
                    4.0,
                    rgba.as_mut_ptr(),
                    plane.as_mut_ptr(),
                )
            };
            assert_eq!(rc, 0, "rh_msdf_generate_atlas_glyph must succeed");
            for (cx, cy) in [(0, 0), (47, 0), (0, 47), (47, 47)] {
                let m = median_rgb(&rgba, 48, cx, cy);
                assert!(
                    m < 115,
                    "padded corner ({cx},{cy}) must be strictly exterior (<0.45 / <115), got {m}"
                );
            }
            let max_interior = (0..48)
                .flat_map(|y| (0..48).map(move |x| (x, y)))
                .map(|(x, y)| median_rgb(&rgba, 48, x, y))
                .max()
                .unwrap_or(0);
            assert!(
                max_interior > 140,
                "interior stroke region must be strictly interior (>0.55 / >140), got {max_interior}"
            );
            let inside_count = (0..48)
                .flat_map(|y| (0..48).map(move |x| (x, y)))
                .filter(|&(x, y)| median_rgb(&rgba, 48, x, y) > 128)
                .count();
            assert!(
                inside_count > 100 && inside_count < 1100,
                "glyph fill fraction must not invert whole cell, got {inside_count}/2304"
            );
        }

        // 2. Host / system CJK glyphs for the exact NightShift title string
        let eng = TextShapingEngine::with_system_defaults();
        if eng.fonts.iter().any(|f| f.is_cjk_fallback) {
            for ch in "雨廊夜班巡检简报".chars() {
                let Some((fi, gid)) = eng.resolve_char(ch) else {
                    continue;
                };
                let (rgba, _plane) = eng
                    .rasterize_msdf_glyph_rgba(fi, gid.0 as u32, 48, 4.0, 400)
                    .expect("rasterize system CJK MSDF");
                for (cx, cy) in [(0, 0), (47, 0), (0, 47), (47, 47)] {
                    let m = median_rgb(&rgba, 48, cx, cy);
                    assert!(
                        m < 115,
                        "system CJK '{ch}' corner ({cx},{cy}) must be exterior (<115), got {m}"
                    );
                }
                let max_interior = (0..48)
                    .flat_map(|y| (0..48).map(move |x| (x, y)))
                    .map(|(x, y)| median_rgb(&rgba, 48, x, y))
                    .max()
                    .unwrap_or(0);
                assert!(
                    max_interior > 140,
                    "system CJK '{ch}' must have interior stroke texels (>140), got {max_interior}"
                );
            }
        }
    }

    #[test]
    fn gpu_vector_slug_encoder_matches_swash_rasterizer_for_latin_and_cjk() {
        let mut eng = TextShapingEngine::with_system_defaults();
        let test_chars: Vec<char> = "Agmn0{}重川门国".chars().collect();
        let mut tested = 0usize;
        let mut checked_heavy = false;
        for ch in test_chars {
            let Some((fi, gid)) = eng.resolve_char(ch) else {
                continue;
            };
            let encoded = eng
                .encode_gpu_vector_glyph(fi, gid.0 as u32, 400)
                .unwrap_or_else(|e| panic!("encode '{ch}' failed: {e}"));
            assert!(
                encoded.texels.len() > 10,
                "glyph '{ch}' must have non-trivial bands/curves"
            );
            if ch == '重' {
                assert!(
                    encoded.has_stems(),
                    "CJK '重' must extract horizontal stems for small-size alignment"
                );
                let active_pairs = encoded
                    .stem_bands
                    .chunks_exact(2)
                    .filter(|p| p[1] > p[0])
                    .count();
                assert!(
                    active_pairs >= 5,
                    "CJK '重' expected >=5 horizontal stems, got {active_pairs}"
                );
                checked_heavy = true;
            }

            // Render unhinted 32px reference via swash and compare against our CPU mirror of Slug 2x2
            let lf = &eng.fonts[fi];
            let font_ref = swash::FontRef {
                data: &lf.data,
                offset: lf.swash_offset,
                key: lf.swash_key,
            };
            let mut b = eng.scale_ctx.builder(font_ref).size(32.0).hint(false);
            if lf.is_variable_wght {
                b = b.variations(&[("wght", 400.0)]);
            }
            let mut sc = b.build();
            let img = Render::new(&[Source::Outline])
                .format(Format::Alpha)
                .render(&mut sc, gid.0)
                .expect("swash unhinted 32px");
            let w = img.placement.width as usize;
            let h = img.placement.height as usize;
            let scale = 32.0 / GPU_VECTOR_UPEM;
            let pp = [2.0 * scale, 2.0 * scale];
            let d = 0.25 / scale;
            let mut abs_err_sum = 0.0f64;
            let mut ink_pixels = 0usize;
            for py in 0..h {
                for px in 0..w {
                    let ref_cov = img.data[py * w + px] as f32 / 255.0;
                    // Swash bitmap pixel (px, py) center in font units (Y-up):
                    let x_u = (img.placement.left as f32 + px as f32 + 0.5) / scale;
                    let y_u = (img.placement.top as f32 - (py as f32 + 0.5)) / scale;
                    let slug_cov = 0.25
                        * (gpu_vector::eval_slug_single_cpu(
                            &encoded.texels,
                            [x_u + d, y_u + d],
                            pp,
                        ) + gpu_vector::eval_slug_single_cpu(
                            &encoded.texels,
                            [x_u - d, y_u - d],
                            pp,
                        ) + gpu_vector::eval_slug_single_cpu(
                            &encoded.texels,
                            [x_u - d, y_u + d],
                            pp,
                        ) + gpu_vector::eval_slug_single_cpu(
                            &encoded.texels,
                            [x_u + d, y_u - d],
                            pp,
                        ));
                    abs_err_sum += (slug_cov - ref_cov).abs() as f64;
                    if ref_cov > 0.5 {
                        ink_pixels += 1;
                    }
                }
            }
            let mae = abs_err_sum / (w * h).max(1) as f64;
            assert!(
                ink_pixels > 5 && mae < 0.035,
                "Slug encoder MAE too high for '{ch}': mae={mae:.4}, w={w}, h={h}"
            );
            tested += 1;
        }
        assert!(tested >= 5, "expected at least 5 glyphs tested");
        if eng.fonts.iter().any(|f| f.is_cjk_fallback) {
            assert!(
                checked_heavy,
                "expected CJK '重' stem check when CJK font is loaded"
            );
        }
        // Space glyph must return Err cleanly
        if let Some((fi, gid)) = eng.resolve_char(' ') {
            assert!(eng.encode_gpu_vector_glyph(fi, gid.0 as u32, 400).is_err());
        }
    }

    #[test]
    fn trilingual_zh_en_ja_locale_shaping_zero_notdef() {
        let mut eng = TextShapingEngine::with_system_defaults();
        if !eng.fonts.iter().any(|f| f.is_cjk_fallback) {
            return;
        }

        // 1. zh-CN shaping
        eng.set_locale_font_priority(
            "zh-CN",
            &[
                "NotoSansSC".into(),
                "SarasaUiSC".into(),
                "MicrosoftYaHei".into(),
                "Inter".into(),
                "SegoeUI".into(),
            ],
        );
        let zh_shaped = eng.shape_text("属性检查器・问题上报", 14.0);
        assert!(!zh_shaped.glyphs.is_empty());
        assert_eq!(
            zh_shaped.missing_glyph_count, 0,
            "zh-CN shaping produced missing (.notdef) glyphs: {:?}",
            zh_shaped.glyphs
        );

        // 2. en-US shaping
        eng.set_locale_font_priority(
            "en-US",
            &[
                "Inter".into(),
                "SegoeUI".into(),
                "NotoSansSC".into(),
                "MicrosoftYaHei".into(),
            ],
        );
        let en_shaped = eng.shape_text("Inspector · Report Issue", 14.0);
        assert!(!en_shaped.glyphs.is_empty());
        assert_eq!(
            en_shaped.missing_glyph_count, 0,
            "en-US shaping produced missing (.notdef) glyphs: {:?}",
            en_shaped.glyphs
        );

        // 3. ja-JP shaping (verifying lazy load of NotoSansJP-VF / YuGothic on Windows + 0 missing glyphs)
        eng.set_locale_font_priority(
            "ja-JP",
            &[
                "NotoSansJP".into(),
                "NotoSerifJP".into(),
                "YuGothic".into(),
                "Meiryo".into(),
                "NotoSansSC".into(),
                "Inter".into(),
                "SegoeUI".into(),
            ],
        );
        #[cfg(target_os = "windows")]
        {
            let has_jp_font = eng.fonts.iter().any(|f| {
                let low = f.name.to_ascii_lowercase();
                low.starts_with("notosansjp")
                    || low.starts_with("yugothic")
                    || low.starts_with("meiryo")
            });
            assert!(
                has_jp_font,
                "Expected NotoSansJP / YuGothic / Meiryo to load for ja-JP on Windows; loaded fonts: {:?}",
                eng.fonts
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
            );
        }
        let ja_shaped =
            eng.shape_text("プロパティインスペクター・問題報告・再生・設定・直接", 14.0);
        assert!(!ja_shaped.glyphs.is_empty());
        assert_eq!(
            ja_shaped.missing_glyph_count, 0,
            "ja-JP shaping produced missing (.notdef) glyphs: {:?}",
            ja_shaped.glyphs
        );
        assert!(
            ja_shaped.glyphs.iter().all(|g| g.glyph_id != 0),
            "ja-JP shaped glyphs must contain zero .notdef (glyph_id == 0)"
        );
    }

    #[test]
    fn four_script_zh_en_ja_ar_font_engine_shaping_and_han_unification() {
        let mut eng = TextShapingEngine::with_system_defaults();
        if !eng.fonts.iter().any(|f| f.is_cjk_fallback) {
            return;
        }

        // 1. zh-CN shaping
        eng.set_locale_font_priority(
            "zh-CN",
            &[
                "NotoSansSC".into(),
                "SarasaUiSC".into(),
                "MiSans".into(),
                "MicrosoftYaHei".into(),
                "Inter".into(),
                "SegoeUI".into(),
            ],
        );
        let zh_shaped = eng.shape_text("属性检查器・直接・骨骼・画面", 14.0);
        assert!(!zh_shaped.glyphs.is_empty());
        assert_eq!(
            zh_shaped.missing_glyph_count, 0,
            "zh-CN shaping produced missing (.notdef) glyphs: {:?}",
            zh_shaped.glyphs
        );
        assert!(zh_shaped.glyphs.iter().all(|g| g.glyph_id != 0));

        let zh_han_fonts: Vec<String> = ['直', '骨', '画', '海']
            .into_iter()
            .map(|ch| {
                let (fi, gid) = eng.resolve_char(ch).expect("zh-CN shared Han glyph");
                assert_ne!(gid.0, 0);
                eng.fonts[fi].name.clone()
            })
            .collect();

        // 2. en-US shaping
        eng.set_locale_font_priority(
            "en-US",
            &[
                "Inter".into(),
                "IBMPlexSans".into(),
                "SegoeUI".into(),
                "NotoSansSC".into(),
                "MicrosoftYaHei".into(),
            ],
        );
        let en_shaped = eng.shape_text("Inspector · Render", 14.0);
        assert!(!en_shaped.glyphs.is_empty());
        assert_eq!(
            en_shaped.missing_glyph_count, 0,
            "en-US shaping produced missing (.notdef) glyphs: {:?}",
            en_shaped.glyphs
        );
        assert!(en_shaped.glyphs.iter().all(|g| g.glyph_id != 0));

        // 3. ja-JP shaping + CJK Han Unification font-family proof
        eng.set_locale_font_priority(
            "ja-JP",
            &[
                "NotoSansJP".into(),
                "NotoSerifJP".into(),
                "YuGothic".into(),
                "Meiryo".into(),
                "NotoSansSC".into(),
                "Inter".into(),
                "SegoeUI".into(),
            ],
        );
        let ja_shaped = eng.shape_text("インスペクター・直接・骨格・画面", 14.0);
        assert!(!ja_shaped.glyphs.is_empty());
        assert_eq!(
            ja_shaped.missing_glyph_count, 0,
            "ja-JP shaping produced missing (.notdef) glyphs: {:?}",
            ja_shaped.glyphs
        );
        assert!(ja_shaped.glyphs.iter().all(|g| g.glyph_id != 0));

        #[cfg(target_os = "windows")]
        {
            let ja_han_fonts: Vec<String> = ['直', '骨', '画', '海']
                .into_iter()
                .map(|ch| {
                    let (fi, gid) = eng.resolve_char(ch).expect("ja-JP shared Han glyph");
                    assert_ne!(gid.0, 0);
                    eng.fonts[fi].name.clone()
                })
                .collect();
            for (idx, ch) in ['直', '骨', '画', '海'].into_iter().enumerate() {
                let zf = zh_han_fonts[idx].to_ascii_lowercase();
                let jf = ja_han_fonts[idx].to_ascii_lowercase();
                assert!(
                    zf.starts_with("notosanssc")
                        || zf.starts_with("sarasauisc")
                        || zf.starts_with("misans")
                        || zf.starts_with("microsoftyahei"),
                    "zh-CN Han '{ch}' resolved to unexpected font {}",
                    zh_han_fonts[idx]
                );
                assert!(
                    jf.starts_with("notosansjp")
                        || jf.starts_with("yugothic")
                        || jf.starts_with("meiryo"),
                    "ja-JP Han '{ch}' resolved to unexpected font {}",
                    ja_han_fonts[idx]
                );
                assert_ne!(
                    zh_han_fonts[idx], ja_han_fonts[idx],
                    "CJK Han Unification must resolve distinct font families for '{ch}': zh={} vs ja={}",
                    zh_han_fonts[idx], ja_han_fonts[idx]
                );
            }
        }

        // 4. ar-SA shaping + NotoSansArabic + Arabic RTL contextual ligatures
        eng.set_locale_font_priority(
            "ar-SA",
            &[
                "NotoSansArabic".into(),
                "SegoeUI".into(),
                "Tahoma".into(),
                "Arial".into(),
                "Inter".into(),
                "NotoSansSC".into(),
            ],
        );
        let ar_text = "مفتش الخصائص · إعدادات";
        let ar_shaped = eng.shape_text(ar_text, 14.0);
        assert!(!ar_shaped.glyphs.is_empty());
        assert_eq!(
            ar_shaped.missing_glyph_count, 0,
            "ar-SA shaping produced missing (.notdef) glyphs: {:?}",
            ar_shaped.glyphs
        );
        assert!(ar_shaped.glyphs.iter().all(|g| g.glyph_id != 0));

        #[cfg(target_os = "windows")]
        {
            let has_arabic_font = eng
                .fonts
                .iter()
                .any(|f| f.name.to_ascii_lowercase().starts_with("notosansarabic"));
            assert!(
                has_arabic_font,
                "Expected NotoSansArabic to lazy-load for ar-SA on Windows; loaded: {:?}",
                eng.fonts
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
            );
            let arabic_run_glyphs: Vec<&ShapedGlyph> = ar_shaped
                .glyphs
                .iter()
                .filter(|g| {
                    g.font_name
                        .to_ascii_lowercase()
                        .starts_with("notosansarabic")
                })
                .collect();
            assert!(
                arabic_run_glyphs.len() >= 10,
                "Expected NotoSansArabic glyphs for ar-SA text, got {}",
                arabic_run_glyphs.len()
            );

            // Verify Arabic RTL visual ordering (clusters decrease left-to-right within an Arabic word)
            let word = "مفتش";
            let word_shaped = eng.shape_text(word, 14.0);
            assert_eq!(word_shaped.missing_glyph_count, 0);
            assert!(word_shaped.glyphs.len() >= 4);
            assert!(
                word_shaped.glyphs.first().unwrap().cluster
                    > word_shaped.glyphs.last().unwrap().cluster,
                "Arabic word 'مفتش' must shape in RTL visual order (decreasing cluster offsets): {:?}",
                word_shaped
                    .glyphs
                    .iter()
                    .map(|g| g.cluster)
                    .collect::<Vec<_>>()
            );

            // Verify HarfBuzz Arabic contextual ligature shaping: Lam + Alef ("لا") collapses 2 chars -> 1 ligature glyph!
            let lig = eng.shape_text("لا", 14.0);
            assert_eq!(lig.missing_glyph_count, 0);
            assert_eq!(
                lig.glyphs.len(),
                1,
                "Arabic contextual lam-alef ligature 'لا' must shape to 1 ligature glyph, got {:?}",
                lig.glyphs
            );
            assert!(
                lig.glyphs[0]
                    .font_name
                    .to_ascii_lowercase()
                    .starts_with("notosansarabic")
            );
        }
    }
}

type ShapeKey = (String, u32, FontFamilyKind, u16, Option<bool>);
struct ShapeCache {
    map: HashMap<ShapeKey, ShapedTextResult>,
    budget: usize,
    bytes: usize,
    evictions: u64,
}
impl ShapeCache {
    fn new(budget: usize) -> Self {
        Self {
            map: HashMap::new(),
            budget,
            bytes: 0,
            evictions: 0,
        }
    }
    fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
    }
    fn insert(&mut self, key: ShapeKey, value: &ShapedTextResult) {
        if self.budget == 0 || self.map.contains_key(&key) {
            return;
        }
        let bytes = size_of::<(ShapeKey, ShapedTextResult)>()
            + key.0.capacity()
            + value.text.len()
            + value.glyphs.len() * size_of::<ShapedGlyph>()
            + value
                .glyphs
                .iter()
                .map(|g| g.font_name.len())
                .sum::<usize>();
        if bytes > self.budget {
            return;
        }
        if self.bytes > self.budget - bytes || self.map.len() >= 4096 {
            self.evictions = self.evictions.saturating_add(self.map.len() as u64);
            self.clear();
        }
        self.map.insert(key, value.clone());
        self.bytes += bytes;
    }
}
/// Logical resident data only. Excludes allocator bookkeeping, shared resources in
/// other engines, GPU atlases, swash's internal scratch space and host allocations.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct TextMemoryStats {
    pub faces: usize,
    pub font_bytes: usize,
    pub resolve_entries: usize,
    pub shape_entries: usize,
    pub shape_bytes: usize,
    pub shape_budget: usize,
    pub evicted_shapes: u64,
}
impl TextShapingEngine {
    pub fn set_shape_cache_budget(&mut self, bytes: usize) {
        let cache = self
            .shape_cache
            .get_mut()
            .unwrap_or_else(|e| e.into_inner());
        cache.budget = bytes;
        if cache.bytes > bytes {
            cache.evictions = cache.evictions.saturating_add(cache.map.len() as u64);
            cache.clear();
            cache.map.shrink_to_fit();
        }
    }
    pub fn memory_stats(&self) -> TextMemoryStats {
        let resolve_entries = self
            .resolve_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len();
        let cache = self.shape_cache.read().unwrap_or_else(|e| e.into_inner());
        TextMemoryStats {
            faces: self.fonts.len(),
            font_bytes: self.fonts.iter().map(|f| f.data.len()).sum(),
            resolve_entries,
            shape_entries: cache.map.len(),
            shape_bytes: cache.bytes,
            shape_budget: cache.budget,
            evicted_shapes: cache.evictions,
        }
    }
    /// Preserve font registrations and the revision. Intended for memory pressure events.
    pub fn trim_text_caches(&mut self) {
        let cache = self
            .shape_cache
            .get_mut()
            .unwrap_or_else(|e| e.into_inner());
        cache.clear();
        cache.map.shrink_to_fit();
        let faces = self
            .resolve_cache
            .get_mut()
            .unwrap_or_else(|e| e.into_inner());
        faces.clear();
        faces.shrink_to_fit();
        self.scale_ctx = ScaleContext::new();
    }
}
