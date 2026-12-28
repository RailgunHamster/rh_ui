//! CPU painter for OpenType COLR version 1. Geometry and clip masks use the
//! same device coordinate system. Accumulate premultiplied pixels, then
//! export straight sRGB at the ColorGlyph boundary.
use super::{ColorGlyph, FontSource};
use swash::zeno::{Command, Mask, PathBuilder};
use ttf_parser::{Face, GlyphId, OutlineBuilder, RgbaColor, Transform, colr::*};

type Pixel = [f32; 4];
fn pixel(c: RgbaColor) -> Pixel {
    let a = c.alpha as f32 / 255.;
    [
        c.red as f32 * a / 255.,
        c.green as f32 * a / 255.,
        c.blue as f32 * a / 255.,
        a,
    ]
}
fn mix(a: Pixel, b: Pixel, t: f32) -> Pixel {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
fn gradient(stops: &[ColorStop], extend: GradientExtend, t: f32) -> Pixel {
    let first = &stops[0];
    let last = &stops[stops.len() - 1];
    let span = last.stop_offset - first.stop_offset;
    let t = if span <= 0. {
        t
    } else {
        match extend {
            GradientExtend::Pad => t,
            GradientExtend::Repeat => first.stop_offset + (t - first.stop_offset).rem_euclid(span),
            GradientExtend::Reflect => {
                last.stop_offset - ((t - first.stop_offset).rem_euclid(2. * span) - span).abs()
            }
        }
    };
    let n = stops.partition_point(|s| s.stop_offset <= t);
    if n == 0 {
        return pixel(first.color);
    }
    if n == stops.len() {
        return pixel(last.color);
    }
    let (a, b) = (&stops[n - 1], &stops[n]);
    mix(
        pixel(a.color),
        pixel(b.color),
        (t - a.stop_offset) / (b.stop_offset - a.stop_offset),
    )
}
fn sample(p: &Paint, stops: &[ColorStop], x: f32, y: f32) -> Pixel {
    match p {
        Paint::Solid(c) => pixel(*c),
        Paint::LinearGradient(g) => {
            let (vx, vy) = (g.x1 - g.x0, g.y1 - g.y0);
            let (wx, wy) = (g.x2 - g.x0, g.y2 - g.y0);
            let den = vx * wy - vy * wx;
            if den.abs() < 1e-8 {
                return [0.; 4];
            }
            gradient(stops, g.extend, ((x - g.x0) * wy - (y - g.y0) * wx) / den)
        }
        Paint::RadialGradient(g) => {
            // Solve |P-(C0+t*dC)| = r0 + t*dr and take the last visible circle.
            let (x, y) = (x - g.x0, y - g.y0);
            let (dx, dy, dr) = (g.x1 - g.x0, g.y1 - g.y0, g.r1 - g.r0);
            let a = dx * dx + dy * dy - dr * dr;
            let b = x * dx + y * dy + g.r0 * dr;
            let c = x * x + y * y - g.r0 * g.r0;
            let d = b * b - a * c;
            if d < 0. {
                return [0.; 4];
            }
            let roots = if a.abs() < 1e-7 {
                [c / (2. * b); 2]
            } else {
                [(b - d.sqrt()) / a, (b + d.sqrt()) / a]
            };
            let t = roots
                .into_iter()
                .filter(|t| t.is_finite() && g.r0 + t * dr >= 0.)
                .fold(f32::NEG_INFINITY, f32::max);
            if !t.is_finite() {
                return [0.; 4];
            }
            gradient(stops, g.extend, t)
        }
        Paint::SweepGradient(g) => {
            let theta = (y - g.center_y)
                .atan2(x - g.center_x)
                .rem_euclid(std::f32::consts::TAU)
                / std::f32::consts::PI;
            let span = g.end_angle - g.start_angle;
            if span.abs() < 1e-7 {
                return [0.; 4];
            }
            gradient(stops, g.extend, (theta - 1. - g.start_angle) / span)
        }
    }
}
type Rgb = [f32; 3];
fn luminosity(c: Rgb) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}
fn range(c: Rgb) -> (f32, f32) {
    (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]))
}
fn saturation(c: Rgb) -> f32 {
    let (lo, hi) = range(c);
    hi - lo
}
fn set_sat(c: Rgb, s: f32) -> Rgb {
    let (lo, hi) = range(c);
    if hi > lo {
        c.map(|v| (v - lo) * s / (hi - lo))
    } else {
        [0.; 3]
    }
}
fn set_lum(c: Rgb, l: f32) -> Rgb {
    let delta = l - luminosity(c);
    let adjusted = c.map(|v| v + delta);
    let (lo, hi) = range(adjusted);
    let mut scale = 1.0_f32;
    if lo < 0. {
        scale = scale.min(l / (l - lo))
    }
    if hi > 1. {
        scale = scale.min((1. - l) / (hi - l))
    }
    adjusted.map(|v| (l + (v - l) * scale).clamp(0., 1.))
}
fn composite(s: Pixel, d: Pixel, mode: CompositeMode) -> Pixel {
    use CompositeMode::*;
    let (sa, da) = (s[3], d[3]);
    let (sf, df) = match mode {
        Clear => (0., 0.),
        Source => (1., 0.),
        Destination => (0., 1.),
        SourceOver => (1., 1. - sa),
        DestinationOver => (1. - da, 1.),
        SourceIn => (da, 0.),
        DestinationIn => (0., sa),
        SourceOut => (1. - da, 0.),
        DestinationOut => (0., 1. - sa),
        SourceAtop => (da, 1. - sa),
        DestinationAtop => (1. - da, sa),
        Xor => (1. - da, 1. - sa),
        Plus => (1., 1.),
        _ if sa == 0. => return d,
        _ if da == 0. => return s,
        _ => {
            let mut dst = [0.; 4];
            dst[3] = sa + da - sa * da;
            let rgb = |p: Pixel| [p[0] / p[3], p[1] / p[3], p[2] / p[3]];
            let blended = match mode {
                Hue => set_lum(set_sat(rgb(s), saturation(rgb(d))), luminosity(rgb(d))),
                Saturation => set_lum(set_sat(rgb(d), saturation(rgb(s))), luminosity(rgb(d))),
                Color => set_lum(rgb(s), luminosity(rgb(d))),
                Luminosity => set_lum(rgb(d), luminosity(rgb(s))),
                _ => [0.; 3],
            };
            for i in 0..3 {
                let (a, b) = (s[i] / sa, d[i] / da);
                let hard = |x: f32, y: f32| {
                    if x <= 0.5 {
                        2. * x * y
                    } else {
                        1. - 2. * (1. - x) * (1. - y)
                    }
                };
                let v = match mode {
                    Multiply => a * b,
                    Screen => a + b - a * b,
                    Darken => a.min(b),
                    Lighten => a.max(b),
                    Overlay => hard(b, a),
                    HardLight => hard(a, b),
                    ColorDodge => {
                        if b == 0. {
                            0.
                        } else {
                            (b / (1. - a)).min(1.)
                        }
                    }
                    ColorBurn => {
                        if b == 1. {
                            1.
                        } else {
                            1. - ((1. - b) / a).min(1.)
                        }
                    }
                    SoftLight => {
                        if a <= 0.5 {
                            b - (1. - 2. * a) * b * (1. - b)
                        } else {
                            let v = if b <= 0.25 {
                                ((16. * b - 12.) * b + 4.) * b
                            } else {
                                b.sqrt()
                            };
                            b + (2. * a - 1.) * (v - b)
                        }
                    }
                    Difference => (b - a).abs(),
                    Exclusion => b + a - 2. * b * a,
                    Hue | Saturation | Color | Luminosity => blended[i],
                    _ => unreachable!(),
                };
                dst[i] = s[i] * (1. - da) + d[i] * (1. - sa) + v * sa * da;
            }
            return dst;
        }
    };
    std::array::from_fn(|i| (s[i] * sf + d[i] * df).min(1.))
}
struct Path {
    commands: Vec<Command>,
    transform: Transform,
}
impl Path {
    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let t = self.transform;
        (t.a * x + t.c * y + t.e, t.b * x + t.d * y + t.f)
    }
}
impl OutlineBuilder for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        self.commands.move_to(self.point(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.commands.line_to(self.point(x, y));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.commands.quad_to(self.point(a, b), self.point(x, y));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.commands
            .curve_to(self.point(a, b), self.point(c, d), self.point(x, y));
    }
    fn close(&mut self) {
        self.commands.close();
    }
}
struct Canvas<'a, 'b> {
    face: &'b Face<'a>,
    palette: u16,
    width: u32,
    height: u32,
    path: Path,
    pending_outline: bool,
    transforms: Vec<Transform>,
    clips: Vec<Vec<u8>>,
    layers: Vec<(Vec<Pixel>, CompositeMode)>,
    pixels: Vec<Pixel>,
    failed: bool,
    budget: usize,
}
impl Canvas<'_, '_> {
    fn charge(&mut self) -> bool {
        let size = self.pixels.len();
        if self.failed
            || self.budget < size
            || self.layers.len() * size * 16 + self.clips.len() * size > 32 * 1024 * 1024
        {
            self.failed = true;
            return false;
        }
        self.budget -= size;
        true
    }
}
impl<'a> Painter<'a> for Canvas<'a, '_> {
    fn outline_glyph(&mut self, g: GlyphId) {
        self.path.commands.clear();
        if self.failed {
            return;
        }
        self.pending_outline = true;
        self.face.outline_glyph(g, &mut self.path);
    }
    fn push_clip(&mut self) {
        self.pending_outline = false;
        if !self.charge() {
            return;
        }
        let mut mask = vec![0; self.pixels.len()];
        if !self.path.commands.is_empty() {
            Mask::new(self.path.commands.as_slice())
                .size(self.width, self.height)
                .render_into(&mut mask, None);
        }
        if let Some(outer) = self.clips.last() {
            for (a, b) in mask.iter_mut().zip(outer) {
                *a = ((u16::from(*a) * u16::from(*b) + 127) / 255) as u8;
            }
        }
        self.clips.push(mask);
    }
    fn push_clip_box(&mut self, b: ClipBox) {
        self.path.commands.clear();
        self.path.move_to(b.x_min, b.y_min);
        self.path.line_to(b.x_max, b.y_min);
        self.path.line_to(b.x_max, b.y_max);
        self.path.line_to(b.x_min, b.y_max);
        self.path.close();
        self.push_clip();
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }
    fn paint(&mut self, p: Paint<'a>) {
        if !self.charge() {
            return;
        }
        let coords = self.face.variation_coordinates();
        let mut stops: Vec<_> = match &p {
            Paint::Solid(_) => vec![],
            Paint::LinearGradient(g) => g.stops(self.palette, coords).take(1025).collect(),
            Paint::RadialGradient(g) => g.stops(self.palette, coords).take(1025).collect(),
            Paint::SweepGradient(g) => g.stops(self.palette, coords).take(1025).collect(),
        };
        if stops.len() > 1024 || (stops.is_empty() && !matches!(p, Paint::Solid(_))) {
            self.failed = true;
            return;
        }
        stops.sort_by(|a, b| a.stop_offset.total_cmp(&b.stop_offset));
        let t = self.path.transform;
        let det = t.a * t.d - t.b * t.c;
        if !det.is_finite() || det.abs() < 1e-16 {
            return;
        }
        // In a mixed table, v0 layers send outline + paint without push_clip.
        let implicit_clip = self.pending_outline;
        if implicit_clip {
            self.push_clip();
            if self.failed {
                return;
            }
        }
        for (i, d) in self.pixels.iter_mut().enumerate() {
            let coverage = self.clips.last().map_or(255, |m| m[i]);
            if coverage == 0 {
                continue;
            }
            let x = (i % self.width as usize) as f32 + 0.5 - t.e;
            let y = (i / self.width as usize) as f32 + 0.5 - t.f;
            let s = sample(
                &p,
                &stops,
                (x * t.d - y * t.c) / det,
                (y * t.a - x * t.b) / det,
            );
            *d = composite(
                s.map(|c| c * coverage as f32 / 255.),
                *d,
                CompositeMode::SourceOver,
            );
        }
        if implicit_clip {
            self.pop_clip();
        }
    }
    fn push_transform(&mut self, t: Transform) {
        self.transforms.push(self.path.transform);
        self.path.transform = Transform::combine(self.path.transform, t);
    }
    fn pop_transform(&mut self) {
        if let Some(t) = self.transforms.pop() {
            self.path.transform = t;
        }
    }
    fn push_layer(&mut self, mode: CompositeMode) {
        if !self.charge() {
            return;
        }
        let empty = vec![[0.; 4]; self.pixels.len()];
        self.layers
            .push((std::mem::replace(&mut self.pixels, empty), mode));
    }
    fn pop_layer(&mut self) {
        if let Some((prev, mode)) = self.layers.pop() {
            for (s, d) in self.pixels.iter_mut().zip(prev) {
                *s = composite(*s, d, mode);
            }
        }
    }
}
pub(super) fn render(font: &FontSource, gid: u16, px: f32, weight: u16) -> Option<ColorGlyph> {
    let mut face = Face::parse(&font.data, font.face_index).ok()?;
    for (tag, value) in font.coordinates(weight) {
        face.set_variation(
            ttf_parser::Tag::from_bytes(tag.as_bytes().try_into().ok()?),
            value,
        )?;
    }
    let id = GlyphId(gid);
    let scale = px / face.units_per_em() as f32;
    let bounds = face
        .tables()
        .colr?
        .clip_box(id, face.variation_coordinates());
    let (l, b, r, t) = if let Some(rect) = bounds {
        (
            rect.x_min * scale,
            rect.y_min * scale,
            rect.x_max * scale,
            rect.y_max * scale,
        )
    } else {
        (-px, -px, 2. * px, 2. * px)
    };
    let left = l.floor();
    let top = t.ceil();
    let width = (r.ceil() - left) as u32;
    let height = (top - b.floor()) as u32;
    if width == 0 || height == 0 || width > 2048 || height > 2048 || width * height > 1048576 {
        return None;
    }
    let transform = Transform::new(scale, 0., 0., -scale, -left, top);
    let mut canvas = Canvas {
        face: &face,
        palette: font.instance.palette,
        width,
        height,
        pending_outline: false,
        path: Path {
            commands: vec![],
            transform,
        },
        transforms: vec![],
        clips: vec![],
        layers: vec![],
        pixels: vec![[0.; 4]; (width * height) as usize],
        failed: false,
        budget: 96 * 1024 * 1024,
    };
    face.paint_color_glyph(
        id,
        canvas.palette,
        RgbaColor::new(0, 0, 0, 255),
        &mut canvas,
    )?;
    if canvas.failed || !canvas.layers.is_empty() || !canvas.clips.is_empty() {
        return None;
    }
    let (mut minx, mut miny, mut maxx, mut maxy) = (width, height, 0, 0);
    for (i, c) in canvas.pixels.iter().enumerate() {
        if c[3] < 0.5 / 255. {
            continue;
        }
        let x = i as u32 % width;
        let y = i as u32 / width;
        minx = minx.min(x);
        maxx = maxx.max(x);
        miny = miny.min(y);
        maxy = maxy.max(y);
    }
    if minx > maxx || miny > maxy {
        return None;
    }
    let mut rgba = Vec::new();
    for y in miny..=maxy {
        for x in minx..=maxx {
            let c = canvas.pixels[(y * width + x) as usize];
            for v in &c[..3] {
                rgba.push((v / c[3] * 255.).round() as u8);
            }
            rgba.push((c[3] * 255.).round() as u8);
        }
    }
    Some(ColorGlyph {
        width: maxx - minx + 1,
        height: maxy - miny + 1,
        left_px: left as i32 + minx as i32,
        top_px: top as i32 - miny as i32,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nonseparable_blends_keep_the_requested_luminance() {
        let s = [0.9, 0.2, 0.4, 1.];
        let d = [0.1, 0.6, 0.5, 1.];
        for m in [
            CompositeMode::Hue,
            CompositeMode::Saturation,
            CompositeMode::Color,
            CompositeMode::Luminosity,
        ] {
            let target = if matches!(m, CompositeMode::Luminosity) {
                s
            } else {
                d
            };
            let p = composite(s, d, m);
            assert!(p.into_iter().all(|v| (0.0..=1.0).contains(&v)));
            assert!(
                (luminosity([p[0], p[1], p[2]]) - luminosity([target[0], target[1], target[2]]))
                    .abs()
                    < 1e-5
            );
            assert_eq!(composite([0.; 4], d, m), d);
        }
    }
}
