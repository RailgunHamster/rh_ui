//! Dual-Track Adaptive Rich-Text Glyph Atlases & Layout Engine:
//! - Track A (`CoverageGlyphAtlas`): 2048×2048 R8 Hinted coverage atlas (`swash`) for small UI text (`physical_px <= 24px`, axis-aligned, no outline/wave/shake)
//! - Track B (`MsdfGlyphAtlas`): 2048×2048 48×48-cell 3-channel MSDF atlas (`Chlumsky/msdfgen`) for large text, transforms, 3D world panels, outlines & animations
//! - True `font-family: ui | mono` & `font-weight: 400 | 500 | 600 | 700` shaping (`rustybuzz` + Variable Font `wght`)
//! - Inline Rich-Text Span Parser, CJK Kinsoku + ASCII Whole-Word Wrapping, and Taffy `measure_func` Integration.

use crate::next_atlas_upload_version;
use crate::rhui::decode_xml_entities;
use crate::style::{
    UiFontRenderMode, normalize_dpi_scale, parse_css_color, snap_dp_to_physical_px,
};
use rh_text::{FontFamilyKind, TextShapingEngine};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct MeasureBoundsKey {
    font_revision: u64,
    markup_hash: u64,
    markup_len: usize,
    max_w_bits: Option<u32>,
    size_bits: u32,
    lh_bits: u32,
    family: u8,
    weight: u16,
    spacing_bits: u32,
    dpi_scale_q100: u16,
}

/// Physical-pixel-quantized font vertical metrics for consistent typography across DPI scales.
///
/// Guarantees ascent, descent, cap-height, line-height, and glyph baselines land on consistent
/// physical pixel multiples across `100%`, `125%`, `150%`, `200%`, and `250%` scales.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuantizedFontMetrics {
    pub dpi_scale: f32,
    pub font_size_dp: f32,
    pub font_size_px: f32,
    pub ascent_dp: f32,
    pub descent_dp: f32,
    pub cap_height_dp: f32,
    pub line_height_dp: f32,
    pub baseline_offset_dp: f32,
    pub ascent_px: i32,
    pub descent_px: i32,
    pub cap_height_px: i32,
    pub line_height_px: i32,
    pub baseline_offset_px: i32,
}

impl QuantizedFontMetrics {
    /// Computes physical-pixel-quantized font metrics from normalized EM font metrics.
    pub fn compute(
        font_size_dp: f32,
        line_height_mult: f32,
        ascender_em: f32,
        descender_em: f32,
        cap_height_em: f32,
        dpi_scale: f32,
    ) -> Self {
        let scale = normalize_dpi_scale(dpi_scale);
        let inv_scale = 1.0 / scale;
        let sz = font_size_dp.max(6.0);
        let lh_mult = line_height_mult.max(0.8);
        let font_size_px = sz * scale;

        let ascent_px = (ascender_em.max(0.0) * font_size_px).round().max(1.0) as i32;
        let descent_px = (descender_em.abs() * font_size_px).round().max(0.0) as i32;
        let cap_height_px = (cap_height_em.clamp(0.25, 0.98) * font_size_px)
            .round()
            .max(1.0) as i32;
        let line_height_px = (sz * lh_mult * scale).round().max(1.0) as i32;
        let baseline_offset_px =
            ((line_height_px as f32 + cap_height_px as f32) * 0.5).round() as i32;

        Self {
            dpi_scale: scale,
            font_size_dp: sz,
            font_size_px,
            ascent_dp: ascent_px as f32 * inv_scale,
            descent_dp: -(descent_px as f32) * inv_scale,
            cap_height_dp: cap_height_px as f32 * inv_scale,
            line_height_dp: line_height_px as f32 * inv_scale,
            baseline_offset_dp: baseline_offset_px as f32 * inv_scale,
            ascent_px,
            descent_px,
            cap_height_px,
            line_height_px,
            baseline_offset_px,
        }
    }

    /// Queries font metrics from `TextShapingEngine` for `font_index` and quantizes to `dpi_scale`.
    pub fn from_engine(
        engine: &TextShapingEngine,
        font_index: usize,
        font_size_dp: f32,
        line_height_mult: f32,
        dpi_scale: f32,
    ) -> Self {
        let (asc_em, desc_em) = engine.font_vertical_metrics_em(font_index);
        let (cap_em, _) = engine.font_optical_metrics_em(font_index);
        Self::compute(
            font_size_dp,
            line_height_mult,
            asc_em,
            desc_em,
            cap_em,
            dpi_scale,
        )
    }
}

