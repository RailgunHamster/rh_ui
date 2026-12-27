//! Pure-Rust GPU Vector Glyph Encoder (Slug Symmetric Band Layout + 32-Byte Horizontal Stem Baker).
//!
//! Zero external DLL dependencies — compiles cleanly on Windows x64, Android ARM64, and WASM using
//! `swash` unhinted outlines (TrueType quadratics, CFF/OTF cubics, and Variable Font `wght` axes).
//!
//! Texel layout (`[i16; 4]`, 8 bytes per texel, identical to `ui_vector_text.slang`):
//! - `glyph_loc + 0`: `[ext_min_x, ext_min_y, ext_max_x, ext_max_y]` in `UNITS_PER_FONT_UNIT` (4x)
//! - `glyph_loc + 1`: `[num_hbands, num_vbands, upem_i16, upem_i16]`
//! - `glyph_loc + 2 .. +2+H`: horizontal band headers `[count, right_off-32768, left_off-32768, split_x]`
//! - `glyph_loc + 2+H .. +2+H+V`: vertical band headers `[count, up_off-32768, down_off-32768, split_y]`
//! - Curves: 2 texels per quadratic Bézier (`[p1.x, p1.y, p2.x, p2.y]`, `[p3.x, p3.y, 0, 0]`)
//! - Band curve index lists: 1 texel per entry (`[rel_curve_offset - 32768, 0, 0, 0]`)
//! - Optional 32-byte horizontal stem record: 4 texels (`8` `(lo, hi)` pairs quantized in `1/8192 em`)

use std::collections::BTreeMap;
use swash::zeno::{Command, PathData};

/// Fixed-point sub-unit precision stored in `i16` curve coordinates (`1024 upem * 4 = 4096` units/em).
pub const GPU_VECTOR_UPEM: f32 = 1024.0;
pub const GPU_VECTOR_UNITS_SCALE: f32 = 4.0;
pub const GPU_VECTOR_STEM_QUANT: f32 = 8192.0;

#[derive(Clone, Debug)]
pub struct EncodedGpuVectorGlyph {
    /// Packed `[i16; 4]` texels (header + bands + curves + band lists), ready to append to GPU SSBO.
    pub texels: Vec<[i16; 4]>,
    /// Optional 32-byte horizontal stem intervals (`8` pairs `[lo, hi]` in `1/8192 em`).
    /// All zeros when no reliable horizontal stems exist.
    pub stem_bands: [i16; 16],
    /// Exact outline bounding box `[min_x, min_y, max_x, max_y]` in canonical `GPU_VECTOR_UPEM` font units.
    pub em_bounds: [f32; 4],
    /// Canonical units-per-em (`GPU_VECTOR_UPEM = 1024.0`).
    pub upem: f32,
}

impl EncodedGpuVectorGlyph {
    pub fn has_stems(&self) -> bool {
        self.stem_bands.iter().any(|&v| v != 0)
    }
}

#[derive(Clone, Copy, Debug)]
struct QuadCurve {
    p1: [i16; 2],
    p2: [i16; 2],
    p3: [i16; 2],
    min_x: i16,
    max_x: i16,
    min_y: i16,
    max_y: i16,
}

#[inline]
fn quantize_unit(v: f32) -> Option<i16> {
    if !v.is_finite() {
        return None;
    }
    let s = (v * GPU_VECTOR_UNITS_SCALE).round();
    if s < i16::MIN as f32 || s > i16::MAX as f32 {
        return None;
    }
    Some(s as i16)
}

