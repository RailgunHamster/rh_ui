//! 4x4 2D/3D UI Transform Math, 5 Precision Hit-Test Strategies, Damped Spring Solver,
//! and Unified Input/Focus/Accessibility State.

use crate::math::{Mat4, Vec3};
use crate::style::{HitShapeSpec, SpringSpec, UiTransformOp};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

fn mat4_translate(tx: f32, ty: f32, tz: f32) -> Mat4 {
    let mut m = Mat4::IDENTITY;
    m.cols[3][0] = tx;
    m.cols[3][1] = ty;
    m.cols[3][2] = tz;
    m
}

fn mat4_scale(sx: f32, sy: f32, sz: f32) -> Mat4 {
    let mut m = Mat4::IDENTITY;
    m.cols[0][0] = sx;
    m.cols[1][1] = sy;
    m.cols[2][2] = sz;
    m
}

/// Builds a full 4x4 transform matrix around the node's local origin `(x + ox*w, y + oy*h)`.
pub fn build_node_transform_4x4(
    rect_x: f32,
    rect_y: f32,
    rect_w: f32,
    rect_h: f32,
    origin: [f32; 2],
    ops: &[UiTransformOp],
) -> Mat4 {
    if ops.is_empty() {
        return Mat4::IDENTITY;
    }
    let cx = rect_x + origin[0] * rect_w;
    let cy = rect_y + origin[1] * rect_h;
    let mut m = mat4_translate(cx, cy, 0.0);
    for op in ops {
        let step = match *op {
            UiTransformOp::Translate3d(tx, ty, tz) => mat4_translate(tx, ty, tz),
            UiTransformOp::RotateZ(deg) => axis_angle_mat4(0.0, 0.0, 1.0, deg.to_radians()),
            UiTransformOp::RotateX(deg) => axis_angle_mat4(1.0, 0.0, 0.0, deg.to_radians()),
            UiTransformOp::RotateY(deg) => axis_angle_mat4(0.0, 1.0, 0.0, deg.to_radians()),
            UiTransformOp::Rotate3d(ax, ay, az, deg) => {
                axis_angle_mat4(ax, ay, az, deg.to_radians())
            }
            UiTransformOp::Scale(sx, sy) => mat4_scale(sx, sy, 1.0),
            UiTransformOp::Skew(sx_deg, sy_deg) => {
                let mut sk = Mat4::IDENTITY;
                sk.cols[1][0] = sx_deg.to_radians().tan();
                sk.cols[0][1] = sy_deg.to_radians().tan();
                sk
            }
            UiTransformOp::Perspective(dist) => {
                let mut p = Mat4::IDENTITY;
                if dist.abs() > 1e-3 {
                    p.cols[2][3] = -1.0 / dist;
                }
                p
            }
        };
        m = m.mul_mat4(&step);
    }
    m.mul_mat4(&mat4_translate(-cx, -cy, 0.0))
}

fn axis_angle_mat4(x: f32, y: f32, z: f32, rad: f32) -> Mat4 {
    let len = (x * x + y * y + z * z).sqrt();
    if len < 1e-6 {
        return Mat4::IDENTITY;
    }
    let (ux, uy, uz) = (x / len, y / len, z / len);
    let (s, c) = rad.sin_cos();
    let t = 1.0 - c;
    Mat4 {
        cols: [
            [
                t * ux * ux + c,
                t * ux * uy + s * uz,
                t * ux * uz - s * uy,
                0.0,
            ],
            [
                t * ux * uy - s * uz,
                t * uy * uy + c,
                t * uy * uz + s * ux,
                0.0,
            ],
            [
                t * ux * uz + s * uy,
                t * uy * uz - s * ux,
                t * uz * uz + c,
                0.0,
            ],
            [0.0, 0.0, 0.0, 1.0],
        ],
    }
}

/// Projects a 2D point `(px, py)` through a 4x4 matrix (with perspective divide).
pub fn transform_point_2d(m: &Mat4, px: f32, py: f32) -> [f32; 2] {
    let x = m.cols[0][0] * px + m.cols[1][0] * py + m.cols[3][0];
    let y = m.cols[0][1] * px + m.cols[1][1] * py + m.cols[3][1];
    let w = m.cols[0][3] * px + m.cols[1][3] * py + m.cols[3][3];
    if w.abs() > 1e-5 {
        [x / w, y / w]
    } else {
        [x, y]
    }
}

