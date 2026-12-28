//! Logical UTF-8 offsets remain stable through script itemization, BiDi and font fallback.
use super::*;
use unicode_bidi::{BidiInfo, Level};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionalRun {
    pub start: usize,
    pub end: usize,
    pub level: u8,
}
/// Visual order per paragraph. None requests the first strong direction (UAX #9 P2/P3).
pub fn directional_runs(text: &str, base_rtl: Option<bool>) -> Vec<DirectionalRun> {
    if text.is_empty() {
        return vec![];
    }
    if base_rtl != Some(true) && text.is_ascii() && !text.contains(['\n', '\r']) {
        return vec![DirectionalRun {
            start: 0,
            end: text.len(),
            level: 0,
        }];
    }
    let info = BidiInfo::new(
        text,
        base_rtl.map(|rtl| if rtl { Level::rtl() } else { Level::ltr() }),
    );
    let mut out = Vec::new();
    for p in &info.paragraphs {
        let (levels, runs) = info.visual_runs(p, p.range.clone());
        for range in runs {
            if !range.is_empty() {
                out.push(DirectionalRun {
                    start: range.start,
                    end: range.end,
                    level: levels[range.start].number(),
                });
            }
        }
    }
    out
}

pub(super) struct Item<'a> {
    pub start: usize,
    pub end: usize,
    pub text: &'a str,
    pub face: Option<(usize, bool)>,
    pub rtl: bool,
    pub script: Option<Script>,
    pub replacement: bool,
}

fn script_of(s: &str) -> Option<Script> {
    s.chars()
        .map(|c| c.script())
        .find(|v| !matches!(v, Script::Common | Script::Inherited | Script::Unknown))
}
pub(super) fn nonprinting(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,0xad|0x34f|0x61c|0x180b..=0x180f|0x200b..=0x200f|0x2028..=0x202e|0x2060..=0x206f|0xfe00..=0xfe0f|0xfeff|0xe0000..=0xe007f|0xe0100..=0xe01ef)
}

/// Per-face probe results for on-demand diagnostics. Contains no input text or paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Coverage {
    OutOfRange,
    InvalidFace,
    MissingGlyph,
    BaseOnly,
    SeparateEmoji,
    Color,
    Outline,
    Ignorable,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClusterCoverage {
    pub byte_start: usize,
    pub byte_end: usize,
    pub face: Option<usize>,
    /// In font_names() order. Ignorable controls require no font.
    pub coverage: Vec<Coverage>,
}

impl TextShapingEngine {
    /// Explicit diagnostic pass. Never run the all-face probes on the render hot path.
    pub fn inspect_coverage(
        &self,
        text: &str,
        family: FontFamilyKind,
        weight: u16,
    ) -> Vec<ClusterCoverage> {
        text.grapheme_indices(true)
            .map(|(byte_start, s)| {
                let face = self.cluster_face(s, family, weight).map(|p| p.0);
                let mut coverage = vec![Coverage::Ignorable; self.fonts.len()];
                self.select_cluster(s, family, weight, Some(&mut coverage));
                ClusterCoverage {
                    byte_start,
                    byte_end: byte_start + s.len(),
                    face,
                    coverage,
                }
            })
            .collect()
    }

    fn cluster_face(&self, s: &str, family: FontFamilyKind, weight: u16) -> Option<(usize, bool)> {
        self.select_cluster(s, family, weight, None)
    }
    fn select_cluster(
        &self,
        s: &str,
        family: FontFamilyKind,
        weight: u16,
        mut diagnostics: Option<&mut [Coverage]>,
    ) -> Option<(usize, bool)> {
        let base = s.chars().find(|&c| !nonprinting(c))?;
        let primary = self
            .resolve_char_for_style(base, family, weight)
            .map(|(i, _, w)| (i, w));
        if diagnostics.is_none() && base.len_utf8() == s.len() {
            return primary;
        }
        let text_form = s.contains('\u{fe0e}');
        let emoji = !text_form
            && (s.contains(['\u{fe0f}', '\u{20e3}']) || matches!(base as u32, 0x1f000..=0x1faff));
        let mut best = None;
        // Shape the complete cluster. cmap alone misses canonical composition, conjuncts,
        // variation sequences and fonts that only draw part of a ZWJ sequence.
        let order = primary
            .map(|p| p.0)
            .into_iter()
            .chain((0..self.fonts.len()).filter(|&i| primary.map(|p| p.0) != Some(i)));
        for i in order {
            let f = &self.fonts[i];
            let mut report = |state| {
                if let Some(log) = diagnostics.as_deref_mut() {
                    log[i] = state;
                }
            };
            if !s.chars().all(|c| nonprinting(c) || f.instance.allows(c)) {
                report(Coverage::OutOfRange);
                continue;
            }
            let Some(mut face) = rustybuzz::Face::from_slice(&f.data, f.face_index) else {
                report(Coverage::InvalidFace);
                continue;
            };
            if face.glyph_index(base).is_none() && s.chars().skip(1).all(nonprinting) {
                report(Coverage::MissingGlyph);
                continue;
            }
            f.apply_coordinates(&mut face, weight);
            let mut buf = rustybuzz::UnicodeBuffer::new();
            buf.push_str(s);
            buf.guess_segment_properties();
            let out = rustybuzz::shape(&face, &f.features(family), buf);
            let ids = out.glyph_infos();
            if ids.is_empty() || ids.iter().any(|g| g.glyph_id == 0) {
                report(Coverage::MissingGlyph);
                continue;
            }
            let color = f.color && ids.iter().any(|g| self.has_color_glyph(i, g.glyph_id));
            let variant = s.chars().find(|c| matches!(*c as u32, 0xe0100..=0xe01ef));
            let unsupported =
                variant.is_some_and(|v| face.glyph_variation_index(base, v).is_none());
            let many = emoji
                && out
                    .glyph_positions()
                    .iter()
                    .filter(|p| p.x_advance != 0)
                    .count()
                    > 1;
            report(if unsupported {
                Coverage::BaseOnly
            } else if many {
                Coverage::SeparateEmoji
            } else if color {
                Coverage::Color
            } else {
                Coverage::Outline
            });
            let score = (
                unsupported,
                many,
                if emoji { !color } else { text_form && color },
                !f.instance.preferred,
                primary.map(|p| p.0) != Some(i),
                f.family != family,
                f.weight.abs_diff(weight),
                i,
            );
            if best.as_ref().is_none_or(|(old, _)| score < *old) {
                best = Some((
                    score,
                    (i, f.is_variable_wght || f.weight.abs_diff(weight) <= 100),
                ));
            }
            if diagnostics.is_none()
                && !unsupported
                && !many
                && (!emoji || color)
                && (!text_form || !color)
                && primary.is_some_and(|p| p.0 == i)
            {
                break;
            }
        }
        best.map(|(_, v)| v)
    }