#[inline]
fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn push_quad(
    out: &mut Vec<QuadCurve>,
    p1: [f32; 2],
    p2: [f32; 2],
    p3: [f32; 2],
) -> Result<(), String> {
    let q1 = [
        quantize_unit(p1[0]).ok_or("curve coord overflow")?,
        quantize_unit(p1[1]).ok_or("curve coord overflow")?,
    ];
    let q2 = [
        quantize_unit(p2[0]).ok_or("curve coord overflow")?,
        quantize_unit(p2[1]).ok_or("curve coord overflow")?,
    ];
    let q3 = [
        quantize_unit(p3[0]).ok_or("curve coord overflow")?,
        quantize_unit(p3[1]).ok_or("curve coord overflow")?,
    ];
    if q1 == q3 && q1 == q2 {
        return Ok(());
    }
    out.push(QuadCurve {
        p1: q1,
        p2: q2,
        p3: q3,
        min_x: q1[0].min(q2[0]).min(q3[0]),
        max_x: q1[0].max(q2[0]).max(q3[0]),
        min_y: q1[1].min(q2[1]).min(q3[1]),
        max_y: q1[1].max(q2[1]).max(q3[1]),
    });
    Ok(())
}

/// Adaptive De Casteljau cubic-to-quadratic subdivision (max error <= 0.12 font units = 0.00012 em).
fn subdivide_cubic(
    out: &mut Vec<QuadCurve>,
    p0: [f32; 2],
    c1: [f32; 2],
    c2: [f32; 2],
    p3: [f32; 2],
    depth: u8,
) -> Result<(), String> {
    // Exact upper bound on single-midpoint-quadratic deviation: sqrt(3)/36 * |p3 - 3*c2 + 3*c1 - p0|
    let dx = p3[0] - 3.0 * c2[0] + 3.0 * c1[0] - p0[0];
    let dy = p3[1] - 3.0 * c2[1] + 3.0 * c1[1] - p0[1];
    let err = 0.048112523 * (dx * dx + dy * dy).sqrt();
    if err <= 0.12 || depth >= 5 {
        let q = [
            0.75 * (c1[0] + c2[0]) - 0.25 * (p0[0] + p3[0]),
            0.75 * (c1[1] + c2[1]) - 0.25 * (p0[1] + p3[1]),
        ];
        return push_quad(out, p0, q, p3);
    }
    let m01 = lerp2(p0, c1, 0.5);
    let m12 = lerp2(c1, c2, 0.5);
    let m23 = lerp2(c2, p3, 0.5);
    let q0 = lerp2(m01, m12, 0.5);
    let q1 = lerp2(m12, m23, 0.5);
    let mid = lerp2(q0, q1, 0.5);
    subdivide_cubic(out, p0, m01, q0, mid, depth + 1)?;
    subdivide_cubic(out, mid, q1, m23, p3, depth + 1)
}

#[inline]
fn encode_rel_offset(offset: usize) -> Result<i16, String> {
    if offset > 65_535 {
        return Err(format!(
            "gpu vector glyph texel offset {offset} exceeds u16"
        ));
    }
    Ok((offset as i32 - 32_768) as i16)
}

