use super::{Mat4, transform_point_2d};

/// Convex screen footprint shared by group rasterization and backdrop visibility.
/// Clipping two rotated groups can produce more than four vertices.
pub(super) fn clipped_quad(
    xf: &Mat4,
    rect: [f32; 4],
    clip: [f32; 4],
    parent: &[[f32; 2]],
) -> Vec<[f32; 2]> {
    if rect[2] <= 0.0 || rect[3] <= 0.0 || clip[0] >= clip[2] || clip[1] >= clip[3] {
        return Vec::new();
    }
    let [x, y, w, h] = rect;
    let polygon = vec![
        transform_point_2d(xf, x, y),
        transform_point_2d(xf, x + w, y),
        transform_point_2d(xf, x + w, y + h),
        transform_point_2d(xf, x, y + h),
    ];
    clipped_polygon(polygon, clip, parent)
}

pub(super) fn clipped_polygon(
    mut polygon: Vec<[f32; 2]>,
    clip: [f32; 4],
    parent: &[[f32; 2]],
) -> Vec<[f32; 2]> {
    if polygon.iter().flatten().any(|v| !v.is_finite()) {
        return Vec::new();
    }
    if signed_area(&polygon) < 0.0 {
        polygon.reverse();
    }
    let [l, t, r, b] = clip;
    let scissor = [[l, t], [r, t], [r, b], [l, b]];
    for boundary in [scissor.as_slice(), parent] {
        for (&a, &b) in boundary.iter().zip(boundary.iter().cycle().skip(1)) {
            polygon = clip_edge(polygon, a, b);
            if polygon.is_empty() {
                return polygon;
            }
        }
    }
    if polygon.len() < 3 || signed_area(&polygon) <= 0.0 {
        polygon.clear();
    }
    polygon
}

pub(super) fn clip_edge(polygon: Vec<[f32; 2]>, a: [f32; 2], b: [f32; 2]) -> Vec<[f32; 2]> {
    let side = |p: [f32; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let Some(&last) = polygon.last() else {
        return polygon;
    };
    if polygon.iter().all(|&point| side(point) >= 0.0) {
        return polygon;
    }
    let mut out = Vec::with_capacity(polygon.len() + 1);
    let mut prev = last;
    let mut prev_d = side(prev);
    for point in polygon {
        let distance = side(point);
        if distance * prev_d < 0.0 {
            let k = prev_d / (prev_d - distance);
            out.push([
                prev[0] + (point[0] - prev[0]) * k,
                prev[1] + (point[1] - prev[1]) * k,
            ]);
        }
        if distance >= 0.0 {
            out.push(point);
        }
        prev = point;
        prev_d = distance;
    }
    if out.len() < 3 || signed_area(&out) <= 0.0 {
        out.clear();
    }
    out
}

pub(super) fn signed_area(points: &[[f32; 2]]) -> f64 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a[0] as f64 * b[1] as f64 - a[1] as f64 * b[0] as f64)
        .sum()
}

/// Place the surface on the same physical pixel grid as the main canvas.
pub(super) fn attachment_rect(points: &[[f32; 2]], dpi: f32) -> [f32; 4] {
    let mut min = [f32::INFINITY; 2];
    let mut max = [f32::NEG_INFINITY; 2];
    for point in points {
        for axis in 0..2 {
            min[axis] = min[axis].min((point[axis] * dpi).floor());
            max[axis] = max[axis].max((point[axis] * dpi).ceil());
        }
    }
    [
        min[0] / dpi,
        min[1] / dpi,
        (max[0] - min[0]) / dpi,
        (max[1] - min[1]) / dpi,
    ]
}
