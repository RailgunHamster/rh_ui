use super::paint::{self, FragmentAlpha, Fragments};
use super::{Coverage, Footprint, LayoutNodeContext, UiStencilState, retainer};
use crate::compositor::{UiSdfInstance, sdf_instance, transform_point_2d};
use std::f32::consts::{PI, TAU};

type Point = [f32; 2];

#[derive(Clone, Copy)]
struct Triangle {
    origin: Point,
    local: Point,
    u: Point,
    v: Point,
    du: Point,
    dv: Point,
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: Point, b: Point) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

impl Triangle {
    fn new(vertices: [Point; 3], local: [Point; 3]) -> Option<Self> {
        let ab = sub(vertices[1], vertices[0]);
        let ac = sub(vertices[2], vertices[0]);
        let determinant = cross(ab, ac);
        if determinant == 0.0 || !determinant.is_finite() {
            return None;
        }
        Some(Self {
            origin: vertices[0],
            local: local[0],
            u: [ac[1] / determinant, -ac[0] / determinant],
            v: [-ab[1] / determinant, ab[0] / determinant],
            du: sub(local[1], local[0]),
            dv: sub(local[2], local[0]),
        })
    }

    fn sample(&self, p: Point) -> (Point, f32) {
        let q = sub(p, self.origin);
        let u = q[0] * self.u[0] + q[1] * self.u[1];
        let v = q[0] * self.v[0] + q[1] * self.v[1];
        (
            [
                self.local[0] + u * self.du[0] + v * self.dv[0],
                self.local[1] + u * self.du[1] + v * self.dv[1],
            ],
            u,
        )
    }
}

fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl UiSdfInstance {
    fn box_distance(&self, p: Point) -> f32 {
        let b = [self.rect[2] * 0.5, self.rect[3] * 0.5];
        let q = [p[0].abs() - b[0], p[1].abs() - b[1]];
        if self.shape_params[2] == 1.0 || self.shape_params[1] > 0.01 {
            let cut = self.shape_params[1].clamp(0.0, b[0].min(b[1]));
            return q[0]
                .max(q[1])
                .max((q[0] + q[1] + cut) * std::f32::consts::FRAC_1_SQRT_2);
        }
        let r = self.radii[match (p[0] >= 0.0, p[1] >= 0.0) {
            (false, false) => 0,
            (true, false) => 1,
            (true, true) => 2,
            (false, true) => 3,
        }]
        .clamp(0.0, b[0].min(b[1]));
        let q = [q[0] + r, q[1] + r];
        q[0].max(q[1]).min(0.0) + q[0].max(0.0).hypot(q[1].max(0.0)) - r
    }

    fn field(&self, p: Point) -> (f32, f32) {
        if self.shape_params[2] == 2.0 && self.shape_params[1] <= 0.01 {
            let radius = self.rect[2].min(self.rect[3]) * 0.5 - 1.0;
            let half_stroke = (radius * self.extra_fx[2]).max(1.0);
            let distance = (p[0].hypot(p[1]) - (radius - half_stroke)).abs() - half_stroke;
            let angle = ((p[1].atan2(p[0]) - self.extra_fx[3]) / TAU).rem_euclid(1.0);
            (distance, angle)
        } else {
            (self.box_distance(p), 0.0)
        }
    }

    fn fill_alpha(&self, uv: Point) -> f32 {
        if self.comp_ctrl[0] > 0.5 {
            return 1.0;
        }
        let q = [uv[0] - 0.5, uv[1] - 0.5];
        let t = match self.shape_params[3] as i32 {
            1 => q[0] * self.shadow_grad[0].cos() + q[1] * self.shadow_grad[0].sin() + 0.5,
            2 => 2.0 * q[0].hypot(q[1]),
            3 => ((q[1].atan2(q[0]) + PI) / TAU).rem_euclid(1.0),
            _ => 0.0,
        }
        .clamp(0.0, 1.0);
        self.color0[3] + (self.color1[3] - self.color0[3]) * t
    }

    /// Fragment survival is the shader's alpha discard, before its color blend or stencil operation.
    fn fragment_alpha(
        &self,
        tri: &Triangle,
        p: Point,
        col: i32,
        row: i32,
        step: f32,
        backdrop: bool,
    ) -> f32 {
        let (local, _) = tri.sample(p);
        let (d, angle) = self.field(local);
        // The fragment derivatives are evaluated on a physical 2x2 sample quad.
        let dx = if col & 1 == 0 { step } else { -step };
        let dy = if row & 1 == 0 { step } else { -step };
        let (sx, ax) = self.field(tri.sample([p[0] + dx, p[1]]).0);
        let (sy, ay) = self.field(tri.sample([p[0], p[1] + dy]).0);
        let aa = ((d - sx).abs() + (d - sy).abs()).max(0.15);
        let edge = |d| 1.0 - smooth(-aa * 0.5, aa * 0.5, d);
        let mut fill = edge(d);
        if self.shape_params[2] == 2.0 && self.shape_params[1] <= 0.01 && self.extra_fx[1] < 0.999 {
            let aa_angle = ((angle - ax).abs() + (angle - ay).abs()).max(0.004);
            let end = self.extra_fx[1].clamp(0.0, 1.0);
            fill *= 1.0 - smooth(end - aa_angle, end + aa_angle, angle);
        }
        let uv = [0, 1].map(|a| (local[a] + self.rect[a + 2] * 0.5) / self.rect[a + 2].max(1.0));
        if self.mat_ctrl[0] == 1.0 {
            let t = self.mat_ctrl[1];
            let limit = if self.mat_ctrl[2] > 0.001 {
                self.mat_ctrl[2]
            } else {
                0.42 + 0.25 * (t * 1.4).sin()
            };
            if noise([uv[0] * 7.5 + t * 0.15, uv[1] * 7.5 - t * 0.1]) < limit.clamp(0.0, 1.0) {
                fill = 0.0;
            }
        }
        let mut alpha = self.fill_alpha(uv) * fill;
        // A shadow can survive the alpha discard without using the sampled backdrop.
        if backdrop && alpha == 0.0 {
            return 0.0;
        }
        if self.shape_params[0] > 0.05 && self.border_color[3] > 0.001 {
            let border = (fill - edge(d + self.shape_params[0])).clamp(0.0, 1.0);
            let stroke = border * self.border_color[3];
            if backdrop && stroke >= 1.0 {
                return 0.0;
            }
            alpha += (1.0 - alpha) * stroke;
        }
        if self.shadow_color[3] > 0.001 && self.comp_ctrl[2] < 0.5 {
            let shadow = self.box_distance([
                local[0] - self.shadow_grad[1],
                local[1] - self.shadow_grad[2],
            ]);
            let blur = self.shadow_grad[3].max(2.0);
            let falloff = smooth(0.0, 1.0, 1.0 - (shadow + blur * 0.12) / (blur * 1.45));
            alpha += falloff * falloff * self.shadow_color[3] * (1.0 - alpha);
        }
        alpha * self.comp_ctrl[1]
    }
}

// ui_sdf_primitive.slang's dissolve is the only built-in material that changes alpha.
fn noise(mut p: Point) -> f32 {
    let hash = |x: f32, y: f32| {
        let mut h = ((x as i32 as u32).wrapping_mul(0x9e37_79b1))
            .wrapping_add((y as i32 as u32).wrapping_mul(0x85eb_ca77));
        h ^= h >> 16;
        h = h.wrapping_mul(0x7feb_352d);
        h ^= h >> 15;
        (h >> 8) as f32 * (1.0 / 16_777_216.0)
    };
    let mut sum = 0.0;
    let mut weight = 0.5;
    for _ in 0..4 {
        let x = p[0].floor();
        let y = p[1].floor();
        let u = smooth(0.0, 1.0, p[0] - x);
        let v = smooth(0.0, 1.0, p[1] - y);
        let lo = hash(x, y) * (1.0 - u) + hash(x + 1.0, y) * u;
        let hi = hash(x, y + 1.0) * (1.0 - u) + hash(x + 1.0, y + 1.0) * u;
        sum += weight * (lo * (1.0 - v) + hi * v);
        p = [p[0] * 2.03, p[1] * 2.03];
        weight *= 0.5;
    }
    sum
}