/// Encodes a `swash` unhinted outline (scaled to `GPU_VECTOR_UPEM = 1024.0`) into Slug symmetric
/// horizontal & vertical bands plus 32-byte horizontal stem intervals in a single outline pass.
pub fn encode_outline_to_gpu_vector(
    path: impl PathData,
    upem: f32,
) -> Result<EncodedGpuVectorGlyph, String> {
    let mut curves: Vec<QuadCurve> = Vec::new();
    let mut stem_path = StemPath::default();
    let mut start = [0.0f32; 2];
    let mut cur = [0.0f32; 2];
    let mut has_point = false;

    for cmd in path.commands() {
        match cmd {
            Command::MoveTo(a) => {
                start = [a.x, a.y];
                cur = start;
                has_point = true;
                stem_path.move_to(a.x, a.y);
            }
            Command::LineTo(a) => {
                let p = [a.x, a.y];
                if has_point && (cur[0] != p[0] || cur[1] != p[1]) {
                    let mid = lerp2(cur, p, 0.5);
                    push_quad(&mut curves, cur, mid, p)?;
                }
                cur = p;
                stem_path.line_to(a.x, a.y);
            }
            Command::QuadTo(a, b) => {
                let c = [a.x, a.y];
                let p = [b.x, b.y];
                if has_point {
                    push_quad(&mut curves, cur, c, p)?;
                }
                cur = p;
                stem_path.quad_to(a.x, a.y, b.x, b.y);
            }
            Command::CurveTo(a, b, c) => {
                let c1 = [a.x, a.y];
                let c2 = [b.x, b.y];
                let p = [c.x, c.y];
                if has_point {
                    subdivide_cubic(&mut curves, cur, c1, c2, p, 0)?;
                }
                cur = p;
                stem_path.curve_to(a.x, a.y, b.x, b.y, c.x, c.y);
            }
            Command::Close => {
                if has_point && (cur[0] != start[0] || cur[1] != start[1]) {
                    let mid = lerp2(cur, start, 0.5);
                    push_quad(&mut curves, cur, mid, start)?;
                }
                cur = start;
                stem_path.close();
            }
        }
    }

    if curves.is_empty() {
        return Err("empty glyph outline".to_string());
    }

    let mut ext_min_x = i16::MAX;
    let mut ext_min_y = i16::MAX;
    let mut ext_max_x = i16::MIN;
    let mut ext_max_y = i16::MIN;
    for c in &curves {
        ext_min_x = ext_min_x.min(c.min_x);
        ext_min_y = ext_min_y.min(c.min_y);
        ext_max_x = ext_max_x.max(c.max_x);
        ext_max_y = ext_max_y.max(c.max_y);
    }
    if ext_max_x <= ext_min_x || ext_max_y <= ext_min_y {
        return Err("degenerate zero-area glyph outline".to_string());
    }

    let n = curves.len();
    let num_hbands = ((n as f32).sqrt().round() as usize).clamp(4, 16);
    let num_vbands = ((n as f32).sqrt().round() as usize).clamp(4, 16);

    let header_texels = 2 + num_hbands + num_vbands;
    let curve_base = header_texels;
    let mut texels: Vec<[i16; 4]> = Vec::with_capacity(header_texels + n * 4);

    // Header 0 & Header 1
    let upem_i16 = upem.round().clamp(1.0, 32767.0) as i16;
    texels.push([ext_min_x, ext_min_y, ext_max_x, ext_max_y]);
    texels.push([num_hbands as i16, num_vbands as i16, upem_i16, upem_i16]);
    // Placeholders for H-band and V-band headers
    texels.resize(header_texels, [0; 4]);

    // Write curve data block (2 texels per quadratic Bézier)
    for c in &curves {
        texels.push([c.p1[0], c.p1[1], c.p2[0], c.p2[1]]);
        texels.push([c.p3[0], c.p3[1], 0, 0]);
    }

    let span_x = (ext_max_x as i32 - ext_min_x as i32) as f32;
    let span_y = (ext_max_y as i32 - ext_min_y as i32) as f32;

    // Build Horizontal Bands (sorted by max_x DESC for rightward ray, min_x ASC for leftward ray)
    let mut band_curves: Vec<usize> = Vec::new();
    let mut centers: Vec<i32> = Vec::new();
    for b in 0..num_hbands {
        let y0 = ext_min_y as f32 + span_y * (b as f32 / num_hbands as f32) - 1.0;
        let y1 = ext_min_y as f32 + span_y * ((b + 1) as f32 / num_hbands as f32) + 1.0;
        band_curves.clear();
        centers.clear();
        for (ci, c) in curves.iter().enumerate() {
            // Purely horizontal curves never cross a horizontal ray
            if c.p1[1] == c.p2[1] && c.p2[1] == c.p3[1] {
                continue;
            }
            if (c.max_y as f32) >= y0 && (c.min_y as f32) <= y1 {
                band_curves.push(ci);
                centers.push((c.min_x as i32 + c.max_x as i32) / 2);
            }
        }
        let count = band_curves.len();
        if count > i16::MAX as usize {
            return Err("too many curves in hband".to_string());
        }
        let split_x = if centers.is_empty() {
            ((ext_min_x as i32 + ext_max_x as i32) / 2) as i16
        } else {
            centers.sort_unstable();
            centers[centers.len() / 2] as i16
        };

        // Rightward ray list: max_x DESCENDING
        let right_off = texels.len();
        band_curves.sort_unstable_by(|&a, &b_idx| curves[b_idx].max_x.cmp(&curves[a].max_x));
        for &ci in &band_curves {
            texels.push([encode_rel_offset(curve_base + ci * 2)?, 0, 0, 0]);
        }

        // Leftward ray list: min_x ASCENDING
        let left_off = texels.len();
        band_curves.sort_unstable_by(|&a, &b_idx| curves[a].min_x.cmp(&curves[b_idx].min_x));
        for &ci in &band_curves {
            texels.push([encode_rel_offset(curve_base + ci * 2)?, 0, 0, 0]);
        }

        texels[2 + b] = [
            count as i16,
            encode_rel_offset(right_off)?,
            encode_rel_offset(left_off)?,
            split_x,
        ];
    }

    // Build Vertical Bands (sorted by max_y DESC for upward ray, min_y ASC for downward ray)
    for b in 0..num_vbands {
        let x0 = ext_min_x as f32 + span_x * (b as f32 / num_vbands as f32) - 1.0;
        let x1 = ext_min_x as f32 + span_x * ((b + 1) as f32 / num_vbands as f32) + 1.0;
        band_curves.clear();
        centers.clear();
        for (ci, c) in curves.iter().enumerate() {
            // Purely vertical curves never cross a vertical ray
            if c.p1[0] == c.p2[0] && c.p2[0] == c.p3[0] {
                continue;
            }
            if (c.max_x as f32) >= x0 && (c.min_x as f32) <= x1 {
                band_curves.push(ci);
                centers.push((c.min_y as i32 + c.max_y as i32) / 2);
            }
        }
        let count = band_curves.len();
        if count > i16::MAX as usize {
            return Err("too many curves in vband".to_string());
        }
        let split_y = if centers.is_empty() {
            ((ext_min_y as i32 + ext_max_y as i32) / 2) as i16
        } else {
            centers.sort_unstable();
            centers[centers.len() / 2] as i16
        };

        // Upward ray list: max_y DESCENDING
        let up_off = texels.len();
        band_curves.sort_unstable_by(|&a, &b_idx| curves[b_idx].max_y.cmp(&curves[a].max_y));
        for &ci in &band_curves {
            texels.push([encode_rel_offset(curve_base + ci * 2)?, 0, 0, 0]);
        }

        // Downward ray list: min_y ASCENDING
        let down_off = texels.len();
        band_curves.sort_unstable_by(|&a, &b_idx| curves[a].min_y.cmp(&curves[b_idx].min_y));
        for &ci in &band_curves {
            texels.push([encode_rel_offset(curve_base + ci * 2)?, 0, 0, 0]);
        }

        texels[2 + num_hbands + b] = [
            count as i16,
            encode_rel_offset(up_off)?,
            encode_rel_offset(down_off)?,
            split_y,
        ];
    }

    let stem_bands = solve_horizontal_stems(&stem_path, upem);
    let inv_u = 1.0 / GPU_VECTOR_UNITS_SCALE;
    Ok(EncodedGpuVectorGlyph {
        texels,
        stem_bands,
        em_bounds: [
            ext_min_x as f32 * inv_u,
            ext_min_y as f32 * inv_u,
            ext_max_x as f32 * inv_u,
            ext_max_y as f32 * inv_u,
        ],
        upem,
    })
}