    pub(super) fn items<'a>(
        &self,
        text: &'a str,
        family: FontFamilyKind,
        weight: u16,
        base: Option<bool>,
    ) -> Vec<Item<'a>> {
        let mut items: Vec<Item<'a>> = Vec::new();
        for run in directional_runs(text, base) {
            let begin = items.len();
            let line = &text[run.start..run.end];
            let rtl = run.level % 2 == 1;
            let mut script = None;
            for (off, s) in line.grapheme_indices(true) {
                let start = run.start + off;
                let end = start + s.len();
                if s.chars().all(nonprinting) {
                    continue;
                }
                if let Some(real) = script_of(s) {
                    script = Some(real);
                }
                let mut face = self.cluster_face(s, family, weight);
                let replacement = face.is_none() && !s.chars().all(char::is_whitespace);
                let mut display = s;
                if replacement {
                    for candidate in ["\u{fffd}", "\u{25a1}"] {
                        if let Some(found) = self.cluster_face(candidate, family, weight) {
                            face = Some(found);
                            display = candidate;
                            break;
                        }
                    }
                }
                if items.len() > begin && !replacement {
                    let prev = items.last_mut().unwrap();
                    if !prev.replacement
                        && prev.end == start
                        && prev.face == face
                        && (prev.script.is_none() || prev.script == script)
                    {
                        prev.end = end;
                        prev.text = &text[prev.start..end];
                        prev.script = script;
                        continue;
                    }
                }
                items.push(Item {
                    start,
                    end,
                    text: display,
                    face,
                    rtl,
                    script,
                    replacement,
                });
            }
            if rtl {
                items[begin..].reverse();
            }
        }
        items
    }
}
impl FontSource {
    pub(super) fn apply_coordinates(&self, face: &mut rustybuzz::Face<'_>, weight: u16) {
        let coords: Vec<_> = self
            .coordinates(weight)
            .map(|(k, value)| rustybuzz::Variation {
                tag: rustybuzz::ttf_parser::Tag::from_bytes(k.as_bytes().try_into().unwrap()),
                value,
            })
            .collect();
        if !coords.is_empty() {
            face.set_variations(&coords)
        }
    }
    pub(super) fn features(&self, family: FontFamilyKind) -> Vec<rustybuzz::Feature> {
        let mut list = Vec::new();
        if !self.is_cjk_fallback && family == FontFamilyKind::Ui {
            for k in ["ss04", "tnum"] {
                if !self.instance.features.contains_key(k) {
                    list.push(rustybuzz::Feature::new(
                        rustybuzz::ttf_parser::Tag::from_bytes(k.as_bytes().try_into().unwrap()),
                        1,
                        ..,
                    ))
                }
            }
        }
        for (k, v) in &self.instance.features {
            list.push(rustybuzz::Feature::new(
                rustybuzz::ttf_parser::Tag::from_bytes(k.as_bytes().try_into().unwrap()),
                *v,
                ..,
            ))
        }
        list
    }
}

impl TextShapingEngine {
    /// Shape an end-elided label with the same font selection and kerning as a full run.
    /// The retained prefix always ends at an extended grapheme boundary.
    pub fn shape_ellipsized(
        &self,
        text: &str,
        px: f32,
        family: FontFamilyKind,
        weight: u16,
        width: f32,
    ) -> ShapedTextResult {
        let shape = |s: &str| self.shape_text_styled(s, px, family, weight);
        if width.is_nan() || width <= 0. {
            return shape("");
        }
        let full = shape(text);
        if full.total_advance_x <= width {
            return full;
        }
        let mut best = shape("…");
        if best.total_advance_x > width || best.missing_glyph_count != 0 {
            return shape("");
        }
        let starts: Vec<usize> = text.grapheme_indices(true).map(|(pos, _)| pos).collect();
        let (mut lo, mut hi) = (0, starts.len());
        while lo + 1 < hi {
            let mid = lo + (hi - lo) / 2;
            let candidate = shape(&format!("{}…", &text[..starts[mid]]));
            if candidate.total_advance_x <= width {
                lo = mid;
                best = candidate;
            } else {
                hi = mid;
            }
        }
        best
    }
}