fn projected_samples(bounds: Footprint, sdf: &UiSdfInstance) -> Option<([Triangle; 2], Coverage)> {
    let [x, y, w, h] = bounds.rect;
    let dpi = bounds.dpi.clamp(0.5, 4.0);
    let pad = if sdf.shadow_color[3] > 0.001 && sdf.comp_ctrl[2] < 0.5 {
        sdf.shadow_grad[3] * 2.2 + sdf.shadow_grad[1].abs().max(sdf.shadow_grad[2].abs()) + 4.0
    } else {
        2.0
    };
    let half = [w * 0.5, h * 0.5];
    let local = [
        [-pad, -pad],
        [w + pad, -pad],
        [w + pad, h + pad],
        [-pad, h + pad],
    ];
    let subpixels = 16.0 * dpi;
    let vertices = local.map(|p| {
        transform_point_2d(bounds.xf, x + p[0], y + p[1])
            .map(|v| (v * subpixels).round_ties_even() / subpixels)
    });
    let centered = local.map(|p| sub(p, half));
    let make = |a, b, c| {
        Triangle::new(
            [vertices[a], vertices[b], vertices[c]],
            [centered[a], centered[b], centered[c]],
        )
    };
    let (Some(first), Some(second)) = (make(0, 1, 2), make(0, 2, 3)) else {
        return None;
    };
    let polygon = retainer::clipped_polygon(vertices.to_vec(), bounds.clip, bounds.parent);
    Some(([first, second], Coverage::polygon(&polygon, dpi)))
}

fn alpha_at(
    sdf: &UiSdfInstance,
    triangles: &[Triangle; 2],
    col: i32,
    row: i32,
    step: f32,
    origin: [i32; 2],
    backdrop: bool,
) -> f32 {
    let p = [(col as f32 + 0.5) * step, (row as f32 + 0.5) * step];
    let tri = if triangles[0].sample(p).1 >= 0.0 {
        &triangles[0]
    } else {
        &triangles[1]
    };
    sdf.fragment_alpha(tri, p, col ^ origin[0], row ^ origin[1], step, backdrop)
}

pub(super) fn backdrop_visible(
    bounds: Footprint,
    ctx: &LayoutNodeContext,
    mask: Option<&Coverage>,
    time_s: f32,
    origin: [i32; 2],
) -> bool {
    let sdf = sdf_instance(
        ctx,
        bounds.rect,
        bounds.xf,
        bounds.clip,
        false,
        ctx.style.backdrop_blur,
        time_s,
        bounds.dpi,
    );
    let Some((triangles, mut area)) = projected_samples(bounds, &sdf) else {
        return false;
    };
    if let Some(mask) = mask {
        area.intersect(mask);
    }
    let step = 1.0 / area.dpi;
    area.rows.iter().any(|(&row, spans)| {
        spans.iter().any(|&(start, end)| {
            (start..end).any(|col| alpha_at(&sdf, &triangles, col, row, step, origin, true) > 0.002)
        })
    })
}

pub(super) fn builtin_fragment(ctx: &LayoutNodeContext) -> bool {
    !(ctx.text.is_some()
        || ctx.style.material_textures.iter().any(Option::is_some)
        || [
            "Scene3DView",
            "GpuVfxSlot",
            "RhMotion",
            "VectorMesh",
            "Image",
            "TexturePreview",
            "Slider",
            "DragNumber",
            "ColorPicker",
            "NodeGraphCanvas",
            "TimelineCanvas",
            "UiStageCanvas",
            "VirtualTreeDataGrid",
            "TreeDataGrid",
            "RichTextEditor",
            "TextInput",
            "Input",
        ]
        .iter()
        .any(|t| ctx.tag.eq_ignore_ascii_case(t)))
}