// ---------------------------------------------------------------------------
// Size-independent 32-byte horizontal stem interval baker (1/8192 em units)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct StemPath {
    from: [f32; 2],
    start: [f32; 2],
    edges: Vec<([f32; 2], [f32; 2], bool)>,
    overflow: bool,
}

impl StemPath {
    fn push(&mut self, p: [f32; 2], flat: bool) {
        if self.from != p {
            if self.edges.len() >= 4096 {
                self.overflow = true;
            } else {
                self.edges
                    .push((self.from, p, flat && self.from[1] == p[1]));
            }
        }
        self.from = p;
    }
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = [x, y];
        self.from = self.start;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.push([x, y], true);
    }
    fn quad_to(&mut self, x: f32, y: f32, u: f32, v: f32) {
        let a = self.from;
        let b = [x, y];
        let c = [u, v];
        for i in 1..=6 {
            let t = i as f32 / 6.0;
            self.push(lerp2(lerp2(a, b, t), lerp2(b, c, t), t), false);
        }
    }
    fn curve_to(&mut self, x: f32, y: f32, u: f32, v: f32, r: f32, s: f32) {
        let a = self.from;
        let b = [x, y];
        let c = [u, v];
        let d = [r, s];
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let k = lerp2(b, c, t);
            self.push(
                lerp2(lerp2(lerp2(a, b, t), k, t), lerp2(k, lerp2(c, d, t), t), t),
                false,
            );
        }
    }
    fn close(&mut self) {
        self.push(self.start, true);
    }
}