/// Maps screen-space `(px, py)` back into the untransformed node's screen-aligned coordinate space
/// by inverting the accumulated 4x4 matrix (exact even under skew, rotation, and 3D perspective!).
pub fn screen_to_node_local(
    world_transform: &Mat4,
    rect_x: f32,
    rect_y: f32,
    px: f32,
    py: f32,
) -> [f32; 2] {
    // Ordinary untransformed HUD nodes need no inverse. An approximate
    // identity check would move the edge of small or distant targets.
    if world_transform.cols == Mat4::IDENTITY.cols {
        return [px - rect_x, py - rect_y];
    }
    let inv = world_transform.inverse();
    // Solve intersection of screen ray (px, py, z) with local plane z_local = 0 when perspective is present:
    let m = &world_transform.cols;
    let has_persp = m[0][3].abs() > 1e-6 || m[1][3].abs() > 1e-6 || m[2][3].abs() > 1e-6;
    if !has_persp {
        let p = transform_point_2d(&inv, px, py);
        return [p[0] - rect_x, p[1] - rect_y];
    }
    // Exact homography inversion for the z=0 plane: [col0, col1, col3] (3x3)
    let h = [
        [m[0][0], m[1][0], m[3][0]],
        [m[0][1], m[1][1], m[3][1]],
        [m[0][3], m[1][3], m[3][3]],
    ];
    if let Some(hi) = invert_3x3(h) {
        let lx = hi[0][0] * px + hi[0][1] * py + hi[0][2];
        let ly = hi[1][0] * px + hi[1][1] * py + hi[1][2];
        let lw = hi[2][0] * px + hi[2][1] * py + hi[2][2];
        if lw.abs() > 1e-6 {
            return [lx / lw - rect_x, ly / lw - rect_y];
        }
    }
    let p = transform_point_2d(&inv, px, py);
    [p[0] - rect_x, p[1] - rect_y]
}

fn invert_3x3(m: [[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let c01 = m[1][2] * m[2][0] - m[1][0] * m[2][2];
    let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
    if det.abs() < 1e-8 {
        return None;
    }
    let inv_d = 1.0 / det;
    Some([
        [
            c00 * inv_d,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv_d,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv_d,
        ],
        [
            c01 * inv_d,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv_d,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv_d,
        ],
        [
            c02 * inv_d,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv_d,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv_d,
        ],
    ])
}

#[derive(Clone, Debug)]
pub struct AlphaMaskTexture {
    pub width: u32,
    pub height: u32,
    pub alpha_u8: Vec<u8>,
}

impl AlphaMaskTexture {
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        if self.width == 0 || self.height == 0 || self.alpha_u8.is_empty() {
            return 0.0;
        }
        let x = ((u.clamp(0.0, 1.0) * (self.width - 1) as f32).round() as u32).min(self.width - 1);
        let y =
            ((v.clamp(0.0, 1.0) * (self.height - 1) as f32).round() as u32).min(self.height - 1);
        let idx = (y * self.width + x) as usize;
        self.alpha_u8.get(idx).copied().unwrap_or(0) as f32 / 255.0
    }
}

/// Evaluates precision non-rectangular hit-test in node-local coordinates `(lx, ly)` in `[0..w] x [0..h]`.
pub fn test_local_hit_shape(
    lx: f32,
    ly: f32,
    w: f32,
    h: f32,
    border_radius: [f32; 4],
    chamfer_px: f32,
    shape: &HitShapeSpec,
    alpha_masks: &HashMap<String, AlphaMaskTexture>,
) -> bool {
    if w <= 0.0 || h <= 0.0 || lx < 0.0 || ly < 0.0 || lx > w || ly > h {
        return false;
    }
    match shape {
        HitShapeSpec::Rect => true,
        HitShapeSpec::RoundedRect => {
            if chamfer_px > 0.0 {
                return sdf_chamfer_box(lx - w * 0.5, ly - h * 0.5, w * 0.5, h * 0.5, chamfer_px)
                    <= 0.0;
            }
            sdf_rounded_box(lx - w * 0.5, ly - h * 0.5, w * 0.5, h * 0.5, border_radius) <= 0.0
        }
        HitShapeSpec::Chamfer45(ch) => {
            let c = if *ch > 0.0 { *ch } else { chamfer_px };
            sdf_chamfer_box(lx - w * 0.5, ly - h * 0.5, w * 0.5, h * 0.5, c) <= 0.0
        }
        HitShapeSpec::Polygon(pts) => {
            let u = lx / w;
            let v = ly / h;
            point_in_polygon(u, v, pts)
        }
        HitShapeSpec::RingArc {
            inner_ratio,
            outer_ratio,
            start_deg,
            sweep_deg,
        } => {
            let cx = w * 0.5;
            let cy = h * 0.5;
            let r_max = cx.min(cy).max(1e-4);
            let dx = (lx - cx) / r_max;
            let dy = (ly - cy) / r_max;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < *inner_ratio || dist > *outer_ratio {
                return false;
            }
            if *sweep_deg >= 359.9 {
                return true;
            }
            let mut ang = dy.atan2(dx).to_degrees();
            let mut rel = (ang - start_deg) % 360.0;
            if rel < 0.0 {
                rel += 360.0;
            }
            ang = rel;
            ang <= *sweep_deg
        }
        HitShapeSpec::AlphaMask { mask_id, threshold } => {
            if let Some(mask) = alpha_masks.get(mask_id) {
                mask.sample(lx / w, ly / h) >= *threshold
            } else {
                true
            }
        }
    }
}

/// Strategy 5: 3D ray intersection against an oriented `WorldPanel3D` quad in world space!
/// Returns `Some((t_distance, local_u, local_v))` where `local_u, local_v in [0..1]`.
pub fn intersect_world_panel_ray(
    ray_origin: Vec3,
    ray_dir: Vec3,
    panel_center: Vec3,
    panel_right: Vec3,
    panel_up: Vec3,
    width_m: f32,
    height_m: f32,
) -> Option<(f32, f32, f32)> {
    let normal = Vec3::new(
        panel_right.y * panel_up.z - panel_right.z * panel_up.y,
        panel_right.z * panel_up.x - panel_right.x * panel_up.z,
        panel_right.x * panel_up.y - panel_right.y * panel_up.x,
    )
    .normalized();
    let denom = ray_dir.x * normal.x + ray_dir.y * normal.y + ray_dir.z * normal.z;
    if denom.abs() < 1e-6 {
        return None;
    }
    let oc = panel_center - ray_origin;
    let t = (oc.x * normal.x + oc.y * normal.y + oc.z * normal.z) / denom;
    if t <= 0.0 {
        return None;
    }
    let hit = ray_origin + ray_dir * t;
    let rel = hit - panel_center;
    let r_n = panel_right.normalized();
    let u_n = panel_up.normalized();
    let proj_x = rel.x * r_n.x + rel.y * r_n.y + rel.z * r_n.z;
    let proj_y = rel.x * u_n.x + rel.y * u_n.y + rel.z * u_n.z;
    let u = proj_x / width_m.max(1e-4) + 0.5;
    let v = 0.5 - proj_y / height_m.max(1e-4);
    if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
        Some((t, u, v))
    } else {
        None
    }
}