pub(super) fn writer_samples(
    bounds: Footprint,
    ctx: &LayoutNodeContext,
    stencil: UiStencilState,
    time_s: f32,
    need_alpha: bool,
    sample_origin: [i32; 2],
) -> Fragments {
    // Text, images and specialty draws have their own fragment shaders and hit shapes.
    // Layout-only nodes and all plain styled nodes draw the built-in SDF.
    if !builtin_fragment(ctx) {
        return Fragments::uniform(bounds.samples(), ctx.style.opacity);
    }
    let sdf = sdf_instance(
        ctx,
        bounds.rect,
        bounds.xf,
        bounds.clip,
        !stencil.color_write,
        ctx.style.backdrop_blur,
        time_s,
        bounds.dpi,
    );
    let [x, y, w, h] = bounds.rect;
    if w <= 0.5 || h <= 0.5 {
        return Fragments::uniform(Coverage::default(), 0.0);
    }
    let stroke_alpha = if sdf.shape_params[0] > 0.05 {
        sdf.border_color[3]
    } else {
        0.0
    };
    let fill_alpha = sdf.color0[3].max(sdf.color1[3]);
    if (fill_alpha + (1.0 - fill_alpha) * stroke_alpha) * sdf.comp_ctrl[1] <= 0.002
        && sdf.comp_ctrl[0] <= 0.5
        && sdf.shadow_color[3] <= 0.001
    {
        return Fragments::uniform(Coverage::default(), 0.0);
    }
    // A snapped solid box has constant interior coverage along straight edges. A 2x2
    // derivative quad crossing a corner can also shade samples outside the layout rect.
    let m = &bounds.xf.cols;
    let dpi = bounds.dpi.clamp(0.5, 4.0);
    let aligned = |v: f32| (v * dpi - (v * dpi).round()).abs() < 0.0001;
    // If the padded vertices move on the subpixel grid, evaluate the straight edges too.
    let pad_on_grid = (2.0 * dpi * 16.0).fract() == 0.0;
    let solid_rows = pad_on_grid
        && m[0] == [1.0, 0.0, 0.0, 0.0]
        && m[1] == [0.0, 1.0, 0.0, 0.0]
        && m[3][3] == 1.0
        && [x + m[3][0], y + m[3][1], x + w + m[3][0], y + h + m[3][1]]
            .into_iter()
            .all(aligned)
        && sdf.radii == [0.0; 4]
        && sdf.shape_params[1] == 0.0
        && sdf.shape_params[2] != 2.0
        && sdf.color0[3].min(sdf.color1[3]) * sdf.comp_ctrl[1] > 0.002
        && (!need_alpha
            || (sdf.color0[3] == sdf.color1[3] && (sdf.color0[3] == 1.0 || stroke_alpha == 0.0)))
        && sdf.mat_ctrl[0] != 1.0
        && sdf.shadow_color[3] <= 0.001;
    let box_pixels = [x + m[3][0], y + m[3][1], x + w + m[3][0], y + h + m[3][1]]
        .map(|v| (v * dpi).round() as i32);
    let Some((triangles, mut area)) = projected_samples(bounds, &sdf) else {
        return Fragments::uniform(Coverage::default(), 0.0);
    };
    let step = 1.0 / dpi;
    let mut alphas = std::collections::BTreeMap::new();
    area.rows.retain(|&row, spans| {
        let [x0, y0, x1, y1] = box_pixels;
        if solid_rows
            && row != y0.saturating_sub(1)
            && row != y0
            && row != y1.saturating_sub(1)
            && row != y1
        {
            if row < y0 || row >= y1 {
                return false;
            }
            spans.retain_mut(|(left, right)| {
                *left = (*left).max(x0);
                *right = (*right).min(x1);
                left < right
            });
            if need_alpha && !spans.is_empty() {
                let alpha = sdf.fill_alpha([0.5, 0.5]) * sdf.comp_ctrl[1];
                alphas.insert(row, spans.iter().map(|&(l, r)| (l, r, alpha)).collect());
            }
            return !spans.is_empty();
        }
        let mut output = Vec::new();
        let mut alpha_row = Vec::new();
        for &(left, right) in spans.iter() {
            let mut start = None;
            for col in left..right {
                let a = alpha_at(&sdf, &triangles, col, row, step, sample_origin, false);
                if a > 0.002 {
                    if need_alpha {
                        paint::append(&mut alpha_row, col, col + 1, a);
                    }
                    start.get_or_insert(col);
                } else if let Some(begin) = start.take() {
                    output.push((begin, col));
                }
            }
            if let Some(begin) = start {
                output.push((begin, right));
            }
        }
        if !alpha_row.is_empty() {
            alphas.insert(row, alpha_row);
        }
        *spans = output;
        !spans.is_empty()
    });
    Fragments {
        area,
        alpha: FragmentAlpha::Varying(alphas),
    }
}
