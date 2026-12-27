//! RHF1. Same-machine little-endian frame stream. No Rust objects or GPU handles.
use super::{Draw, Frame, GLYPH_SIZE, PANEL_SIZE};

const MAGIC: &[u8; 4] = b"RHF1";
const HEADER: usize = 40;
const LIMIT: usize = 256 * 1024 * 1024;

impl Frame<'_> {
    /// A receiver may acknowledge the immutable prefix of its own atlas.
    pub fn encode(&self, known: Option<(u64, usize)>) -> Result<Vec<u8>, String> {
        self.validate()?;
        let skip = known
            .filter(|&(g, n)| g == self.generation && n <= self.curves.len())
            .map_or(0, |(_, n)| n);
        let size = checked_size(
            self.commands.len(),
            self.glyphs.len(),
            self.panels.len(),
            self.curves.len() - skip,
        )?;
        let mut out = Vec::with_capacity(size);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.generation.to_le_bytes());
        for f in self.logical_size {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for n in [
            self.commands.len(),
            self.glyphs.len(),
            self.panels.len(),
            skip,
            self.curves.len(),
        ] {
            out.extend_from_slice(
                &u32::try_from(n)
                    .map_err(|_| "oversized frame")?
                    .to_le_bytes(),
            );
        }
        for command in self.commands {
            let (kind, range) = match command {
                Draw::Glyphs(r) => (0u32, r),
                Draw::Panels(r) => (1, r),
            };
            for word in [kind, range.start, range.end] {
                out.extend_from_slice(&word.to_le_bytes());
            }
        }
        out.extend_from_slice(self.glyphs);
        out.extend_from_slice(self.panels);
        out.extend_from_slice(bytemuck::cast_slice(&self.curves[skip..]));
        Ok(out)
    }
}

fn checked_size(cmd: usize, glyph: usize, panel: usize, curve: usize) -> Result<usize, String> {
    if cfg!(target_endian = "big") {
        return Err("RHF1 requires a little-endian host".into());
    }
    let size = HEADER
        .saturating_add(cmd.saturating_mul(12))
        .saturating_add(glyph)
        .saturating_add(panel)
        .saturating_add(curve.saturating_mul(8));
    if size > LIMIT || !glyph.is_multiple_of(GLYPH_SIZE) || !panel.is_multiple_of(PANEL_SIZE) {
        return Err("invalid frame size".into());
    }
    Ok(size)
}

/// Keep one decoder per view. Drop it and the GPU cache on plugin replacement.
#[derive(Default)]
pub struct DecodedFrame {
    generation: Option<u64>,
    curves: Vec<[i16; 4]>,
    commands: Vec<Draw>,
}
impl DecodedFrame {
    pub fn atlas(&self) -> Option<(u64, usize)> {
        self.generation.map(|g| (g, self.curves.len()))
    }

    pub fn decode<'a>(&'a mut self, input: &'a [u8]) -> Result<Frame<'a>, String> {
        if input.len() < HEADER || &input[..4] != MAGIC {
            return Err("expected RHF1 header".into());
        }
        let generation = u64::from_le_bytes(input[4..12].try_into().unwrap());
        let word = |off: usize| u32::from_le_bytes(input[off..off + 4].try_into().unwrap());
        let logical_size = [f32::from_bits(word(12)), f32::from_bits(word(16))];
        let [count, glyph, panel, skip, n] = [20, 24, 28, 32, 36].map(|i| word(i) as usize);
        let delta = n.checked_sub(skip).ok_or("invalid atlas length")?;
        if n > LIMIT / 8 || checked_size(count, glyph, panel, delta)? != input.len() {
            return Err("truncated or trailing bytes".into());
        }
        if skip != 0 && self.atlas() != Some((generation, skip)) {
            return Err("atlas prefix unavailable".into());
        }
        self.commands.clear();
        let mut off = HEADER;
        for _ in 0..count {
            let range = word(off + 4)..word(off + 8);
            self.commands.push(match word(off) {
                0 => Draw::Glyphs(range),
                1 => Draw::Panels(range),
                _ => return Err("invalid command".into()),
            });
            off += 12;
        }
        let (glyphs, rest) = input[off..].split_at(glyph);
        let (panels, tail) = rest.split_at(panel);
        self.generation = None;
        self.curves.truncate(skip);
        self.curves.extend(
            tail.chunks_exact(8)
                .map(bytemuck::pod_read_unaligned::<[i16; 4]>),
        );
        let frame = Frame {
            logical_size,
            glyphs,
            panels,
            curves: &self.curves,
            generation,
            commands: &self.commands,
        };
        frame.validate()?;
        self.generation = Some(generation);
        Ok(frame)
    }
}

#[test]
fn checks_lengths_commands_and_atlas_before_rendering() {
    let mut f = Frame {
        logical_size: [800., 500.],
        glyphs: &[],
        panels: &[0; PANEL_SIZE],
        curves: &[[0; 4]],
        generation: 3,
        commands: &[Draw::Panels(0..1)],
    };
    let bytes = f.encode(None).unwrap();
    let mut receiver = DecodedFrame::default();
    for length in 0..bytes.len() {
        assert!(receiver.decode(&bytes[..length]).is_err());
    }
    assert_eq!(
        receiver.decode(&bytes).unwrap().logical_size,
        f.logical_size
    );
    f.curves = &[[0; 4], [1; 4]];
    let delta = f.encode(receiver.atlas()).unwrap();
    assert_eq!(delta.len(), bytes.len());
    assert!(DecodedFrame::default().decode(&delta).is_err());
    assert_eq!(receiver.decode(&delta).unwrap().curves, f.curves);
    let mut bad = bytes;
    bad[HEADER + 8] = 2;
    assert!(receiver.decode(&bad).is_err());
    assert_eq!(receiver.atlas(), None);
}
