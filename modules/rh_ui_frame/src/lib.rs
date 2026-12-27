//! Portable SDR path for the Universal UI draw packet. The host owns device, surface and submission.
use std::ops::Range;

pub const WGSL: &str = include_str!("universal.wgsl");
pub const GLYPH_SIZE: usize = 176;
pub const PANEL_SIZE: usize = 304;
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Draw {
    Glyphs(Range<u32>),
    Panels(Range<u32>),
}

/// Trusted, host-generated data only. Native-endian bytes from the repr(C) engine instances.
pub struct Frame<'a> {
    pub logical_size: [f32; 2],
    pub glyphs: &'a [u8],
    pub panels: &'a [u8],
    pub curves: &'a [[i16; 4]],
    /// Unique to the lifetime of an append-only atlas. Change when clearing or replacing it.
    pub generation: u64,
    pub commands: &'a [Draw],
}
impl Frame<'_> {
    pub fn validate(&self) -> Result<(), String> {
        if !self.logical_size.iter().all(|v| v.is_finite() && *v > 0.) {
            return Err("invalid logical viewport".into());
        }
        if !self.glyphs.len().is_multiple_of(GLYPH_SIZE)
            || !self.panels.len().is_multiple_of(PANEL_SIZE)
        {
            return Err("instance ABI mismatch".into());
        }
        for cmd in self.commands {
            let (range, n) = match cmd {
                Draw::Glyphs(r) => (r, self.glyphs.len() / GLYPH_SIZE),
                Draw::Panels(r) => (r, self.panels.len() / PANEL_SIZE),
            };
            if range.start > range.end || range.end as usize > n {
                return Err(format!("invalid draw range {cmd:?}"));
            }
        }
        for g in self.glyphs.chunks_exact(GLYPH_SIZE) {
            let word =
                |offset| u32::from_ne_bytes(g[offset..offset + 4].try_into().unwrap()) as usize;
            let start = word(64);
            let stem = word(72);
            let invalid = self.curves.len().saturating_sub(start) < 2
                || (stem != 0 && self.curves.len().saturating_sub(stem - 1) < 4);
            if invalid {
                return Err("glyph points outside vector atlas".into());
            }
            let [h, v, ..] = self.curves[start + 1];
            if h <= 0 || v <= 0 || (h as usize + v as usize) > self.curves.len() - start - 2 {
                return Err("invalid glyph band table".into());
            }
        }
        Ok(())
    }
}

mod wire;
pub use wire::DecodedFrame;