/// Computes physical-pixel-quantized typography metrics for a font size, line-height, and DPI scale.
pub fn quantize_font_metrics(
    engine: &TextShapingEngine,
    font_index: usize,
    font_size_dp: f32,
    line_height_mult: f32,
    dpi_scale: f32,
) -> QuantizedFontMetrics {
    QuantizedFontMetrics::from_engine(
        engine,
        font_index,
        font_size_dp,
        line_height_mult,
        dpi_scale,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphCacheKey {
    pub font_index: usize,
    pub glyph_id: u32,
    pub weight: u16,
}

#[derive(Clone, Debug)]
pub struct CachedMsdfGlyph {
    pub is_color: bool,
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
    /// Normalized EM quad bounds `[plane_l, plane_b, plane_r, plane_t]` (0.5-texel synchronized!)
    pub plane_em: [f32; 4],
    pub has_outline: bool,
    pub cell_index: u32,
}

/// Size-independent GPU vector glyph entry (Slug symmetric bands + optional 32-byte horizontal stems).
#[derive(Clone, Copy, Debug)]
pub struct CachedGpuVectorGlyph {
    /// Starting texel index (`[i16; 4]`) inside `GpuVectorGlyphAtlas::texels`.
    pub curve_offset: u32,
    /// `0` when no horizontal stems exist; otherwise `1 + stem_texel_offset` inside `texels`.
    pub stem_offset: u32,
    /// Exact outline bounding box `[min_x, min_y, max_x, max_y]` in `upem` font units (`Y-up`).
    pub em_bounds: [f32; 4],
    pub upem: f32,
    pub has_outline: bool,
}

/// Append-only, size-independent GPU Vector Glyph Atlas (`[i16; 4]` texels, 8 bytes/texel).
///
/// One encoded glyph outline + 32B horizontal stem record is shared across every font size
/// (10 px .. 500 px, HiDPI, zoom, 3D panels), and newly seen glyphs only upload their appended tail!
pub struct GpuVectorGlyphAtlas {
    pub texels: Vec<[i16; 4]>,
    pub dirty_version: u64,
    pub reset_generation: u64,
    font_revision: Option<u64>,
    cache: HashMap<(GlyphCacheKey, u16), CachedGpuVectorGlyph>,
    colors: HashMap<GlyphCacheKey, Vec<(CachedGpuVectorGlyph, Option<[u8; 4]>)>>,
}

impl Default for GpuVectorGlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuVectorGlyphAtlas {
    pub fn new() -> Self {
        let ver = next_atlas_upload_version();
        Self {
            texels: Vec::new(),
            dirty_version: ver,
            reset_generation: ver,
            font_revision: None,
            cache: HashMap::new(),
            colors: HashMap::new(),
        }
    }

    pub fn resident_glyphs(&self) -> usize {
        self.cache.len()
    }

    pub fn byte_len(&self) -> usize {
        self.texels.len() * std::mem::size_of::<[i16; 4]>()
    }

    pub fn clear(&mut self) {
        self.font_revision = None;
        self.cache.clear();
        self.colors.clear();
        self.texels.clear();
        let ver = next_atlas_upload_version();
        self.dirty_version = ver;
        self.reset_generation = ver;
    }

    pub fn get_or_encode(
        &mut self,
        engine: &mut TextShapingEngine,
        font_index: usize,
        glyph_id: u32,
        weight: u16,
    ) -> CachedGpuVectorGlyph {
        self.encode(
            engine,
            GlyphCacheKey {
                font_index,
                glyph_id,
                weight,
            },
            0,
        )
    }

    fn append(&mut self, encoded: rh_text::EncodedGpuVectorGlyph) -> CachedGpuVectorGlyph {
        let curve_offset = self.texels.len() as u32;
        self.texels.extend_from_slice(&encoded.texels);
        let stem_offset = if encoded.has_stems() {
            let s_off = self.texels.len() as u32;
            let s = encoded.stem_bands;
            self.texels.push([s[0], s[1], s[2], s[3]]);
            self.texels.push([s[4], s[5], s[6], s[7]]);
            self.texels.push([s[8], s[9], s[10], s[11]]);
            self.texels.push([s[12], s[13], s[14], s[15]]);
            s_off + 1
        } else {
            0
        };
        self.dirty_version = next_atlas_upload_version();
        CachedGpuVectorGlyph {
            curve_offset,
            stem_offset,
            em_bounds: encoded.em_bounds,
            upem: encoded.upem,
            has_outline: true,
        }
    }

    fn encode(
        &mut self,
        engine: &mut TextShapingEngine,
        glyph: GlyphCacheKey,
        radius: u16,
    ) -> CachedGpuVectorGlyph {
        let revision = engine.font_revision();
        if self.font_revision != Some(revision) {
            if self.font_revision.is_some() {
                self.clear();
            }
            self.font_revision = Some(revision);
        }
        let key = (glyph, radius);
        if let Some(&g) = self.cache.get(&key) {
            return g;
        }
        let GlyphCacheKey {
            font_index,
            glyph_id,
            weight,
        } = glyph;
        if radius == 0 && engine.has_color_outlines(font_index) {
            if let Some(layers) = engine.encode_vector_layers(font_index, glyph_id, weight) {
                if !layers.is_empty() {
                    let entries = layers
                        .into_iter()
                        .map(|(g, c)| (self.append(g), c))
                        .collect();
                    self.colors.insert(glyph, entries);
                }
            }
        }
        let entry = match engine.encode_vector_outline(font_index, glyph_id, weight, radius) {
            Ok(encoded) => self.append(encoded),
            Err(_) => CachedGpuVectorGlyph {
                curve_offset: 0,
                stem_offset: 0,
                em_bounds: [0.0; 4],
                upem: rh_text::GPU_VECTOR_UPEM,
                has_outline: false,
            },
        };
        self.cache.insert(key, entry);
        entry
    }
}

fn use_vector_text(mode: UiFontRenderMode, prefer_vector: bool, outline: f32) -> bool {
    cfg!(target_os = "windows")
        || (outline <= 0.001
            && (mode == UiFontRenderMode::GpuVector
                || (mode == UiFontRenderMode::Auto && prefer_vector)))
}

// Horizontal and vertical layout share exactly the same layer ordering and vector metadata.
fn emit_vector_text(
    atlas: &mut MsdfGlyphAtlas,
    out: &mut Vec<PositionedGlyph>,
    sg: &rh_text::ShapedGlyph,
    style: &RichSpanStyle,
    origin: [f32; 2],
    physical_px: f32,
    inv_scale: f32,
    axis_aligned: bool,
) {
    let key = GlyphCacheKey {
        font_index: sg.font_index,
        glyph_id: sg.glyph_id,
        weight: style.font_weight,
    };
    // Mixed COLR tables may carry both vector layers and a v1 graph.
    // Preserve the vector backend for glyphs with usable flat layers.
    let fill = atlas.vector_atlas.encode(&mut atlas.engine, key, 0);
    if !atlas.vector_atlas.colors.contains_key(&key)
        && atlas.engine.has_color_glyph(sg.font_index, sg.glyph_id)
    {
        let tile = atlas.get_or_rasterize(sg.font_index, sg.glyph_id, style.font_weight);
        if tile.is_color {
            let [x, y] = origin;
            let [l, b, r, t] = tile.plane_em;
            let sz = style.font_size;
            out.push(PositionedGlyph {
                x0: x + l * sz,
                y0: y - t * sz,
                x1: x + r * sz,
                y1: y - b * sz,
                uv_min: tile.uv_min,
                uv_max: tile.uv_max,
                color_top: style.color,
                color_bot: style.color,
                outline_color: [0.; 4],
                outline_width: 0.,
                bold_bias: 0.,
                emissive: style.emissive,
                px_range: -1.,
                is_coverage: false,
                track: GlyphRenderTrack::Msdf,
                vector_curve_offset: 0,
                vector_stem_offset: 0,
                vector_meta_em_ppem: 0,
                vector_flags: 0,
            });
            return;
        }
    }
    let vectors = &mut atlas.vector_atlas;
    let size = style.font_size.max(1.);
    let stroke = if style.outline_width > 0.001 && style.outline_color[3] > 0. && fill.has_outline {
        // RHSS stores width as 0.08 per logical px. Normalize to the same units as the curves.
        let radius = (style.outline_width * 12.5 * fill.upem / size)
            .round()
            .max(1.) as u16;
        Some(vectors.encode(&mut atlas.engine, key, radius))
    } else {
        None
    };
    let mut emit = |g: CachedGpuVectorGlyph, top, bottom, offset: f32, flags, emissive| {
        if !g.has_outline {
            return;
        }
        let dp = size / g.upem.max(1.);
        let pad = g.upem / physical_px.max(1.);
        let [l, b, r, t] = g.em_bounds;
        let [x, y] = origin;
        let upem = g.upem.round().clamp(1., 65535.) as u32;
        let ppem = (physical_px * 256.).round().clamp(1., 65535.) as u32;
        out.push(PositionedGlyph {
            x0: x + (l - pad) * dp + offset,
            x1: x + (r + pad) * dp + offset,
            y0: y - (t + pad) * dp + offset,
            y1: y - (b - pad) * dp + offset,
            uv_min: [l - pad, t + pad],
            uv_max: [r + pad, b - pad],
            color_top: top,
            color_bot: bottom,
            emissive,
            outline_color: [0.; 4],
            outline_width: 0.,
            bold_bias: 0.,
            px_range: 0.,
            is_coverage: false,
            track: GlyphRenderTrack::GpuVector,
            vector_curve_offset: g.curve_offset,
            vector_stem_offset: g.stem_offset,
            vector_meta_em_ppem: (upem << 16) | ppem,
            vector_flags: flags,
        });
    };
    let mut flags = u32::from(axis_aligned && stroke.is_none());
    if !sg.has_native_weight && style.font_weight >= 600 {
        flags |= 2;
    }
    if style.shadow_enabled {
        let shadow = [0., 0., 0., 0.62 * style.color[3]];
        emit(fill, shadow, shadow, inv_scale, flags, 0.);
    }
    if let Some(border) = stroke {
        emit(
            border,
            style.outline_color,
            style.outline_color,
            0.,
            0,
            style.emissive,
        );
    }
    if !vectors.colors.is_empty() {
        if let Some(layers) = vectors.colors.get(&key) {
            for &(g, rgba) in layers {
                let color = rgba
                    .map(|[r, g, b, a]| {
                        [
                            r as f32 / 255.,
                            g as f32 / 255.,
                            b as f32 / 255.,
                            a as f32 / 255. * style.color[3],
                        ]
                    })
                    .unwrap_or(style.color);
                emit(g, color, color, 0., 0, style.emissive);
            }
            return;
        }
    }
    emit(
        fill,
        style.color,
        style.grad_color.unwrap_or(style.color),
        0.,
        flags,
        style.emissive,
    );
}

pub fn default_prefer_gpu_vector_from_env() -> bool {
    if cfg!(target_os = "windows") {
        return true;
    }
    match std::env::var("RH_UI_FONT_MODE") {
        Ok(val) => {
            let low = val.trim().to_ascii_lowercase();
            !matches!(
                low.as_str(),
                "legacy" | "atlas" | "r8" | "msdf" | "0" | "false" | "off"
            )
        }
        Err(_) => true,
    }
}

/// Track B: GPU-ready RGBA8 3-channel MSDF Glyph Atlas (default 2048×2048, 48×48 cells) with deterministic LRU eviction!
pub struct MsdfGlyphAtlas {
    pub width: u32,
    pub height: u32,
    pub cell_px: u32,
    pub px_range: f64,
    cols: u32,
    max_cells: usize,
    pub rgba_pixels: crate::AtlasPixels,
    pub dirty_version: u64,
    font_revision: Option<u64>,
    cache: HashMap<GlyphCacheKey, CachedMsdfGlyph>,
    lru: VecDeque<GlyphCacheKey>,
    measure_cache: RefCell<HashMap<MeasureBoundsKey, (f32, f32)>>,
    pub vector_atlas: GpuVectorGlyphAtlas,
    pub prefer_gpu_vector: bool,
    pub engine: TextShapingEngine,
}

impl MsdfGlyphAtlas {
    pub fn new(atlas_dim: u32, cell_px: u32) -> Self {
        Self::with_engine(
            atlas_dim,
            cell_px,
            TextShapingEngine::with_system_defaults(),
        )
    }

    pub(crate) fn with_engine(atlas_dim: u32, cell_px: u32, engine: TextShapingEngine) -> Self {
        let dim = atlas_dim.max(256);
        let cell = cell_px.max(24);
        let cols = (dim / cell).max(1);
        let max_cells = (cols * cols) as usize;
        Self {
            width: dim,
            height: dim,
            cell_px: cell,
            px_range: 4.0,
            cols,
            max_cells,
            rgba_pixels: crate::AtlasPixels::new((dim * dim * 4) as usize),
            dirty_version: next_atlas_upload_version(),
            font_revision: None,
            cache: HashMap::new(),
            lru: VecDeque::new(),
            measure_cache: RefCell::new(HashMap::new()),
            vector_atlas: GpuVectorGlyphAtlas::new(),
            prefer_gpu_vector: default_prefer_gpu_vector_from_env(),
            engine,
        }
    }

    pub fn resident_glyphs(&self) -> usize {
        self.cache.len()
    }

    pub fn clear(&mut self) {
        self.font_revision = None;
        self.cache.clear();
        self.lru.clear();
        self.measure_cache.borrow_mut().clear();
        self.rgba_pixels.reset();
        self.vector_atlas.clear();
        self.dirty_version = next_atlas_upload_version();
    }

    // Native color bitmaps share the RGBA atlas with MSDF. A negative px_range
    // identifies sRGB + straight alpha. Rasterize once per cell, not once per draw.
    fn color_cell(
        &mut self,
        key: GlyphCacheKey,
        cell_index: u32,
        ax: u32,
        ay: u32,
    ) -> Option<CachedMsdfGlyph> {
        if !self.engine.has_color_glyph(key.font_index, key.glyph_id) {
            return None;
        }
        let mut ppem = (self.cell_px - 2) as f32;
        for _ in 0..3 {
            let image =
                self.engine
                    .rasterize_color_rgba(key.font_index, key.glyph_id, ppem, key.weight)?;
            let extent = image.width.max(image.height);
            if extent > self.cell_px - 2 {
                ppem = (ppem * (self.cell_px - 2) as f32 / extent as f32)
                    .floor()
                    .max(1.);
                continue;
            }
            let stride = (image.width * 4) as usize;
            // Transparent padding keeps neighboring cells out of the bilinear footprint.
            for row in 0..image.height + 2 {
                let dst = (((ay + row) * self.width + ax) * 4) as usize;
                self.rgba_pixels[dst..dst + stride + 8].fill(0);
                if row > 0 && row <= image.height {
                    let src = (row - 1) as usize * stride;
                    self.rgba_pixels[dst + 4..dst + 4 + stride]
                        .copy_from_slice(&image.rgba[src..src + stride]);
                }
            }
            self.dirty_version = next_atlas_upload_version();
            let l = image.left_px as f32;
            let t = image.top_px as f32;
            return Some(CachedMsdfGlyph {
                uv_min: [
                    (ax + 1) as f32 / self.width as f32,
                    (ay + 1) as f32 / self.height as f32,
                ],
                uv_max: [
                    (ax + image.width + 1) as f32 / self.width as f32,
                    (ay + image.height + 1) as f32 / self.height as f32,
                ],
                plane_em: [
                    l / ppem,
                    (t - image.height as f32) / ppem,
                    (l + image.width as f32) / ppem,
                    t / ppem,
                ],
                has_outline: true,
                is_color: true,
                cell_index,
            });
        }
        None
    }

    pub fn get_or_rasterize(
        &mut self,
        font_index: usize,
        glyph_id: u32,
        weight: u16,
    ) -> CachedMsdfGlyph {
        let revision = self.engine.font_revision();
        if self.font_revision != Some(revision) {
            if self.font_revision.is_some() {
                self.clear();
            }
            self.font_revision = Some(revision);
        }
        let key = GlyphCacheKey {
            font_index,
            glyph_id,
            weight,
        };
        if let Some(g) = self.cache.get(&key).cloned() {
            self.lru.retain(|k| *k != key);
            self.lru.push_back(key);
            return g;
        }

        let cell_index = if self.cache.len() >= self.max_cells {
            if let Some(victim) = self.lru.pop_front() {
                self.cache
                    .remove(&victim)
                    .map(|v| v.cell_index)
                    .unwrap_or(0)
            } else {
                0
            }
        } else {
            self.cache.len() as u32
        };

        let col = cell_index % self.cols;
        let row = cell_index / self.cols;
        let ax = col * self.cell_px;
        let ay = row * self.cell_px;

        if let Some(entry) = self.color_cell(key, cell_index, ax, ay) {
            self.cache.insert(key, entry.clone());
            self.lru.push_back(key);
            return entry;
        }
        let entry = match self.engine.rasterize_msdf_glyph_rgba(
            font_index,
            glyph_id,
            self.cell_px,
            self.px_range,
            weight,
        ) {
            Ok((tile_rgba, plane_em)) => {
                for ty in 0..self.cell_px {
                    let src_row = (ty * self.cell_px * 4) as usize;
                    let dst_row = (((ay + ty) * self.width + ax) * 4) as usize;
                    let row_bytes = (self.cell_px * 4) as usize;
                    self.rgba_pixels[dst_row..dst_row + row_bytes]
                        .copy_from_slice(&tile_rgba[src_row..src_row + row_bytes]);
                }
                self.dirty_version = next_atlas_upload_version();
                // Inset UV by 0.5 texel so bilinear never bleeds adjacent glyph cells (plane_em is sync-inset!)
                let inv_w = 1.0 / self.width as f32;
                let inv_h = 1.0 / self.height as f32;
                CachedMsdfGlyph {
                    is_color: false,
                    uv_min: [(ax as f32 + 0.5) * inv_w, (ay as f32 + 0.5) * inv_h],
                    uv_max: [
                        ((ax + self.cell_px) as f32 - 0.5) * inv_w,
                        ((ay + self.cell_px) as f32 - 0.5) * inv_h,
                    ],
                    plane_em,
                    has_outline: true,
                    cell_index,
                }
            }
            Err(_) => CachedMsdfGlyph {
                is_color: false,
                uv_min: [0.0, 0.0],
                uv_max: [0.0, 0.0],
                plane_em: [0.0; 4],
                has_outline: false,
                cell_index,
            },
        };

        self.cache.insert(key, entry.clone());
        self.lru.push_back(key);
        entry
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CoverageGlyphKey {
    pub font_index: usize,
    pub glyph_id: u32,
    pub weight: u16,
    /// Quantized physical pixel size in 0.5px increments (`round(physical_px * 2)`).
    pub px_q2: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct CachedCoverageGlyph {
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
    pub width_px: u32,
    pub height_px: u32,
    pub left_px: i32,
    pub top_px: i32,
    pub has_bitmap: bool,
}

/// Track A: Shelf-packed 2048×2048 R8_UNORM Hinted Coverage Glyph Atlas for razor-sharp small UI typography!
pub struct CoverageGlyphAtlas {
    pub width: u32,
    pub height: u32,
    pub r8_pixels: crate::AtlasPixels,
    pub dirty_version: u64,
    font_revision: Option<u64>,
    pub needs_compact: bool,
    pub max_physical_px: f32,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    cache: HashMap<CoverageGlyphKey, CachedCoverageGlyph>,
}

impl CoverageGlyphAtlas {
    pub fn new(atlas_dim: u32) -> Self {
        let dim = atlas_dim.max(256);
        Self {
            width: dim,
            height: dim,
            r8_pixels: crate::AtlasPixels::new((dim * dim) as usize),
            dirty_version: next_atlas_upload_version(),
            font_revision: None,
            needs_compact: false,
            max_physical_px: 96.0,
            shelf_x: 1,
            shelf_y: 1,
            shelf_h: 0,
            cache: HashMap::new(),
        }
    }

    pub fn resident_glyphs(&self) -> usize {
        self.cache.len()
    }

    pub fn clear(&mut self) {
        self.font_revision = None;
        self.cache.clear();
        self.r8_pixels.reset();
        self.needs_compact = false;
        self.shelf_x = 1;
        self.shelf_y = 1;
        self.shelf_h = 0;
        self.dirty_version = next_atlas_upload_version();
    }

    pub fn get_or_rasterize(
        &mut self,
        engine: &mut TextShapingEngine,
        font_index: usize,
        glyph_id: u32,
        physical_px: f32,
        weight: u16,
    ) -> CachedCoverageGlyph {
        let revision = engine.font_revision();
        if self.font_revision != Some(revision) {
            if self.font_revision.is_some() {
                self.clear();
            }
            self.font_revision = Some(revision);
        }
        let px_q2 = (physical_px * 2.0).round().clamp(12.0, 192.0) as u16;
        let key = CoverageGlyphKey {
            font_index,
            glyph_id,
            weight,
            px_q2,
        };
        if let Some(&g) = self.cache.get(&key) {
            return g;
        }

        let entry = match engine.rasterize_hinted_coverage_r8(
            font_index,
            glyph_id,
            px_q2 as f32 * 0.5,
            weight,
        ) {
            Ok(cov) if cov.width > 0 && cov.height > 0 => {
                let bw = cov.width;
                let bh = cov.height;
                if self.shelf_x + bw + 1 > self.width {
                    self.shelf_y += self.shelf_h + 1;
                    self.shelf_x = 1;
                    self.shelf_h = 0;
                }
                if self.shelf_y + bh + 1 > self.height {
                    // Defer atlas compaction to top of next frame so glyphs already emitted
                    // in the current UiRenderPacket never lose their atlas UVs mid-frame!
                    // Caller seamlessly falls back to Track B MSDF when `has_bitmap == false`.
                    self.needs_compact = true;
                }
                let ax = self.shelf_x;
                let ay = self.shelf_y;
                if ax + bw < self.width && ay + bh < self.height {
                    for ty in 0..bh {
                        let src_row = (ty * bw) as usize;
                        let dst_row = ((ay + ty) * self.width + ax) as usize;
                        self.r8_pixels[dst_row..dst_row + bw as usize]
                            .copy_from_slice(&cov.alpha_r8[src_row..src_row + bw as usize]);
                    }
                    self.shelf_x += bw + 1;
                    self.shelf_h = self.shelf_h.max(bh);
                    self.dirty_version = next_atlas_upload_version();
                    let inv_w = 1.0 / self.width as f32;
                    let inv_h = 1.0 / self.height as f32;
                    // Exact pixel-to-texel edge UV mapping: for a pixel-snapped quad of size bw x bh,
                    // pixel centers `(ix + k + 0.5)` sample exact texel centers `(ax + k + 0.5) / W`!
                    CachedCoverageGlyph {
                        uv_min: [ax as f32 * inv_w, ay as f32 * inv_h],
                        uv_max: [(ax + bw) as f32 * inv_w, (ay + bh) as f32 * inv_h],
                        width_px: bw,
                        height_px: bh,
                        left_px: cov.left_px,
                        top_px: cov.top_px,
                        has_bitmap: true,
                    }
                } else {
                    CachedCoverageGlyph {
                        uv_min: [0.0, 0.0],
                        uv_max: [0.0, 0.0],
                        width_px: 0,
                        height_px: 0,
                        left_px: 0,
                        top_px: 0,
                        has_bitmap: false,
                    }
                }
            }
            _ => CachedCoverageGlyph {
                uv_min: [0.0, 0.0],
                uv_max: [0.0, 0.0],
                width_px: 0,
                height_px: 0,
                left_px: 0,
                top_px: 0,
                has_bitmap: false,
            },
        };

        self.cache.insert(key, entry);
        entry
    }
}

/// UI2-04 Track C: Single-Channel `R8_UNORM` Euclidean SDF Glyph Atlas (2048×2048 = 4 MB vs 16 MB RGBA8 = 75% VRAM reduction!)
/// with deterministic LRU eviction, fwidth AA, crisp outline, drop-shadow & HDR glow!
pub struct SdfR8GlyphAtlas {
    pub width: u32,
    pub height: u32,
    pub cell_px: u32,
    pub px_range: f64,
    cols: u32,
    max_cells: usize,
    pub r8_pixels: crate::AtlasPixels,
    pub dirty_version: u64,
    font_revision: Option<u64>,
    cache: HashMap<GlyphCacheKey, CachedMsdfGlyph>,
    lru: VecDeque<GlyphCacheKey>,
}

impl SdfR8GlyphAtlas {
    pub fn new(atlas_dim: u32, cell_px: u32) -> Self {
        let dim = atlas_dim.max(256);
        let cell = cell_px.max(24);
        let cols = (dim / cell).max(1);
        let max_cells = (cols * cols) as usize;
        Self {
            width: dim,
            height: dim,
            cell_px: cell,
            px_range: 4.0,
            cols,
            max_cells,
            r8_pixels: crate::AtlasPixels::new((dim * dim) as usize),
            dirty_version: next_atlas_upload_version(),
            font_revision: None,
            cache: HashMap::new(),
            lru: VecDeque::new(),
        }
    }

    pub fn resident_glyphs(&self) -> usize {
        self.cache.len()
    }

    pub fn vram_bytes(&self) -> u64 {
        (self.width as u64) * (self.height as u64)
    }

    pub fn clear(&mut self) {
        self.font_revision = None;
        self.cache.clear();
        self.lru.clear();
        self.r8_pixels.reset();
        self.dirty_version = next_atlas_upload_version();
    }

    pub fn get_or_rasterize(
        &mut self,
        engine: &TextShapingEngine,
        font_index: usize,
        glyph_id: u32,
        weight: u16,
    ) -> CachedMsdfGlyph {
        let revision = engine.font_revision();
        if self.font_revision != Some(revision) {
            if self.font_revision.is_some() {
                self.clear();
            }
            self.font_revision = Some(revision);
        }
        let key = GlyphCacheKey {
            font_index,
            glyph_id,
            weight,
        };
        if let Some(g) = self.cache.get(&key).cloned() {
            self.lru.retain(|k| *k != key);
            self.lru.push_back(key);
            return g;
        }

        let cell_index = if self.cache.len() >= self.max_cells {
            if let Some(victim) = self.lru.pop_front() {
                self.cache
                    .remove(&victim)
                    .map(|v| v.cell_index)
                    .unwrap_or(0)
            } else {
                0
            }
        } else {
            self.cache.len() as u32
        };

        let col = cell_index % self.cols;
        let row = cell_index / self.cols;
        let ax = col * self.cell_px;
        let ay = row * self.cell_px;

        let entry = match engine.rasterize_sdf_glyph_r8(
            font_index,
            glyph_id,
            self.cell_px,
            self.px_range,
            weight,
        ) {
            Ok((tile_r8, plane_em)) => {
                for ty in 0..self.cell_px {
                    let src_row = (ty * self.cell_px) as usize;
                    let dst_row = ((ay + ty) * self.width + ax) as usize;
                    let row_bytes = self.cell_px as usize;
                    self.r8_pixels[dst_row..dst_row + row_bytes]
                        .copy_from_slice(&tile_r8[src_row..src_row + row_bytes]);
                }
                self.dirty_version = next_atlas_upload_version();
                let inv_w = 1.0 / self.width as f32;
                let inv_h = 1.0 / self.height as f32;
                CachedMsdfGlyph {
                    is_color: false,
                    uv_min: [(ax as f32 + 0.5) * inv_w, (ay as f32 + 0.5) * inv_h],
                    uv_max: [
                        ((ax + self.cell_px) as f32 - 0.5) * inv_w,
                        ((ay + self.cell_px) as f32 - 0.5) * inv_h,
                    ],
                    plane_em,
                    has_outline: true,
                    cell_index,
                }
            }
            Err(_) => CachedMsdfGlyph {
                is_color: false,
                uv_min: [0.0, 0.0],
                uv_max: [0.0, 0.0],
                plane_em: [0.0; 4],
                has_outline: false,
                cell_index,
            },
        };

        self.cache.insert(key, entry.clone());
        self.lru.push_back(key);
        entry
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RichSpanStyle {
    pub color: [f32; 4],
    pub grad_color: Option<[f32; 4]>,
    pub outline_color: [f32; 4],
    pub outline_width: f32,
    pub shadow_enabled: bool,
    pub font_family: FontFamilyKind,
    pub font_size: f32,
    pub font_weight: u16,
    pub bold: bool,
    pub emissive: f32,
    pub wave_amp: f32,
    pub wave_freq: f32,
    pub shake_amp: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RichSegment {
    Text {
        text: String,
        style: RichSpanStyle,
    },
    Icon {
        id: String,
        size: f32,
        color: [f32; 4],
    },
}

pub fn parse_rich_spans(
    markup: &str,
    base_color: [f32; 4],
    base_size: f32,
    base_bold: bool,
    base_emissive: f32,
) -> Vec<RichSegment> {
    parse_rich_spans_styled(
        markup,
        base_color,
        base_size,
        FontFamilyKind::Ui,
        if base_bold { 700 } else { 400 },
        base_emissive,
    )
}

/// Parses inline rich-text markup:
/// `<color=#00F0FF>...</color>`, `<grad=#00F0FF,#FF2D95>...</grad>`, `<b>...</b>`, `<mono>...</mono>`,
/// `<size=28>...</size>`, `<outline=#000000>...</outline>`, `<shadow>...</shadow>`,
/// `<wave>...</wave>`, `<shake>...</shake>`, `<emissive=2.5>...</emissive>`, `<icon=bolt/>`.
pub fn parse_rich_spans_styled(
    markup: &str,
    base_color: [f32; 4],
    base_size: f32,
    base_family: FontFamilyKind,
    base_weight: u16,
    base_emissive: f32,
) -> Vec<RichSegment> {
    let mut out = Vec::new();
    let mut stack = vec![RichSpanStyle {
        color: base_color,
        grad_color: None,
        outline_color: [0.0, 0.0, 0.0, 0.0],
        outline_width: 0.0,
        shadow_enabled: false,
        font_family: base_family,
        font_size: base_size,
        font_weight: base_weight,
        bold: base_weight >= 600,
        emissive: base_emissive,
        wave_amp: 0.0,
        wave_freq: 6.0,
        shake_amp: 0.0,
    }];
    let mut buf = String::new();
    let bytes = markup.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel_end) = markup[i..].find('>') {
                let tag = markup[i + 1..i + rel_end].trim();
                let low = tag.to_ascii_lowercase();
                let is_closing_known = low.starts_with('/')
                    && matches!(
                        low[1..].trim(),
                        "b" | "mono"
                            | "code"
                            | "shadow"
                            | "wave"
                            | "shake"
                            | "color"
                            | "grad"
                            | "size"
                            | "outline"
                            | "emissive"
                    );
                let is_opening_known = low.starts_with("icon=")
                    || low == "b"
                    || low == "mono"
                    || low == "code"
                    || low == "shadow"
                    || low == "wave"
                    || low.starts_with("wave=")
                    || low == "shake"
                    || low.starts_with("shake=")
                    || low.starts_with("color=")
                    || low.starts_with("grad=")
                    || low.starts_with("size=")
                    || low.starts_with("outline=")
                    || low.starts_with("emissive=");
                if is_closing_known || is_opening_known {
                    if !buf.is_empty() {
                        out.push(RichSegment::Text {
                            text: decode_xml_entities(&std::mem::take(&mut buf)),
                            style: stack.last().unwrap().clone(),
                        });
                    }
                    if is_closing_known {
                        if stack.len() > 1 {
                            stack.pop();
                        }
                    } else if let Some(icon_raw) = tag.strip_prefix("icon=") {
                        let id = icon_raw.trim_end_matches('/').trim().to_string();
                        let cur = stack.last().unwrap();
                        out.push(RichSegment::Icon {
                            id,
                            size: cur.font_size,
                            color: cur.color,
                        });
                    } else {
                        let mut next = stack.last().unwrap().clone();
                        if low == "b" {
                            next.bold = true;
                            next.font_weight = 700;
                        } else if low == "mono" || low == "code" {
                            next.font_family = FontFamilyKind::Mono;
                        } else if low == "shadow" {
                            next.shadow_enabled = true;
                        } else if low == "wave" || low.starts_with("wave=") {
                            next.wave_amp = low
                                .strip_prefix("wave=")
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(4.5);
                        } else if low == "shake" || low.starts_with("shake=") {
                            next.shake_amp = low
                                .strip_prefix("shake=")
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(2.2);
                        } else if let Some(hex) = low.strip_prefix("color=") {
                            if let Some(c) = parse_css_color(hex) {
                                next.color = c;
                            }
                        } else if let Some(grad) = low.strip_prefix("grad=") {
                            if let Some((a, b)) = grad.split_once(',') {
                                if let Some(ca) = parse_css_color(a) {
                                    next.color = ca;
                                }
                                if let Some(cb) = parse_css_color(b) {
                                    next.grad_color = Some(cb);
                                }
                            }
                        } else if let Some(sz) = low.strip_prefix("size=") {
                            if let Ok(v) = sz.trim_end_matches("px").parse::<f32>() {
                                next.font_size = v.max(6.0);
                            }
                        } else if let Some(ol) = low.strip_prefix("outline=") {
                            let (color, width) = ol.split_once(',').unwrap_or((ol, ""));
                            if let Some(c) = parse_css_color(color) {
                                next.outline_color = c;
                                next.outline_width = width
                                    .trim()
                                    .trim_end_matches("px")
                                    .parse::<f32>()
                                    .map(|px| (px * 0.08).clamp(0., 0.42))
                                    .unwrap_or(0.14);
                            }
                        } else if let Some(em) = low.strip_prefix("emissive=") {
                            if let Ok(v) = em.parse::<f32>() {
                                next.emissive = v.max(0.0);
                            }
                        }
                        stack.push(next);
                    }
                    i += rel_end + 1;
                    continue;
                }
            }
        }
        let ch = markup[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }
    if !buf.is_empty() {
        out.push(RichSegment::Text {
            text: decode_xml_entities(&buf),
            style: stack.last().unwrap().clone(),
        });
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphRenderTrack {
    Coverage,
    Msdf,
    SdfR8,
    GpuVector,
}

#[derive(Clone, Copy, Debug)]
pub struct PositionedGlyph {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
    pub color_top: [f32; 4],
    pub color_bot: [f32; 4],
    pub outline_color: [f32; 4],
    pub outline_width: f32,
    pub bold_bias: f32,
    pub emissive: f32,
    pub px_range: f32,
    /// `true` = Track A (Hinted R8 coverage atlas), `false` = SDF/MSDF/GPU-Vector track.
    pub is_coverage: bool,
    pub track: GlyphRenderTrack,
    /// GPU Vector track metadata (0 for non-vector tracks).
    pub vector_curve_offset: u32,
    pub vector_stem_offset: u32,
    /// Packed `(upem_u16 << 16) | (physical_ppem_q8 & 0xFFFF)` for GPU Vector track.
    pub vector_meta_em_ppem: u32,
    /// Bit 0: allow horizontal stem alignment; Bit 1: synthetic bold boost.
    pub vector_flags: u32,
}

#[derive(Clone, Debug)]
pub struct LaidOutRichText {
    pub width: f32,
    pub height: f32,
    pub metrics: QuantizedFontMetrics,
    pub glyphs: Vec<PositionedGlyph>,
    pub inline_icons: Vec<(String, [f32; 4], [f32; 4])>, // (icon_id, [x,y,w,h], color)
}

/// Builds a per-byte cumulative advance table for a single newline-free paragraph so
/// `rh_text::line_break::wrap_lines_kinsoku_with_first_width` evaluates every candidate break
/// opportunity in O(1) while matching HarfBuzz shaped advances (and zero-font fallbacks).
fn build_para_prefix_advances(
    engine: &TextShapingEngine,
    para: &str,
    font_size: f32,
    family: FontFamilyKind,
    weight: u16,
    letter_spacing: f32,
) -> Vec<f32> {
    let mut prefix = vec![0.0f32; para.len() + 1];
    if para.is_empty() {
        return prefix;
    }
    let shaped = engine.shape_text_styled(para, font_size, family, weight);
    let mut per_byte = vec![0.0f32; para.len()];
    if shaped.glyphs.is_empty() {
        for (idx, ch) in para.char_indices() {
            per_byte[idx] =
                rh_text::estimate_fallback_char_advance_px(ch, font_size) + letter_spacing;
        }
    } else {
        let mut seen = vec![false; para.len()];
        let mut glyphs_adv_sum = 0.0f32;
        for sg in &shaped.glyphs {
            let c = (sg.cluster as usize).min(para.len().saturating_sub(1));
            per_byte[c] += sg.x_advance + letter_spacing;
            seen[c] = true;
            glyphs_adv_sum += sg.x_advance;
        }
        if shaped.missing_glyph_count > 0 {
            let missing_delta = (shaped.total_advance_x - glyphs_adv_sum).max(0.0);
            let missing_chars = para.char_indices().filter(|&(idx, _)| !seen[idx]).count();
            if missing_chars > 0 {
                let per_missing = (missing_delta / missing_chars as f32) + letter_spacing;
                for (idx, ch) in para.char_indices() {
                    if !seen[idx] {
                        per_byte[idx] = if missing_delta > 0.0 {
                            per_missing
                        } else {
                            rh_text::estimate_fallback_char_advance_px(ch, font_size)
                                + letter_spacing
                        };
                    }
                }
            }
        }
    }
    let mut acc = 0.0f32;
    for i in 0..para.len() {
        acc += per_byte[i];
        prefix[i + 1] = acc;
    }
    prefix
}

/// Wraps a rich-text span via `rh_text::line_break::wrap_lines_kinsoku_with_first_width`
/// using O(1) prefix-sum shaped widths per paragraph. Returns `(should_break_before_span, spans)`.
#[allow(clippy::too_many_arguments)]
fn wrap_text_segment_kinsoku(
    engine: &TextShapingEngine,
    text: &str,
    pen_x: f32,
    wrap_w: f32,
    font_size: f32,
    family: FontFamilyKind,
    weight: u16,
    letter_spacing: f32,
) -> (bool, Vec<rh_text::line_break::LineWrapSpan>) {
    // Build per-paragraph prefix tables once across `text` so O(1) slice lookups work for every line.
    let base_ptr = text.as_ptr() as usize;
    let mut para_tables: Vec<(usize, usize, Vec<f32>)> = Vec::new();
    let mut p_start = 0usize;
    for (idx, ch) in text.char_indices() {
        if ch == '\n' {
            let p_end = if idx > p_start && text.as_bytes()[idx - 1] == b'\r' {
                idx - 1
            } else {
                idx
            };
            let pref = build_para_prefix_advances(
                engine,
                &text[p_start..p_end],
                font_size,
                family,
                weight,
                letter_spacing,
            );
            para_tables.push((p_start, p_end, pref));
            p_start = idx + 1;
        }
    }
    let tail_pref = build_para_prefix_advances(
        engine,
        &text[p_start..],
        font_size,
        family,
        weight,
        letter_spacing,
    );
    para_tables.push((p_start, text.len(), tail_pref));

    let measure_slice = |slice: &str| -> f32 {
        if slice.is_empty() {
            return 0.0;
        }
        let s_ptr = slice.as_ptr() as usize;
        if s_ptr >= base_ptr && s_ptr + slice.len() <= base_ptr + text.len() {
            let rel_s = s_ptr - base_ptr;
            let rel_e = rel_s + slice.len();
            let ti = para_tables
                .partition_point(|&(ps, pe, _)| pe < rel_s || (ps < rel_s && pe <= rel_s));
            if let Some(&(ps, pe, ref pref)) = para_tables.get(ti) {
                if rel_s >= ps && rel_e <= pe {
                    return pref[rel_e - ps] - pref[rel_s - ps];
                }
            }
        }
        let shaped = engine.shape_text_styled(slice, font_size, family, weight);
        if shaped.glyphs.is_empty() {
            slice
                .chars()
                .map(|c| rh_text::estimate_fallback_char_advance_px(c, font_size) + letter_spacing)
                .sum()
        } else {
            shaped.total_advance_x + letter_spacing * shaped.glyphs.len() as f32
        }
    };

    let mut break_before = false;
    let first_w = if wrap_w.is_finite() && pen_x > 0.0 {
        let avail = wrap_w - pen_x;
        let first_para_end = para_tables.first().map(|t| t.1).unwrap_or(text.len());
        let first_para = &text[..first_para_end];
        if !first_para.is_empty() {
            let first_opp = rh_text::line_break::find_break_opportunities(first_para)
                .into_iter()
                .next()
                .unwrap_or(first_para.len());
            let first_chunk = first_para[..first_opp].trim_end_matches(' ');
            let first_unit_w = measure_slice(first_chunk);
            if first_unit_w > avail + 0.01 && first_unit_w <= wrap_w + 0.01 {
                break_before = true;
                wrap_w
            } else if avail < font_size * 0.5 {
                break_before = true;
                wrap_w
            } else {
                avail.max(1.0)
            }
        } else {
            avail.max(1.0)
        }
    } else {
        wrap_w
    };

    let spans = rh_text::line_break::wrap_lines_kinsoku_with_first_width(
        text,
        first_w,
        wrap_w,
        measure_slice,
    );
    (break_before, spans)
}

/// Fast HarfBuzz text bounding-box measurement for Taffy `measure_func` (zero rasterization during layout!).
#[allow(clippy::too_many_arguments)]
pub fn measure_rich_text_bounds(
    atlas: &MsdfGlyphAtlas,
    markup: &str,
    max_width: Option<f32>,
    base_size: f32,
    line_height_mult: f32,
    base_family: FontFamilyKind,
    base_weight: u16,
    letter_spacing: f32,
) -> (f32, f32) {
    measure_rich_text_bounds_scaled(
        atlas,
        markup,
        max_width,
        base_size,
        line_height_mult,
        base_family,
        base_weight,
        letter_spacing,
        1.0,
    )
}

/// DPI-aware HarfBuzz text bounding-box measurement using quantized physical-pixel line heights.
#[allow(clippy::too_many_arguments)]
pub fn measure_rich_text_bounds_scaled(
    atlas: &MsdfGlyphAtlas,
    markup: &str,
    max_width: Option<f32>,
    base_size: f32,
    line_height_mult: f32,
    base_family: FontFamilyKind,
    base_weight: u16,
    letter_spacing: f32,
    dpi_scale: f32,
) -> (f32, f32) {
    use std::hash::{Hash, Hasher};
    let scale = normalize_dpi_scale(dpi_scale);
    let inv_scale = 1.0 / scale;
    let family_code = match base_family {
        FontFamilyKind::Ui => 0u8,
        FontFamilyKind::Mono => 1u8,
    };
    let mut mh = std::collections::hash_map::DefaultHasher::new();
    markup.hash(&mut mh);
    let mkey = MeasureBoundsKey {
        font_revision: atlas.engine.font_revision(),
        markup_hash: mh.finish(),
        markup_len: markup.len(),
        max_w_bits: max_width.map(f32::to_bits),
        size_bits: base_size.to_bits(),
        lh_bits: line_height_mult.to_bits(),
        family: family_code,
        weight: base_weight,
        spacing_bits: letter_spacing.to_bits(),
        dpi_scale_q100: (scale * 100.0).round() as u16,
    };
    if let Some(&cached) = atlas.measure_cache.borrow().get(&mkey) {
        return cached;
    }
    let segments =
        parse_rich_spans_styled(markup, [1.0; 4], base_size, base_family, base_weight, 0.0);
    let wrap_w = max_width.unwrap_or(f32::INFINITY).max(24.0);
    let base_metrics =
        QuantizedFontMetrics::from_engine(&atlas.engine, 0, base_size, line_height_mult, scale);
    let mut pen_x = 0.0f32;
    let mut line_y_px = 0i32;
    let mut line_h_px = base_metrics.line_height_px;
    let mut max_line_w = 0.0f32;
    for seg in segments {
        match seg {
            RichSegment::Icon { size, .. } => {
                if pen_x + size > wrap_w && pen_x > 0.0 {
                    max_line_w = max_line_w.max(pen_x);
                    pen_x = 0.0;
                    line_y_px += line_h_px;
                }
                pen_x += size + 4.0;
                max_line_w = max_line_w.max(pen_x);
            }
            RichSegment::Text { text, style } => {
                let seg_m = QuantizedFontMetrics::from_engine(
                    &atlas.engine,
                    0,
                    style.font_size,
                    line_height_mult,
                    scale,
                );
                line_h_px = line_h_px.max(seg_m.line_height_px);
                let (break_before, wrapped_spans) = wrap_text_segment_kinsoku(
                    &atlas.engine,
                    &text,
                    pen_x,
                    wrap_w,
                    style.font_size,
                    style.font_family,
                    style.font_weight,
                    letter_spacing,
                );
                if break_before && pen_x > 0.0 {
                    max_line_w = max_line_w.max(pen_x);
                    pen_x = 0.0;
                    line_y_px += line_h_px;
                }
                for (si, span) in wrapped_spans.iter().enumerate() {
                    if si > 0 {
                        max_line_w = max_line_w.max(pen_x);
                        pen_x = 0.0;
                        line_y_px += line_h_px;
                    }
                    pen_x += span.width;
                    max_line_w = max_line_w.max(pen_x);
                }
            }
        }
    }
    let res = (
        (max_line_w.max(pen_x) * scale).ceil() * inv_scale + inv_scale,
        (line_y_px + line_h_px).max(base_metrics.line_height_px) as f32 * inv_scale,
    );
    let mut cache = atlas.measure_cache.borrow_mut();
    if cache.len() >= 4096 {
        cache.clear();
    }
    cache.insert(mkey, res);
    res
}

/// Dual-Track Adaptive Rich-Text Layout Engine (backwards-compatible wrapper over `layout_rich_text_v2`).
#[allow(clippy::too_many_arguments)]
pub fn layout_rich_text(
    atlas: &mut MsdfGlyphAtlas,
    coverage_atlas: &mut CoverageGlyphAtlas,
    markup: &str,
    max_width: Option<f32>,
    base_color: [f32; 4],
    base_size: f32,
    line_height_mult: f32,
    base_family: FontFamilyKind,
    base_weight: u16,
    base_emissive: f32,
    letter_spacing: f32,
    text_align: &str,
    rtl: bool,
    dpi_scale: f32,
    allow_coverage_track: bool,
    time_s: f32,
    visible_chars_limit: Option<usize>,
) -> LaidOutRichText {
    layout_rich_text_v2(
        atlas,
        coverage_atlas,
        None,
        markup,
        max_width,
        base_color,
        base_size,
        line_height_mult,
        base_family,
        base_weight,
        base_emissive,
        letter_spacing,
        text_align,
        rtl,
        dpi_scale,
        allow_coverage_track,
        UiFontRenderMode::Auto,
        [0.0; 4],
        0.0,
        false,
        time_s,
        visible_chars_limit,
    )
}

/// Tri-Track Adaptive Rich-Text Layout Engine (`UI2-04` + `UI2-06`):
/// - Track A: `swash` Hinted R8 coverage (`<= 24dp`, axis-aligned)
/// - Track B: `msdfgen` 48×48 3-channel RGBA8 MSDF
/// - Track C: `msdfgen` 48×48 single-channel `R8_UNORM` SDF (75% VRAM reduction!)
/// Uses true font `cap_height_em` & CJK `cjk_ink_mid_em` optical baseline centering!
#[allow(clippy::too_many_arguments)]
pub fn layout_rich_text_v2(
    atlas: &mut MsdfGlyphAtlas,
    coverage_atlas: &mut CoverageGlyphAtlas,
    mut sdf_r8_atlas: Option<&mut SdfR8GlyphAtlas>,
    markup: &str,
    max_width: Option<f32>,
    base_color: [f32; 4],
    base_size: f32,
    line_height_mult: f32,
    base_family: FontFamilyKind,
    base_weight: u16,
    base_emissive: f32,
    letter_spacing: f32,
    text_align: &str,
    rtl: bool,
    dpi_scale: f32,
    allow_coverage_track: bool,
    font_render: UiFontRenderMode,
    base_outline_color: [f32; 4],
    base_outline_width: f32,
    base_shadow: bool,
    time_s: f32,
    visible_chars_limit: Option<usize>,
) -> LaidOutRichText {
    let mut segments = parse_rich_spans_styled(
        markup,
        base_color,
        base_size,
        base_family,
        base_weight,
        base_emissive,
    );
    // Apply CSS-level text-outline / text-shadow defaults onto parsed spans
    if base_outline_width > 0.001 || base_shadow {
        for seg in &mut segments {
            if let RichSegment::Text { style, .. } = seg {
                if base_outline_width > 0.001 && style.outline_width <= 0.001 {
                    style.outline_width = base_outline_width;
                    style.outline_color = base_outline_color;
                }
                if base_shadow {
                    style.shadow_enabled = true;
                }
            }
        }
    }
    let scale = normalize_dpi_scale(dpi_scale);
    let inv_scale = 1.0 / scale;
    let snap_px = |v: f32| snap_dp_to_physical_px(v, scale);

    let wrap_w = max_width.unwrap_or(f32::INFINITY).max(24.0);
    let base_metrics =
        QuantizedFontMetrics::from_engine(&atlas.engine, 0, base_size, line_height_mult, scale);
    let mut pen_x = 0.0f32;
    let mut line_y_px = 0i32;
    let mut line_h_px = base_metrics.line_height_px;
    let mut max_line_w = 0.0f32;
    let mut char_counter = 0usize;

    let mut glyphs_out: Vec<PositionedGlyph> = Vec::new();
    let mut icons_out: Vec<(String, [f32; 4], [f32; 4])> = Vec::new();
    let mut line_start_glyph_idx = 0usize;

    let finish_line = |glyphs: &mut [PositionedGlyph],
                       start_idx: usize,
                       cur_w: f32,
                       box_w: Option<f32>,
                       align: &str,
                       is_rtl: bool| {
        if let Some(bw) = box_w {
            if bw.is_finite() && bw > cur_w {
                let raw_shift = match (align, is_rtl) {
                    ("center", _) => (bw - cur_w) * 0.5,
                    ("right", _) | (_, true) => bw - cur_w,
                    _ => 0.0,
                };
                if raw_shift.abs() > 0.01 {
                    let snapped_shift = snap_dp_to_physical_px(raw_shift, scale);
                    for g in &mut glyphs[start_idx..] {
                        let s = if g.is_coverage || allow_coverage_track {
                            snapped_shift
                        } else {
                            raw_shift
                        };
                        g.x0 += s;
                        g.x1 += s;
                    }
                }
            }
        }
    };

    for seg in segments {
        match seg {
            RichSegment::Icon { id, size, color } => {
                if pen_x + size > wrap_w && pen_x > 0.0 {
                    finish_line(
                        &mut glyphs_out,
                        line_start_glyph_idx,
                        pen_x,
                        max_width,
                        text_align,
                        rtl,
                    );
                    max_line_w = max_line_w.max(pen_x);
                    pen_x = 0.0;
                    line_y_px += line_h_px;
                    line_start_glyph_idx = glyphs_out.len();
                }
                let line_y = line_y_px as f32 * inv_scale;
                let line_h = line_h_px as f32 * inv_scale;
                let iy = snap_px(line_y + (line_h - size) * 0.5);
                icons_out.push((id, [snap_px(pen_x), iy, size, size], color));
                pen_x += size + 4.0;
                max_line_w = max_line_w.max(pen_x);
            }
            RichSegment::Text { text, style } => {
                let seg_m = QuantizedFontMetrics::from_engine(
                    &atlas.engine,
                    0,
                    style.font_size,
                    line_height_mult,
                    scale,
                );
                line_h_px = line_h_px.max(seg_m.line_height_px);
                let physical_px = style.font_size * scale;
                // Tri-Track Adaptive Routing (`UI2-04` + HiDPI 4K/Retina):
                // - Explicit `font-render: sdf-r8` -> Track C (2048x2048 R8_UNORM SDF, 75% VRAM reduction!)
                // - Track A (Hinted R8 Coverage): crisp small UI text (<=24dp logical AND <=48px physical)
                // - Track B (48x48 MSDF): large display text, transformed/3D, outlined, or animated
                let cov_max_px = coverage_atlas.max_physical_px.max(8.0);
                let use_gpu_vector =
                    use_vector_text(font_render, atlas.prefer_gpu_vector, style.outline_width);
                let use_sdf_r8 = !use_gpu_vector
                    && font_render == UiFontRenderMode::SdfR8
                    && sdf_r8_atlas.is_some();
                let use_coverage = !use_gpu_vector
                    && !use_sdf_r8
                    && font_render != UiFontRenderMode::Msdf
                    && (font_render == UiFontRenderMode::Coverage
                        || (allow_coverage_track
                            && style.font_size <= 24.0
                            && physical_px <= cov_max_px
                            && style.outline_width <= 0.001
                            && style.wave_amp <= 0.001
                            && style.shake_amp <= 0.001));

                // Reference primary Latin cap-height for true optical vertical centering (`UI2-06`)
                let (primary_cap_em, _) = atlas.engine.font_optical_metrics_em(0);

                let (break_before, wrapped_spans) = wrap_text_segment_kinsoku(
                    &atlas.engine,
                    &text,
                    pen_x,
                    wrap_w,
                    style.font_size,
                    style.font_family,
                    style.font_weight,
                    letter_spacing,
                );
                if break_before && pen_x > 0.0 {
                    finish_line(
                        &mut glyphs_out,
                        line_start_glyph_idx,
                        pen_x,
                        max_width,
                        text_align,
                        rtl,
                    );
                    max_line_w = max_line_w.max(pen_x);
                    pen_x = 0.0;
                    line_y_px += line_h_px;
                    line_start_glyph_idx = glyphs_out.len();
                }

                for (si, span) in wrapped_spans.iter().enumerate() {
                    if si > 0 {
                        finish_line(
                            &mut glyphs_out,
                            line_start_glyph_idx,
                            pen_x,
                            max_width,
                            text_align,
                            rtl,
                        );
                        max_line_w = max_line_w.max(pen_x);
                        pen_x = 0.0;
                        line_y_px += line_h_px;
                        line_start_glyph_idx = glyphs_out.len();
                    }
                    let raw_line = &text[span.byte_start..span.byte_end];
                    let shaped = atlas.engine.shape_text_styled(
                        raw_line,
                        style.font_size,
                        style.font_family,
                        style.font_weight,
                    );
                    for sg in &shaped.glyphs {
                        if let Some(limit) = visible_chars_limit {
                            if char_counter >= limit {
                                break;
                            }
                        }
                        let adv = sg.x_advance + letter_spacing;

                        let sz = style.font_size;
                        // True optical vertical centering with quantized physical-pixel baseline (`UI2-06`):
                        // Aligns Latin cap-height AND CJK ideographic ink center symmetrically around line_y + line_h/2,
                        // snapping cap-height and baseline offset to physical pixels so multi-line text has zero +1px leading jitter.
                        let (font_cap_em, cjk_ink_mid_em) =
                            atlas.engine.font_optical_metrics_em(sg.font_index);
                        let cap_em = if sg.is_cjk_fallback {
                            primary_cap_em
                        } else {
                            font_cap_em
                        };
                        let cap_px = (cap_em.clamp(0.25, 0.98) * sz * scale).round().max(1.0);
                        let adjust_px = if sg.is_cjk_fallback {
                            ((cjk_ink_mid_em * sz * scale) - cap_px * 0.5)
                                .clamp(-0.08 * sz * scale, 0.12 * sz * scale)
                        } else {
                            0.0
                        };
                        let baseline_off_px =
                            ((line_h_px as f32 + cap_px) * 0.5 + adjust_px).round();
                        let cur_base_y = (line_y_px as f32 + baseline_off_px) * inv_scale;

                        let mut emitted_primary = false;
                        if use_gpu_vector
                            || atlas.engine.has_color_glyph(sg.font_index, sg.glyph_id)
                        {
                            let mut anim_dx = 0.0f32;
                            let mut anim_dy = 0.0f32;
                            if style.wave_amp > 0.0 {
                                anim_dy += (time_s * style.wave_freq + char_counter as f32 * 0.65)
                                    .sin()
                                    * style.wave_amp;
                            }
                            if style.shake_amp > 0.0 {
                                let seed = (time_s * 37.0 + char_counter as f32 * 13.7).sin();
                                let seed2 = (time_s * 53.0 + char_counter as f32 * 29.3).cos();
                                anim_dx += seed * style.shake_amp;
                                anim_dy += seed2 * style.shake_amp;
                            }
                            let axis_aligned = allow_coverage_track
                                && style.wave_amp <= 0.001
                                && style.shake_amp <= 0.001;
                            let y = if axis_aligned {
                                snap_px(cur_base_y)
                            } else {
                                cur_base_y
                            };
                            emit_vector_text(
                                atlas,
                                &mut glyphs_out,
                                sg,
                                &style,
                                [pen_x + sg.x_offset + anim_dx, y - sg.y_offset + anim_dy],
                                physical_px,
                                inv_scale,
                                axis_aligned,
                            );
                            emitted_primary = true;
                        }
                        if !emitted_primary && use_coverage {
                            // Track A: Physical-pixel Hinted R8 coverage rasterization with strict pixel-grid snapping!
                            let cached = coverage_atlas.get_or_rasterize(
                                &mut atlas.engine,
                                sg.font_index,
                                sg.glyph_id,
                                physical_px,
                                style.font_weight,
                            );
                            if cached.has_bitmap {
                                let base_y_snap = snap_px(cur_base_y);
                                let pen_x_snap = snap_px(pen_x + sg.x_offset);
                                let y_off_snap = snap_px(sg.y_offset);
                                let gx0 = pen_x_snap + (cached.left_px as f32) * inv_scale;
                                let gy0 =
                                    base_y_snap - y_off_snap - (cached.top_px as f32) * inv_scale;
                                let gx1 = gx0 + (cached.width_px as f32) * inv_scale;
                                let gy1 = gy0 + (cached.height_px as f32) * inv_scale;

                                if style.shadow_enabled {
                                    glyphs_out.push(PositionedGlyph {
                                        x0: gx0 + inv_scale,
                                        y0: gy0 + inv_scale,
                                        x1: gx1 + inv_scale,
                                        y1: gy1 + inv_scale,
                                        uv_min: cached.uv_min,
                                        uv_max: cached.uv_max,
                                        color_top: [0.0, 0.0, 0.0, 0.65],
                                        color_bot: [0.0, 0.0, 0.0, 0.65],
                                        outline_color: [0.0; 4],
                                        outline_width: 0.0,
                                        bold_bias: 0.0,
                                        emissive: 0.0,
                                        px_range: 0.0,
                                        is_coverage: true,
                                        track: GlyphRenderTrack::Coverage,
                                        vector_curve_offset: 0,
                                        vector_stem_offset: 0,
                                        vector_meta_em_ppem: 0,
                                        vector_flags: 0,
                                    });
                                }

                                glyphs_out.push(PositionedGlyph {
                                    x0: gx0,
                                    y0: gy0,
                                    x1: gx1,
                                    y1: gy1,
                                    uv_min: cached.uv_min,
                                    uv_max: cached.uv_max,
                                    color_top: style.color,
                                    color_bot: style.grad_color.unwrap_or(style.color),
                                    outline_color: [0.0; 4],
                                    outline_width: 0.0,
                                    bold_bias: 0.0,
                                    emissive: style.emissive,
                                    px_range: 0.0,
                                    is_coverage: true,
                                    track: GlyphRenderTrack::Coverage,
                                    vector_curve_offset: 0,
                                    vector_stem_offset: 0,
                                    vector_meta_em_ppem: 0,
                                    vector_flags: 0,
                                });
                                emitted_primary = true;
                            }
                        }
                        if !emitted_primary {
                            // Track B (48x48 RGBA8 MSDF) or Track C (48x48 single-channel R8_UNORM SDF, 75% VRAM reduction!),
                            // plus seamless fallback if Track A coverage shelf fills up mid-frame!
                            let (cached, raw_px_range, track) = if use_sdf_r8 {
                                let r8a = sdf_r8_atlas.as_deref_mut().unwrap();
                                let c = r8a.get_or_rasterize(
                                    &atlas.engine,
                                    sg.font_index,
                                    sg.glyph_id,
                                    style.font_weight,
                                );
                                (c, r8a.px_range as f32, GlyphRenderTrack::SdfR8)
                            } else {
                                let c = atlas.get_or_rasterize(
                                    sg.font_index,
                                    sg.glyph_id,
                                    style.font_weight,
                                );
                                (c, atlas.px_range as f32, GlyphRenderTrack::Msdf)
                            };
                            if cached.has_outline {
                                let mut anim_dx = 0.0f32;
                                let mut anim_dy = 0.0f32;
                                if style.wave_amp > 0.0 {
                                    anim_dy += (time_s * style.wave_freq
                                        + char_counter as f32 * 0.65)
                                        .sin()
                                        * style.wave_amp;
                                }
                                if style.shake_amp > 0.0 {
                                    let seed = (time_s * 37.0 + char_counter as f32 * 13.7).sin();
                                    let seed2 = (time_s * 53.0 + char_counter as f32 * 29.3).cos();
                                    anim_dx += seed * style.shake_amp;
                                    anim_dy += seed2 * style.shake_amp;
                                }

                                let gx0 = pen_x + sg.x_offset + cached.plane_em[0] * sz + anim_dx;
                                let gx1 = pen_x + sg.x_offset + cached.plane_em[2] * sz + anim_dx;
                                let gy0 =
                                    cur_base_y - sg.y_offset - cached.plane_em[3] * sz + anim_dy;
                                let gy1 =
                                    cur_base_y - sg.y_offset - cached.plane_em[1] * sz + anim_dy;
                                let fallback_bold_bias =
                                    if !sg.has_native_weight && style.font_weight >= 600 {
                                        0.025
                                    } else {
                                        0.0
                                    };

                                if style.shadow_enabled {
                                    glyphs_out.push(PositionedGlyph {
                                        x0: gx0 + 1.5,
                                        y0: gy0 + 2.0,
                                        x1: gx1 + 1.5,
                                        y1: gy1 + 2.0,
                                        uv_min: cached.uv_min,
                                        uv_max: cached.uv_max,
                                        color_top: [0.0, 0.0, 0.0, 0.62],
                                        color_bot: [0.0, 0.0, 0.0, 0.62],
                                        outline_color: [0.0; 4],
                                        outline_width: 0.0,
                                        bold_bias: fallback_bold_bias,
                                        emissive: 0.0,
                                        px_range: raw_px_range,
                                        is_coverage: false,
                                        track,
                                        vector_curve_offset: 0,
                                        vector_stem_offset: 0,
                                        vector_meta_em_ppem: 0,
                                        vector_flags: 0,
                                    });
                                }

                                glyphs_out.push(PositionedGlyph {
                                    x0: gx0,
                                    y0: gy0,
                                    x1: gx1,
                                    y1: gy1,
                                    uv_min: cached.uv_min,
                                    uv_max: cached.uv_max,
                                    color_top: style.color,
                                    color_bot: style.grad_color.unwrap_or(style.color),
                                    outline_color: style.outline_color,
                                    outline_width: style.outline_width,
                                    bold_bias: fallback_bold_bias,
                                    emissive: style.emissive,
                                    px_range: raw_px_range,
                                    is_coverage: false,
                                    track,
                                    vector_curve_offset: 0,
                                    vector_stem_offset: 0,
                                    vector_meta_em_ppem: 0,
                                    vector_flags: 0,
                                });
                            }
                        }
                        pen_x += adv;
                        max_line_w = max_line_w.max(pen_x);
                        char_counter += 1;
                    }
                    if shaped.glyphs.is_empty() && !raw_line.is_empty() {
                        pen_x += span.width;
                        max_line_w = max_line_w.max(pen_x);
                    }
                }
            }
        }
    }

    finish_line(
        &mut glyphs_out,
        line_start_glyph_idx,
        pen_x,
        max_width,
        text_align,
        rtl,
    );
    max_line_w = max_line_w.max(pen_x);
    let total_h = (line_y_px + line_h_px).max(base_metrics.line_height_px) as f32 * inv_scale;
    LaidOutRichText {
        width: max_line_w,
        height: total_h,
        metrics: base_metrics,
        glyphs: glyphs_out,
        inline_icons: icons_out,
    }
}

/// Maps horizontal East-Asian punctuation to its Unicode vertical presentation form (`U+FE10..=U+FE4F`).
#[inline]
pub fn map_vertical_punctuation(ch: char) -> Option<char> {
    match ch {
        '「' => Some('﹁'),
        '」' => Some('﹂'),
        '『' => Some('﹃'),
        '』' => Some('﹄'),
        '（' => Some('︵'),
        '）' => Some('︶'),
        '【' => Some('︻'),
        '】' => Some('︼'),
        '《' => Some('︽'),
        '》' => Some('︾'),
        '〈' => Some('︿'),
        '〉' => Some('﹀'),
        '〔' => Some('︹'),
        '〕' => Some('︺'),
        '—' => Some('︱'),
        '…' => Some('︙'),
        _ => None,
    }
}

/// Returns the vertical presentation glyph for `ch` if supported by loaded fonts, else falls back to `ch`.
#[inline]
pub fn resolve_vertical_char(
    engine: &TextShapingEngine,
    ch: char,
    family: FontFamilyKind,
    weight: u16,
) -> char {
    if let Some(vert) = map_vertical_punctuation(ch) {
        if engine.has_glyph(vert, family, weight) {
            return vert;
        }
    }
    ch
}

#[inline]
fn vertical_char_advance(ch: char, font_size: f32, letter_spacing: f32) -> f32 {
    if ch.is_control() {
        0.0
    } else if ch == ' ' || ch == '\t' {
        font_size * 0.5 + letter_spacing
    } else {
        font_size + letter_spacing
    }
}

/// Measures `(width, height)` for `writing-mode: vertical-rl` text (columns stack top-to-bottom and
/// wrap right-to-left obeying East-Asian Kinsoku rules).
#[allow(clippy::too_many_arguments)]
pub fn measure_vertical_rl_bounds_scaled(
    atlas: &MsdfGlyphAtlas,
    markup: &str,
    max_height: Option<f32>,
    base_size: f32,
    line_height_mult: f32,
    base_family: FontFamilyKind,
    base_weight: u16,
    letter_spacing: f32,
    dpi_scale: f32,
) -> (f32, f32) {
    let scale = normalize_dpi_scale(dpi_scale);
    let inv_scale = 1.0 / scale;
    let segments =
        parse_rich_spans_styled(markup, [1.0; 4], base_size, base_family, base_weight, 0.0);
    let base_metrics =
        QuantizedFontMetrics::from_engine(&atlas.engine, 0, base_size, line_height_mult, scale);

    let mut plain = String::new();
    let mut char_adv_by_byte: Vec<(usize, f32)> = Vec::new();
    let mut max_col_step_px = base_metrics.line_height_px;
    for seg in segments {
        if let RichSegment::Text { text, style } = seg {
            let sm = QuantizedFontMetrics::from_engine(
                &atlas.engine,
                0,
                style.font_size,
                line_height_mult,
                scale,
            );
            max_col_step_px = max_col_step_px.max(sm.line_height_px);
            for ch in text.chars() {
                let b = plain.len();
                plain.push(ch);
                char_adv_by_byte.push((
                    b,
                    vertical_char_advance(ch, style.font_size, letter_spacing),
                ));
            }
        }
    }

    let col_step = max_col_step_px as f32 * inv_scale;
    if plain.is_empty() {
        return (col_step, base_size.max(8.0));
    }

    let wrap_h = max_height.unwrap_or(f32::INFINITY).max(base_size.max(12.0));
    let base_ptr = plain.as_ptr() as usize;
    let mut prefix = vec![0.0f32; plain.len() + 1];
    let mut per_byte = vec![0.0f32; plain.len()];
    for &(b, adv) in &char_adv_by_byte {
        if b < per_byte.len() {
            per_byte[b] = adv;
        }
    }
    let mut acc = 0.0f32;
    for i in 0..plain.len() {
        acc += per_byte[i];
        prefix[i + 1] = acc;
    }

    let cols = rh_text::line_break::wrap_lines_kinsoku(&plain, wrap_h, |slice| {
        if slice.is_empty() {
            return 0.0;
        }
        let sp = slice.as_ptr() as usize;
        if sp >= base_ptr && sp + slice.len() <= base_ptr + plain.len() {
            let rs = sp - base_ptr;
            let re = rs + slice.len();
            prefix[re] - prefix[rs]
        } else {
            slice
                .chars()
                .map(|c| vertical_char_advance(c, base_size, letter_spacing))
                .sum()
        }
    });

    let col_count = cols.len().max(1);
    let max_col_h = cols
        .iter()
        .map(|c| c.width)
        .fold(0.0f32, f32::max)
        .max(base_size);
    let total_w = (col_count as f32 * col_step * scale).ceil() * inv_scale;
    let total_h = (max_col_h * scale).ceil() * inv_scale;
    (total_w, total_h)
}

/// Lays out East-Asian vertical (`writing-mode: vertical-rl`) glyphs:
/// - Characters stack top-to-bottom (`y` increases per character down each column).
/// - Columns wrap right-to-left (`x` decreases by `col_step` per wrapped column or `\n`).
/// - Maps horizontal CJK punctuation (`「」『』（）【】《》—…`) to vertical presentation forms
///   when supported by the active font, with safe fallback otherwise.
/// - Obeys Kinsoku rules vertically via `rh_text::line_break::wrap_lines_kinsoku`.
#[allow(clippy::too_many_arguments)]
pub fn layout_vertical_rl_glyphs(
    atlas: &mut MsdfGlyphAtlas,
    coverage_atlas: &mut CoverageGlyphAtlas,
    mut sdf_r8_atlas: Option<&mut SdfR8GlyphAtlas>,
    markup: &str,
    box_width: Option<f32>,
    max_height: Option<f32>,
    base_color: [f32; 4],
    base_size: f32,
    line_height_mult: f32,
    base_family: FontFamilyKind,
    base_weight: u16,
    base_emissive: f32,
    letter_spacing: f32,
    dpi_scale: f32,
    allow_coverage_track: bool,
    font_render: UiFontRenderMode,
    base_outline_color: [f32; 4],
    base_outline_width: f32,
    base_shadow: bool,
    time_s: f32,
) -> LaidOutRichText {
    let mut segments = parse_rich_spans_styled(
        markup,
        base_color,
        base_size,
        base_family,
        base_weight,
        base_emissive,
    );
    if base_outline_width > 0.001 || base_shadow {
        for seg in &mut segments {
            if let RichSegment::Text { style, .. } = seg {
                if base_outline_width > 0.001 && style.outline_width <= 0.001 {
                    style.outline_width = base_outline_width;
                    style.outline_color = base_outline_color;
                }
                if base_shadow {
                    style.shadow_enabled = true;
                }
            }
        }
    }

    let scale = normalize_dpi_scale(dpi_scale);
    let inv_scale = 1.0 / scale;
    let snap_px = |v: f32| snap_dp_to_physical_px(v, scale);
    let base_metrics =
        QuantizedFontMetrics::from_engine(&atlas.engine, 0, base_size, line_height_mult, scale);

    // Flatten rich spans into a single UTF-8 string + per-char style table so Kinsoku wrapping
    // works uniformly across span boundaries and explicit newlines.
    let mut plain = String::new();
    let mut char_entries: Vec<(usize, char, RichSpanStyle)> = Vec::new();
    let mut col_step_px = base_metrics.line_height_px;
    for seg in segments {
        if let RichSegment::Text { text, style } = seg {
            let sm = QuantizedFontMetrics::from_engine(
                &atlas.engine,
                0,
                style.font_size,
                line_height_mult,
                scale,
            );
            col_step_px = col_step_px.max(sm.line_height_px);
            for ch in text.chars() {
                let b = plain.len();
                plain.push(ch);
                char_entries.push((b, ch, style.clone()));
            }
        }
    }

    let col_step = col_step_px as f32 * inv_scale;
    if plain.is_empty() {
        return LaidOutRichText {
            width: col_step,
            height: base_size.max(8.0),
            metrics: base_metrics,
            glyphs: Vec::new(),
            inline_icons: Vec::new(),
        };
    }

    // Treat the complete cluster as one vertical cell, including across span
    // boundaries. Its first scalar owns the style and the advance.
    use unicode_segmentation::UnicodeSegmentation;
    let mut starts = plain.grapheme_indices(true).map(|(i, _)| i).peekable();
    char_entries.retain(|(i, _, _)| starts.next_if_eq(i).is_some());
    let mut per_byte = vec![0.0f32; plain.len()];
    for &(b, ch, ref st) in &char_entries {
        if b < per_byte.len() {
            per_byte[b] = vertical_char_advance(ch, st.font_size, letter_spacing);
        }
    }
    let mut prefix = vec![0.0f32; plain.len() + 1];
    let mut acc = 0.0f32;
    for i in 0..plain.len() {
        acc += per_byte[i];
        prefix[i + 1] = acc;
    }

    let wrap_h = max_height.unwrap_or(f32::INFINITY).max(base_size.max(12.0));
    let base_ptr = plain.as_ptr() as usize;
    let cols = rh_text::line_break::wrap_lines_kinsoku(&plain, wrap_h, |slice| {
        if slice.is_empty() {
            return 0.0;
        }
        let sp = slice.as_ptr() as usize;
        if sp >= base_ptr && sp + slice.len() <= base_ptr + plain.len() {
            let rs = sp - base_ptr;
            let re = rs + slice.len();
            prefix[re] - prefix[rs]
        } else {
            slice
                .chars()
                .map(|c| vertical_char_advance(c, base_size, letter_spacing))
                .sum()
        }
    });

    let col_count = cols.len().max(1);
    let total_w = col_count as f32 * col_step;
    let origin_right = box_width
        .filter(|w| w.is_finite())
        .unwrap_or(total_w)
        .max(total_w);
    let (primary_cap_em, _) = atlas.engine.font_optical_metrics_em(0);

    let mut glyphs_out: Vec<PositionedGlyph> = Vec::new();
    let mut max_col_h = 0.0f32;
    let mut char_counter = 0usize;
    let mut tmp_char_buf = [0u8; 4];

    for (ci, col_span) in cols.iter().enumerate() {
        // Right-to-left column X: column 0 sits rightmost, subsequent columns move left.
        let col_left_x = origin_right - (ci as f32 + 1.0) * col_step;
        let mut pen_y = 0.0f32;

        let first_e = char_entries.partition_point(|&(b, _, _)| b < col_span.byte_start);
        for (idx, &(b, raw_ch, ref style)) in char_entries.iter().enumerate().skip(first_e) {
            if b >= col_span.byte_end {
                break;
            }
            let sz = style.font_size;
            let v_adv = vertical_char_advance(raw_ch, sz, letter_spacing);
            if raw_ch.is_whitespace() {
                pen_y += v_adv;
                max_col_h = max_col_h.max(pen_y);
                char_counter += 1;
                continue;
            }

            let eff_ch =
                resolve_vertical_char(&atlas.engine, raw_ch, style.font_family, style.font_weight);
            let end = char_entries.get(idx + 1).map_or(plain.len(), |e| e.0);
            let ch_str: &str = if end - b == raw_ch.len_utf8() {
                eff_ch.encode_utf8(&mut tmp_char_buf)
            } else {
                &plain[b..end]
            };
            let shaped =
                atlas
                    .engine
                    .shape_text_styled(ch_str, sz, style.font_family, style.font_weight);

            let physical_px = sz * scale;
            let cov_max_px = coverage_atlas.max_physical_px.max(8.0);
            let use_gpu_vector =
                use_vector_text(font_render, atlas.prefer_gpu_vector, style.outline_width);
            let use_sdf_r8 =
                !use_gpu_vector && font_render == UiFontRenderMode::SdfR8 && sdf_r8_atlas.is_some();
            let use_coverage = !use_gpu_vector
                && !use_sdf_r8
                && font_render != UiFontRenderMode::Msdf
                && (font_render == UiFontRenderMode::Coverage
                    || (allow_coverage_track
                        && sz <= 24.0
                        && physical_px <= cov_max_px
                        && style.outline_width <= 0.001
                        && style.wave_amp <= 0.001
                        && style.shake_amp <= 0.001));

            for sg in &shaped.glyphs {
                // Center glyph horizontally inside the column cell and stack baseline down `pen_y`.
                let pen_x = col_left_x + ((col_step - sg.x_advance) * 0.5).max(0.0);
                let (font_cap_em, cjk_ink_mid_em) =
                    atlas.engine.font_optical_metrics_em(sg.font_index);
                let cap_em = if sg.is_cjk_fallback {
                    primary_cap_em
                } else {
                    font_cap_em
                };
                let cap_px = (cap_em.clamp(0.25, 0.98) * sz * scale).round().max(1.0);
                let adjust_px = if sg.is_cjk_fallback {
                    ((cjk_ink_mid_em * sz * scale) - cap_px * 0.5)
                        .clamp(-0.08 * sz * scale, 0.12 * sz * scale)
                } else {
                    0.0
                };
                let cell_h_px = (v_adv * scale).round().max(1.0);
                let baseline_off_px = ((cell_h_px + cap_px) * 0.5 + adjust_px).round();
                let cur_base_y = pen_y + baseline_off_px * inv_scale;

                let mut emitted_primary = false;
                if use_gpu_vector || atlas.engine.has_color_glyph(sg.font_index, sg.glyph_id) {
                    let axis_aligned =
                        allow_coverage_track && style.wave_amp <= 0.001 && style.shake_amp <= 0.001;
                    let y = if axis_aligned {
                        snap_px(cur_base_y)
                    } else {
                        cur_base_y
                    };
                    emit_vector_text(
                        atlas,
                        &mut glyphs_out,
                        sg,
                        &style,
                        [pen_x + sg.x_offset, y - sg.y_offset],
                        physical_px,
                        inv_scale,
                        axis_aligned,
                    );
                    emitted_primary = true;
                }
                if !emitted_primary && use_coverage {
                    let cached = coverage_atlas.get_or_rasterize(
                        &mut atlas.engine,
                        sg.font_index,
                        sg.glyph_id,
                        physical_px,
                        style.font_weight,
                    );
                    if cached.has_bitmap {
                        let base_y_snap = snap_px(cur_base_y);
                        let pen_x_snap = snap_px(pen_x + sg.x_offset);
                        let y_off_snap = snap_px(sg.y_offset);
                        let gx0 = pen_x_snap + (cached.left_px as f32) * inv_scale;
                        let gy0 = base_y_snap - y_off_snap - (cached.top_px as f32) * inv_scale;
                        let gx1 = gx0 + (cached.width_px as f32) * inv_scale;
                        let gy1 = gy0 + (cached.height_px as f32) * inv_scale;
                        glyphs_out.push(PositionedGlyph {
                            x0: gx0,
                            y0: gy0,
                            x1: gx1,
                            y1: gy1,
                            uv_min: cached.uv_min,
                            uv_max: cached.uv_max,
                            color_top: style.color,
                            color_bot: style.grad_color.unwrap_or(style.color),
                            outline_color: [0.0; 4],
                            outline_width: 0.0,
                            bold_bias: 0.0,
                            emissive: style.emissive,
                            px_range: 0.0,
                            is_coverage: true,
                            track: GlyphRenderTrack::Coverage,
                            vector_curve_offset: 0,
                            vector_stem_offset: 0,
                            vector_meta_em_ppem: 0,
                            vector_flags: 0,
                        });
                        emitted_primary = true;
                    }
                }
                if !emitted_primary {
                    let (cached, raw_px_range, track) = if use_sdf_r8 {
                        let r8a = sdf_r8_atlas.as_deref_mut().unwrap();
                        let c = r8a.get_or_rasterize(
                            &atlas.engine,
                            sg.font_index,
                            sg.glyph_id,
                            style.font_weight,
                        );
                        (c, r8a.px_range as f32, GlyphRenderTrack::SdfR8)
                    } else {
                        let c =
                            atlas.get_or_rasterize(sg.font_index, sg.glyph_id, style.font_weight);
                        (c, atlas.px_range as f32, GlyphRenderTrack::Msdf)
                    };
                    if cached.has_outline {
                        let mut anim_dy = 0.0f32;
                        if style.wave_amp > 0.0 {
                            anim_dy += (time_s * style.wave_freq + char_counter as f32 * 0.65)
                                .sin()
                                * style.wave_amp;
                        }
                        let gx0 = pen_x + sg.x_offset + cached.plane_em[0] * sz;
                        let gx1 = pen_x + sg.x_offset + cached.plane_em[2] * sz;
                        let gy0 = cur_base_y - sg.y_offset - cached.plane_em[3] * sz + anim_dy;
                        let gy1 = cur_base_y - sg.y_offset - cached.plane_em[1] * sz + anim_dy;
                        let fallback_bold_bias =
                            if !sg.has_native_weight && style.font_weight >= 600 {
                                0.025
                            } else {
                                0.0
                            };
                        glyphs_out.push(PositionedGlyph {
                            x0: gx0,
                            y0: gy0,
                            x1: gx1,
                            y1: gy1,
                            uv_min: cached.uv_min,
                            uv_max: cached.uv_max,
                            color_top: style.color,
                            color_bot: style.grad_color.unwrap_or(style.color),
                            outline_color: style.outline_color,
                            outline_width: style.outline_width,
                            bold_bias: fallback_bold_bias,
                            emissive: style.emissive,
                            px_range: raw_px_range,
                            is_coverage: false,
                            track,
                            vector_curve_offset: 0,
                            vector_stem_offset: 0,
                            vector_meta_em_ppem: 0,
                            vector_flags: 0,
                        });
                    }
                }
            }

            pen_y += v_adv;
            max_col_h = max_col_h.max(pen_y);
            char_counter += 1;
        }
    }

    LaidOutRichText {
        width: total_w,
        height: max_col_h.max(base_size),
        metrics: base_metrics,
        glyphs: glyphs_out,
        inline_icons: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_atlas_keeps_the_flag_strike_across_cache_hits() {
        let mut engine = TextShapingEngine::new_empty();
        engine.install_platform_fallbacks();
        let mut atlas = MsdfGlyphAtlas::with_engine(256, 48, engine);
        let run = atlas.engine.shape_text("🇨🇳", 30.);
        assert_eq!(run.glyphs.len(), 1);
        let g = &run.glyphs[0];
        let tile = atlas.get_or_rasterize(g.font_index, g.glyph_id, 400);
        assert!(tile.is_color);
        let revision = atlas.dirty_version;
        assert_eq!(
            atlas
                .get_or_rasterize(g.font_index, g.glyph_id, 400)
                .cell_index,
            tile.cell_index
        );
        assert_eq!(revision, atlas.dirty_version);
        let count = atlas
            .rgba_pixels
            .chunks_exact(4)
            .filter(|p| p[0] > 155 && p[1] < 110 && p[2] < 100 && p[3] > 155)
            .count();
        assert!(count > 60);
    }

    #[cfg(windows)]
    #[test]
    fn editor_vector_atlas_preserves_color_layers() {
        let mut atlas = GpuVectorGlyphAtlas::default();
        let mut engine = TextShapingEngine::new_empty();
        engine.install_platform_fallbacks();
        for sample in ["😀", "👩🏽‍💻"] {
            let shaped = engine.shape_text(sample, 30.);
            assert_eq!(shaped.missing_glyph_count, 0);
            assert_eq!(shaped.glyphs.len(), 1);
            let g = &shaped.glyphs[0];
            let key = GlyphCacheKey {
                font_index: g.font_index,
                glyph_id: g.glyph_id,
                weight: 400,
            };
            atlas.encode(&mut engine, key, 0);
            let layers = &atlas.colors[&key];
            let colors: std::collections::HashSet<_> = layers
                .iter()
                .filter(|(g, _)| g.has_outline)
                .filter_map(|(_, c)| *c)
                .collect();
            assert!(colors.len() >= 3, "{sample} missing distinct layers");
        }
    }

    #[cfg(windows)]
    #[test]
    fn editor_mixed_colr_keeps_vectors_and_flag_tiles_on_repeat() {
        let mut engine = TextShapingEngine::new_empty();
        engine.install_platform_fallbacks();
        let mut atlas = MsdfGlyphAtlas::with_engine(256, 48, engine);
        let spans = parse_rich_spans_styled("😀🇨🇳", [1.; 4], 30., FontFamilyKind::Ui, 400, 0.);
        let RichSegment::Text { style, .. } = &spans[0] else {
            panic!("text span")
        };
        for _ in 0..2 {
            let run = atlas.engine.shape_text("😀🇨🇳", 30.);
            assert_eq!(run.glyphs.len(), 2);
            let mut out = vec![];
            emit_vector_text(
                &mut atlas,
                &mut out,
                &run.glyphs[0],
                style,
                [0.; 2],
                30.,
                1.,
                true,
            );
            assert!(out.len() > 2 && out.iter().all(|g| g.vector_meta_em_ppem != 0));
            out.clear();
            emit_vector_text(
                &mut atlas,
                &mut out,
                &run.glyphs[1],
                style,
                [30., 0.],
                30.,
                1.,
                true,
            );
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].px_range, -1.);
        }
    }

    #[test]
    fn measure_rich_text_bounds_handles_zero_font_headless_linux_cjk() {
        let mut atlas = MsdfGlyphAtlas::new(256, 32);
        atlas.engine = TextShapingEngine::new_empty();

        // Simulate headless Linux Docker without CJK system fonts:
        // "交班切换巡检员" (7 CJK glyphs * 15px = 105px) MUST exceed a 72px button so compact-fallback triggers.
        let (full_w, full_h) = measure_rich_text_bounds(
            &atlas,
            "交班切换巡检员",
            None,
            15.0,
            1.2,
            FontFamilyKind::Ui,
            400,
            0.0,
        );
        assert!(
            full_w > 72.0,
            "zero-font CJK width for '交班切换巡检员' at 15px must exceed 72px, got {full_w}"
        );
        assert!(full_h >= 18.0);

        let (compact_w, _) = measure_rich_text_bounds(
            &atlas,
            "交班",
            None,
            15.0,
            1.2,
            FontFamilyKind::Ui,
            400,
            0.0,
        );
        assert!(
            compact_w < 72.0 && compact_w >= 30.0,
            "zero-font CJK compact width for '交班' at 15px should fit within 72px, got {compact_w}"
        );

        let shaped =
            atlas
                .engine
                .shape_text_styled("交班切换巡检员", 15.0, FontFamilyKind::Ui, 400);
        assert_eq!(shaped.glyphs.len(), 0);
        assert_eq!(shaped.missing_glyph_count, 7);
        assert!(
            (shaped.total_advance_x - 105.0).abs() < 0.01,
            "expected 105.0px fallback advance, got {}",
            shaped.total_advance_x
        );
    }

    #[test]
    fn quantize_font_metrics_and_multiline_baselines_across_dpi_scales() {
        let scales = [1.0f32, 1.25, 1.5, 2.0];
        let mut atlas = MsdfGlyphAtlas::new(256, 32);
        let mut cov_atlas = CoverageGlyphAtlas::new(256);
        let mut sdf_atlas = SdfR8GlyphAtlas::new(256, 32);

        for &scale in &scales {
            let m = QuantizedFontMetrics::compute(14.0, 1.25, 0.88, -0.24, 0.72, scale);
            assert!(
                (m.ascent_dp * scale - m.ascent_px as f32).abs() < 1e-3,
                "ascent not snapped at {scale}x: dp={} px={}",
                m.ascent_dp,
                m.ascent_px
            );
            assert!(
                (m.descent_dp.abs() * scale - m.descent_px as f32).abs() < 1e-3,
                "descent not snapped at {scale}x: dp={} px={}",
                m.descent_dp,
                m.descent_px
            );
            assert!(
                (m.cap_height_dp * scale - m.cap_height_px as f32).abs() < 1e-3,
                "cap_height not snapped at {scale}x: dp={} px={}",
                m.cap_height_dp,
                m.cap_height_px
            );
            assert!(
                (m.line_height_dp * scale - m.line_height_px as f32).abs() < 1e-3,
                "line_height not snapped at {scale}x: dp={} px={}",
                m.line_height_dp,
                m.line_height_px
            );
            assert!(
                (m.baseline_offset_dp * scale - m.baseline_offset_px as f32).abs() < 1e-3,
                "baseline_offset not snapped at {scale}x: dp={} px={}",
                m.baseline_offset_dp,
                m.baseline_offset_px
            );

            let (mw, mh) = measure_rich_text_bounds_scaled(
                &atlas,
                "Alpha\nAlpha\nAlpha",
                None,
                14.0,
                1.25,
                FontFamilyKind::Ui,
                400,
                0.0,
                scale,
            );
            let laid = layout_rich_text_v2(
                &mut atlas,
                &mut cov_atlas,
                Some(&mut sdf_atlas),
                "Alpha\nAlpha\nAlpha",
                None,
                [1.0, 1.0, 1.0, 1.0],
                14.0,
                1.25,
                FontFamilyKind::Ui,
                400,
                0.0,
                0.0,
                "left",
                false,
                scale,
                true,
                UiFontRenderMode::Auto,
                [0.0; 4],
                0.0,
                false,
                0.0,
                None,
            );
            assert!(
                (laid.height - mh).abs() < 1e-3,
                "layout height ({}) != measured height ({}) at {scale}x (w={mw}/{})",
                laid.height,
                mh,
                laid.width
            );
            assert!(
                (laid.height * scale - (laid.height * scale).round()).abs() < 1e-3,
                "total height {} not physical-pixel quantized at {scale}x",
                laid.height
            );
            assert!(
                (laid.height - laid.metrics.line_height_dp * 3.0).abs() < 1e-3,
                "3-line height {} drifted from 3 * line_height_dp ({}) at {scale}x",
                laid.height,
                laid.metrics.line_height_dp * 3.0
            );

            // Each repeated "Alpha" line emits 5 glyphs (when system fonts exist),
            // so the first glyph 'A' on lines 0, 1, 2 must have constant step == line_height_dp.
            if laid.glyphs.len() == 15 {
                let y_line0 = laid.glyphs[0].y0;
                let y_line1 = laid.glyphs[5].y0;
                let y_line2 = laid.glyphs[10].y0;
                let step01 = y_line1 - y_line0;
                let step12 = y_line2 - y_line1;
                assert!(
                    (step01 - laid.metrics.line_height_dp).abs() < 1e-3
                        && (step12 - laid.metrics.line_height_dp).abs() < 1e-3,
                    "baseline steps ({step01}, {step12}) drifted from quantized line_height {} at {scale}x",
                    laid.metrics.line_height_dp
                );
                for (li, gy) in [y_line0, y_line1, y_line2].into_iter().enumerate() {
                    if laid.glyphs[li * 5].is_coverage {
                        assert!(
                            (gy * scale - (gy * scale).round()).abs() < 1e-3,
                            "coverage glyph line {li} y0={gy} not snapped to physical px at {scale}x"
                        );
                    }
                }
            }
        }
    }
}