/// Exact analytical SDF for a box with per-corner radius `[TL, TR, BR, BL]` (matches `ui_sdf_primitive.slang`!).
pub fn sdf_rounded_box(px: f32, py: f32, bx: f32, by: f32, radii: [f32; 4]) -> f32 {
    let r = if px >= 0.0 {
        if py >= 0.0 { radii[2] } else { radii[1] }
    } else if py >= 0.0 {
        radii[3]
    } else {
        radii[0]
    };
    let r = r.min(bx.min(by)).max(0.0);
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    qx.max(qy).min(0.0) + (qx.max(0.0).hypot(qy.max(0.0))) - r
}

/// Exact analytical SDF for a 45-degree chamfered tech frame (matches `ui_sdf_primitive.slang`!).
pub fn sdf_chamfer_box(px: f32, py: f32, bx: f32, by: f32, chamfer: f32) -> f32 {
    let c = chamfer.min(bx.min(by)).max(0.0);
    let ax = px.abs();
    let ay = py.abs();
    let box_d = (ax - bx).max(ay - by);
    let diag_d = ((ax + ay) - (bx + by - c)) * std::f32::consts::FRAC_1_SQRT_2;
    box_d.max(diag_d)
}

pub fn point_in_polygon(x: f32, y: f32, pts: &[[f32; 2]]) -> bool {
    if pts.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (xi, yi) = (pts[i][0], pts[i][1]);
        let (xj, yj) = (pts[j][0], pts[j][1]);
        let intersects = ((yi > y) != (yj > y))
            && (x < (xj - xi) * (y - yi) / ((yj - yi).max(1e-6).copysign(yj - yi)) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Computes visual outline polygon points (in screen space) for UI Inspector hit-contour debug overlay!
pub fn sample_hit_contour_points(
    rect_x: f32,
    rect_y: f32,
    w: f32,
    h: f32,
    chamfer_px: f32,
    shape: &HitShapeSpec,
    world_transform: &Mat4,
) -> Vec<[f32; 2]> {
    let local_pts: Vec<[f32; 2]> = match shape {
        HitShapeSpec::Polygon(pts) => pts
            .iter()
            .map(|p| [rect_x + p[0] * w, rect_y + p[1] * h])
            .collect(),
        HitShapeSpec::Chamfer45(ch) => {
            let c = (*ch).max(chamfer_px).min(w.min(h) * 0.45);
            vec![
                [rect_x + c, rect_y],
                [rect_x + w - c, rect_y],
                [rect_x + w, rect_y + c],
                [rect_x + w, rect_y + h - c],
                [rect_x + w - c, rect_y + h],
                [rect_x + c, rect_y + h],
                [rect_x, rect_y + h - c],
                [rect_x, rect_y + c],
            ]
        }
        HitShapeSpec::RingArc {
            outer_ratio,
            start_deg,
            sweep_deg,
            ..
        } => {
            let cx = rect_x + w * 0.5;
            let cy = rect_y + h * 0.5;
            let r = (w.min(h) * 0.5) * outer_ratio;
            let steps = 24usize;
            (0..=steps)
                .map(|i| {
                    let a = (start_deg + sweep_deg * (i as f32 / steps as f32)).to_radians();
                    [cx + a.cos() * r, cy + a.sin() * r]
                })
                .collect()
        }
        _ => vec![
            [rect_x, rect_y],
            [rect_x + w, rect_y],
            [rect_x + w, rect_y + h],
            [rect_x, rect_y + h],
        ],
    };
    if world_transform.cols == Mat4::IDENTITY.cols {
        return local_pts;
    }
    local_pts
        .into_iter()
        .map(|p| transform_point_2d(world_transform, p[0], p[1]))
        .collect()
}

/// Deterministic damped spring state preserving position & velocity across mid-flight interruptions!
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SpringState {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub spec: SpringSpec,
}

impl SpringState {
    pub fn new(initial: f32, spec: SpringSpec) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            spec,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Sub-stepped semi-implicit Euler integration (stable for stiff springs, 100% deterministic).
    pub fn step(&mut self, dt: f32) -> f32 {
        let clamped_dt = dt.clamp(0.0, 0.1);
        let substeps = 4;
        let h = clamped_dt / substeps as f32;
        let inv_m = 1.0 / self.spec.mass.max(0.05);
        for _ in 0..substeps {
            let force = -self.spec.stiffness * (self.value - self.target)
                - self.spec.damping * self.velocity;
            self.velocity += force * inv_m * h;
            self.value += self.velocity * h;
        }
        if (self.value - self.target).abs() < 1e-4 && self.velocity.abs() < 1e-4 {
            self.value = self.target;
            self.velocity = 0.0;
        }
        self.value
    }

    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() < 1e-4 && self.velocity.abs() < 1e-4
    }
}

/// Directional focus & accessibility semantic node exported for gamepad/keyboard nav & screen readers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UiAccessibilityNode {
    pub id: String,
    pub role: String,
    pub label: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub expanded: Option<bool>,
    #[serde(default)]
    pub actions: Vec<String>,
    pub bounds: [f32; 4],
    pub focusable: bool,
    pub focused: bool,
    pub disabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusDir {
    Up,
    Down,
    Left,
    Right,
}

/// Solves geometric directional focus navigation (gamepad D-Pad / arrow keys) across focusable UI nodes.
pub fn solve_directional_focus(
    nodes: &[UiAccessibilityNode],
    current_id: Option<&str>,
    dir: FocusDir,
) -> Option<String> {
    let focusable: Vec<&UiAccessibilityNode> = nodes
        .iter()
        .filter(|n| n.focusable && !n.disabled)
        .collect();
    if focusable.is_empty() {
        return None;
    }
    let Some(cur_id) = current_id else {
        return Some(focusable[0].id.clone());
    };
    let Some(cur) = focusable.iter().find(|n| n.id == cur_id) else {
        return Some(focusable[0].id.clone());
    };
    let cx = cur.bounds[0] + cur.bounds[2] * 0.5;
    let cy = cur.bounds[1] + cur.bounds[3] * 0.5;

    let mut best: Option<(f32, &str)> = None;
    for cand in &focusable {
        if cand.id == cur.id {
            continue;
        }
        let tx = cand.bounds[0] + cand.bounds[2] * 0.5;
        let ty = cand.bounds[1] + cand.bounds[3] * 0.5;
        let dx = tx - cx;
        let dy = ty - cy;
        let valid = match dir {
            FocusDir::Up => dy < -2.0,
            FocusDir::Down => dy > 2.0,
            FocusDir::Left => dx < -2.0,
            FocusDir::Right => dx > 2.0,
        };
        if !valid {
            continue;
        }
        // Favor alignment along primary axis
        let score = match dir {
            FocusDir::Up | FocusDir::Down => dy.abs() + dx.abs() * 2.5,
            FocusDir::Left | FocusDir::Right => dx.abs() + dy.abs() * 2.5,
        };
        if best.map(|(bs, _)| score < bs).unwrap_or(true) {
            best = Some((score, &cand.id));
        }
    }
    best.map(|(_, id)| id.to_string())
        .or_else(|| Some(cur.id.clone()))
}
