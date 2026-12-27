//! Small portable producer for UI surfaces embedded in an existing host render pass.
//! Coordinates and clips are in logical pixels. The host supplies shaped glyph origins.
use super::{Draw, Frame};
use std::sync::Arc;

type V = [f32; 4];
type Glyph = [V; 11];
type Panel = [V; 19];

/// A resident curve span. Only valid in the atlas generation which produced it.
#[derive(Copy, Clone, Debug)]
pub struct Outline {
    base: u32,
    stem: u32,
    bounds: V,
    upem: f32,
    generation: u64,
}

#[derive(Default)]
pub struct CurveAtlas {
    texels: Arc<Vec<[i16; 4]>>,
    generation: u64,
}
impl CurveAtlas {
    /// Use a different generation for each font set, including replacements of equal length.
    pub fn new(generation: u64) -> Self {
        Self {
            generation,
            ..Default::default()
        }
    }
    pub fn bytes(&self) -> usize {
        self.texels.len() * 8
    }
    pub fn append(&mut self, encoded: &rh_text::EncodedGpuVectorGlyph) -> Outline {
        let data = Arc::make_mut(&mut self.texels);
        let base = data.len() as u32;
        data.extend_from_slice(&encoded.texels);
        let mut stem = 0;
        if encoded.has_stems() {
            stem = data.len() as u32 + 1;
            data.extend_from_slice(bytemuck::cast_slice(&encoded.stem_bands));
        }
        Outline {
            base,
            stem,
            bounds: encoded.em_bounds,
            upem: encoded.upem,
            generation: self.generation,
        }
    }
}

/// A command list for one logical viewport. Ranges can be interleaved with host content.
pub struct DisplayList {
    size: [f32; 2],
    scale: f32,
    panels: Vec<Panel>,
    glyphs: Vec<Glyph>,
    commands: Vec<Draw>,
    generation: u64,
    curves: Arc<Vec<[i16; 4]>>,
}
impl DisplayList {
    pub fn new(size: [f32; 2], pixels_per_point: f32, atlas: &CurveAtlas) -> Self {
        Self {
            size,
            scale: pixels_per_point,
            panels: vec![],
            glyphs: vec![],
            commands: vec![],
            generation: atlas.generation,
            curves: Arc::default(),
        }
    }
    /// Freeze after all shaped runs have appended their missing outlines.
    pub fn finish(&mut self, atlas: &CurveAtlas) -> Result<(), String> {
        if atlas.generation != self.generation {
            return Err("atlas changed during layout".into());
        }
        self.curves = atlas.texels.clone();
        self.frame().validate()
    }
    pub fn frame(&self) -> Frame<'_> {
        Frame {
            logical_size: self.size,
            glyphs: bytemuck::cast_slice(&self.glyphs),
            panels: bytemuck::cast_slice(&self.panels),
            curves: &self.curves,
            generation: self.generation,
            commands: &self.commands,
        }
    }
    pub fn len(&self) -> usize {
        self.commands.len()
    }
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
    /// Roll back one failed widget atomically. Outlines may stay resident for later widgets.
    pub fn truncate(&mut self, len: usize) {
        for cmd in self.commands.drain(len..).rev() {
            match cmd {
                Draw::Glyphs(r) => self.glyphs.truncate(r.start as usize),
                Draw::Panels(r) => self.panels.truncate(r.start as usize),
            }
        }
    }
    /// Fill and optional inset border. Corner radii are TL, TR, BR, BL.
    pub fn panel(&mut self, xywh: V, radii: V, color: V, border: V, stroke: f32, clip: V) {
        let mut p = [[0.; 4]; 19];
        p[0] = xywh;
        p[1] = radii;
        p[2] = color;
        p[4] = border;
        p[6][0] = stroke;
        p[10][1] = 1.;
        p[11] = clip;
        for i in 0..4 {
            p[12 + i][i] = 1.;
        }
        let first = self.panels.len() as u32;
        self.panels.push(p);
        self.commands.push(Draw::Panels(first..first + 1));
    }
    /// A run is a single draw. On a missing or stale glyph the whole run is rejected.
    pub fn text(
        &mut self,
        glyphs: impl IntoIterator<Item = (Outline, [f32; 2])>,
        size: f32,
        color: V,
        clip: V,
    ) -> bool {
        let first = self.glyphs.len();
        let px = self.scale * size;
        if !px.is_finite() || px <= 0. {
            return false;
        }
        for (o, [x, y]) in glyphs {
            if o.generation != self.generation {
                self.glyphs.truncate(first);
                return false;
            }
            let [l, b, r, t] = o.bounds;
            let s = size / o.upem;
            let pad = o.upem / px.max(1.);
            let mut g = [[0.; 4]; 11];
            g[0] = [
                x + (l - pad) * s,
                y - (t + pad) * s,
                x + (r + pad) * s,
                y - (b - pad) * s,
            ];
            g[1] = [l - pad, t + pad, r + pad, b - pad];
            g[2] = color;
            g[3] = color;
            let ppem = (px * 256.).round().clamp(1., 65535.) as u32;
            g[4] = bytemuck::cast([o.base, 1u32, o.stem, ((o.upem as u32) << 16) | ppem]);
            g[6] = clip;
            for i in 0..4 {
                g[7 + i][i] = 1.;
            }
            self.glyphs.push(g);
        }
        let end = self.glyphs.len();
        if first != end {
            self.commands.push(Draw::Glyphs(first as u32..end as u32));
        }
        true
    }
    /// Coalesce adjacent instances within a single host callback, preserving paint order.
    pub fn compact_since(&mut self, start: usize) {
        let mut out = start;
        for i in start..self.commands.len() {
            let next = self.commands[i].clone();
            if out > start {
                match (&mut self.commands[out - 1], &next) {
                    (Draw::Panels(a), Draw::Panels(b)) | (Draw::Glyphs(a), Draw::Glyphs(b))
                        if a.end == b.start =>
                    {
                        a.end = b.end;
                        continue;
                    }
                    _ => {}
                }
            }
            self.commands[out] = next;
            out += 1;
        }
        self.commands.truncate(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn order_rollback_and_generation() {
        let atlas = CurveAtlas::new(4);
        let mut list = DisplayList::new([120., 40.], 1.5, &atlas);
        for _ in 0..3 {
            list.panel(
                [0., 0., 42., 21.],
                [3.; 4],
                [1.; 4],
                [0.; 4],
                0.,
                [0., 0., 120., 40.],
            );
        }
        list.compact_since(1);
        assert_eq!(
            list.frame().commands,
            &[Draw::Panels(0..1), Draw::Panels(1..3)]
        );
        list.truncate(1);
        assert_eq!(list.panels.len(), 1);
        assert!(list.finish(&CurveAtlas::new(5)).is_err());
        list.finish(&atlas).unwrap();
    }
}