/// Extracts up to 8 non-overlapping horizontal stem `(lo, hi)` pairs quantized in `1/8192 em`.
pub fn extract_horizontal_stems(path: impl PathData, em: f32) -> [i16; 16] {
    let mut p = StemPath::default();
    for cmd in path.commands() {
        match cmd {
            Command::MoveTo(a) => p.move_to(a.x, a.y),
            Command::LineTo(a) => p.line_to(a.x, a.y),
            Command::QuadTo(a, b) => p.quad_to(a.x, a.y, b.x, b.y),
            Command::CurveTo(a, b, c) => p.curve_to(a.x, a.y, b.x, b.y, c.x, c.y),
            Command::Close => p.close(),
        }
    }
    solve_horizontal_stems(&p, em)
}

fn solve_horizontal_stems(p: &StemPath, em: f32) -> [i16; 16] {
    let xmin = p.edges.iter().map(|e| e.0[0]).fold(f32::INFINITY, f32::min);
    let xmax = p
        .edges
        .iter()
        .map(|e| e.0[0])
        .fold(f32::NEG_INFINITY, f32::max);
    if em <= 0.0 || p.overflow || p.edges.iter().filter(|e| e.2).count() < 2 {
        return [0; 16];
    }
    let width = xmax - xmin;
    if width <= 0.0 || width > 3.0 * em {
        return [0; 16];
    }
    let mut score = BTreeMap::<(i16, i16), u16>::new();
    let mut hits = Vec::new();
    for i in 0..64 {
        let x = xmin + width * (i as f32 + 0.5) / 64.0;
        hits.clear();
        for &(a, b, flat) in &p.edges {
            if x < a[0].min(b[0]) || x >= a[0].max(b[0]) {
                continue;
            }
            let y = a[1] + (x - a[0]) / (b[0] - a[0]) * (b[1] - a[1]);
            hits.push((y, if b[0] > a[0] { 1i32 } else { -1 }, flat));
        }
        hits.sort_unstable_by(|u, v| u.0.total_cmp(&v.0));
        let mut wind = 0;
        let mut start = None;
        for &(y, dir, flat) in &hits {
            if wind == 0 {
                start = flat.then_some(y);
            }
            wind += dir;
            if wind != 0 || !flat {
                continue;
            }
            let Some(lo) = start else { continue };
            let t = (y - lo) / em;
            if !(0.021..=0.145).contains(&t) || lo.abs() > 2.0 * em || y.abs() > 2.0 * em {
                continue;
            }
            let key = (
                (lo * GPU_VECTOR_STEM_QUANT / em).round() as i16,
                (y * GPU_VECTOR_STEM_QUANT / em).round() as i16,
            );
            *score.entry(key).or_default() += 1;
        }
        if wind != 0 {
            return [0; 16];
        }
    }
    let mut chosen = Vec::<(i16, i16)>::new();
    let mut order: Vec<_> = score.into_iter().collect();
    order.sort_by_key(|&(pair, n)| (std::cmp::Reverse(n), pair));
    for ((lo, hi), votes) in order {
        if chosen.len() == 8 || f32::from(votes) * width < 0.105 * 64.0 * em {
            break;
        }
        if chosen
            .iter()
            .all(|&(a, b)| i32::from(hi) + 64 < i32::from(a) || i32::from(b) + 64 < i32::from(lo))
        {
            chosen.push((lo, hi));
        }
    }
    chosen.sort_unstable();
    let mut out = [0; 16];
    for (pair, (l, h)) in out.chunks_exact_mut(2).zip(chosen) {
        pair.copy_from_slice(&[l, h]);
    }
    out
}

/// CPU mirror of the Slug fragment evaluator used by unit tests to prove pixel-level accuracy
/// of our pure-Rust encoder before Vulkan compilation.
#[cfg(test)]
pub(crate) fn eval_slug_single_cpu(
    texels: &[[i16; 4]],
    rc: [f32; 2],
    pixels_per_unit: [f32; 2],
) -> f32 {
    const INV_U: f32 = 1.0 / GPU_VECTOR_UNITS_SCALE;
    let h0 = texels[0];
    let h1 = texels[1];
    let ext = [
        h0[0] as f32 * INV_U,
        h0[1] as f32 * INV_U,
        h0[2] as f32 * INV_U,
        h0[3] as f32 * INV_U,
    ];
    let num_h = h1[0] as i32;
    let num_v = h1[1] as i32;
    let ext_w = (ext[2] - ext[0]).max(1.0 / 65536.0);
    let ext_h = (ext[3] - ext[1]).max(1.0 / 65536.0);
    let bx = (((rc[0] - ext[0]) * (num_v as f32 / ext_w)) as i32).clamp(0, num_v - 1);
    let by = (((rc[1] - ext[1]) * (num_h as f32 / ext_h)) as i32).clamp(0, num_h - 1);

    let root_code = |y1: f32, y2: f32, y3: f32| -> u32 {
        let i1 = y1.to_bits() >> 31;
        let i2 = y2.to_bits() >> 30;
        let i3 = y3.to_bits() >> 29;
        let mut shift = (i2 & 2) | (i1 & !2);
        shift = (i3 & 4) | (shift & !4);
        (0x2E74u32 >> shift) & 0x0101u32
    };

    // Horizontal ray
    let hb = texels[2 + by as usize];
    let h_count = hb[0] as usize;
    let h_split = hb[3] as f32 * INV_U;
    let h_left = rc[0] < h_split;
    let h_off = ((if h_left { hb[2] } else { hb[1] }) as i32 + 32768) as usize;
    let mut xcov = 0.0f32;
    let mut xwgt = 0.0f32;
    for ci in 0..h_count {
        let coff = (texels[h_off + ci][0] as i32 + 32768) as usize;
        let r12 = texels[coff];
        let r3 = texels[coff + 1];
        let q1 = [r12[0] as f32 * INV_U, r12[1] as f32 * INV_U];
        let q2 = [r12[2] as f32 * INV_U, r12[3] as f32 * INV_U];
        let q3 = [r3[0] as f32 * INV_U, r3[1] as f32 * INV_U];
        let p1 = [q1[0] - rc[0], q1[1] - rc[1]];
        let p2 = [q2[0] - rc[0], q2[1] - rc[1]];
        let p3 = [q3[0] - rc[0], q3[1] - rc[1]];
        if h_left {
            if p1[0].min(p2[0]).min(p3[0]) * pixels_per_unit[0] > 0.5 {
                break;
            }
        } else if p1[0].max(p2[0]).max(p3[0]) * pixels_per_unit[0] < -0.5 {
            break;
        }
        let code = root_code(p1[1], p2[1], p3[1]);
        if code != 0 {
            let ax = q1[0] - 2.0 * q2[0] + q3[0];
            let ay = q1[1] - 2.0 * q2[1] + q3[1];
            let bx_c = q1[0] - q2[0];
            let by_c = q1[1] - q2[1];
            let (t1, t2) = if ay == 0.0 {
                let t = p1[1] * (0.5 / by_c);
                (t, t)
            } else {
                let d = (by_c * by_c - ay * p1[1]).max(0.0).sqrt();
                ((by_c - d) / ay, (by_c + d) / ay)
            };
            let rx = ((ax * t1 - 2.0 * bx_c) * t1 + p1[0]) * pixels_per_unit[0];
            let ry = ((ax * t2 - 2.0 * bx_c) * t2 + p1[0]) * pixels_per_unit[0];
            let cx = if h_left {
                (0.5 - rx).clamp(0.0, 1.0)
            } else {
                (rx + 0.5).clamp(0.0, 1.0)
            };
            let cy = if h_left {
                (0.5 - ry).clamp(0.0, 1.0)
            } else {
                (ry + 0.5).clamp(0.0, 1.0)
            };
            if (code & 1) != 0 {
                xcov += cx;
                xwgt = xwgt.max((1.0 - rx.abs() * 2.0).clamp(0.0, 1.0));
            }
            if code > 1 {
                xcov -= cy;
                xwgt = xwgt.max((1.0 - ry.abs() * 2.0).clamp(0.0, 1.0));
            }
        }
    }
    if h_left {
        xcov = -xcov;
    }

    // Vertical ray
    let vb = texels[2 + num_h as usize + bx as usize];
    let v_count = vb[0] as usize;
    let v_split = vb[3] as f32 * INV_U;
    let v_left = rc[1] < v_split;
    let v_off = ((if v_left { vb[2] } else { vb[1] }) as i32 + 32768) as usize;
    let mut ycov = 0.0f32;
    let mut ywgt = 0.0f32;
    for ci in 0..v_count {
        let coff = (texels[v_off + ci][0] as i32 + 32768) as usize;
        let r12 = texels[coff];
        let r3 = texels[coff + 1];
        let q1 = [r12[0] as f32 * INV_U, r12[1] as f32 * INV_U];
        let q2 = [r12[2] as f32 * INV_U, r12[3] as f32 * INV_U];
        let q3 = [r3[0] as f32 * INV_U, r3[1] as f32 * INV_U];
        let p1 = [q1[0] - rc[0], q1[1] - rc[1]];
        let p2 = [q2[0] - rc[0], q2[1] - rc[1]];
        let p3 = [q3[0] - rc[0], q3[1] - rc[1]];
        if v_left {
            if p1[1].min(p2[1]).min(p3[1]) * pixels_per_unit[1] > 0.5 {
                break;
            }
        } else if p1[1].max(p2[1]).max(p3[1]) * pixels_per_unit[1] < -0.5 {
            break;
        }
        let code = root_code(p1[0], p2[0], p3[0]);
        if code != 0 {
            let ax = q1[0] - 2.0 * q2[0] + q3[0];
            let ay = q1[1] - 2.0 * q2[1] + q3[1];
            let bx_c = q1[0] - q2[0];
            let by_c = q1[1] - q2[1];
            let (t1, t2) = if ax == 0.0 {
                let t = p1[0] * (0.5 / bx_c);
                (t, t)
            } else {
                let d = (bx_c * bx_c - ax * p1[0]).max(0.0).sqrt();
                ((bx_c - d) / ax, (bx_c + d) / ax)
            };
            let rx = ((ay * t1 - 2.0 * by_c) * t1 + p1[1]) * pixels_per_unit[1];
            let ry = ((ay * t2 - 2.0 * by_c) * t2 + p1[1]) * pixels_per_unit[1];
            let cx = if v_left {
                (0.5 - rx).clamp(0.0, 1.0)
            } else {
                (rx + 0.5).clamp(0.0, 1.0)
            };
            let cy = if v_left {
                (0.5 - ry).clamp(0.0, 1.0)
            } else {
                (ry + 0.5).clamp(0.0, 1.0)
            };
            if (code & 1) != 0 {
                ycov -= cx;
                ywgt = ywgt.max((1.0 - rx.abs() * 2.0).clamp(0.0, 1.0));
            }
            if code > 1 {
                ycov += cy;
                ywgt = ywgt.max((1.0 - ry.abs() * 2.0).clamp(0.0, 1.0));
            }
        }
    }
    if v_left {
        ycov = -ycov;
    }

    let cov = ((xcov * xwgt + ycov * ywgt).abs() / (xwgt + ywgt).max(1.0 / 65536.0))
        .max(xcov.abs().min(ycov.abs()));
    cov.clamp(0.0, 1.0)
}
