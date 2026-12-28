//! UAX #9 Bidirectional (BiDi) Run Resolution, Bracket Mirroring, Visual Caret Mapping,
//! Visual Navigation, and Disjoint Multi-Run Selection Rectangles for `rh_ui`.
//!
//! Pure safe Rust (`#![forbid(unsafe_code)]`) with zero new crate dependencies.

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

/// Simplified UAX #9 bidirectional character classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BidiClass {
    /// Strong Left-to-Right (Latin, CJK, Cyrillic, Greek, etc.)
    L,
    /// Strong Right-to-Left (Hebrew, Thaana, NKo)
    R,
    /// Arabic Letter (Strong Right-to-Left, converts following EN -> AN per W2)
    Al,
    /// European Number (`0..9`, Extended Arabic-Indic digits)
    En,
    /// Arabic-Indic Number (`٠..٩`)
    An,
    /// European Number Separator (`+`, `-`)
    Es,
    /// European Number Terminator (`#`, `$`, `%`, currency signs)
    Et,
    /// Common Number Separator (`,`, `.`, `:`, `/`)
    Cs,
    /// Non-Spacing Mark (combining diacritics, Arabic harakat, Hebrew niqqud)
    Nsm,
    /// Boundary Neutral (zero-width controls)
    Bn,
    /// Paragraph Separator (`\n`, `\r`)
    B,
    /// Segment Separator (`\t`)
    S,
    /// Whitespace (` `)
    Ws,
    /// Other Neutral (brackets, quotes, general punctuation)
    On,
}

/// Classifies a Unicode scalar value into its UAX #9 bidirectional class.
pub fn classify_bidi_char(ch: char) -> BidiClass {
    let u = ch as u32;
    match ch {
        '\n' | '\r' | '\u{0085}' | '\u{2029}' => return BidiClass::B,
        '\t' => return BidiClass::S,
        ' '
        | '\u{000C}'
        | '\u{1680}'
        | '\u{2000}'..='\u{200A}'
        | '\u{2028}'
        | '\u{205F}'
        | '\u{3000}' => {
            return BidiClass::Ws;
        }
        '0'..='9' => return BidiClass::En,
        '+' | '-' => return BidiClass::Es,
        '#' | '$' | '%' | '¥' | '￥' | '€' | '£' | '°' => return BidiClass::Et,
        ',' | '.' | ':' | '/' => return BidiClass::Cs,
        '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' => return BidiClass::Bn,
        '\u{200E}' => return BidiClass::L,
        '\u{200F}' | '\u{061C}' => return BidiClass::R,
        _ => {}
    }

    // Arabic & Syriac scripts (AL, AN, EN, NSM)
    if matches!(
        u,
        0x0600..=0x06FF
            | 0x0700..=0x074F // Syriac
            | 0x0750..=0x077F // Arabic Supplement
            | 0x08A0..=0x08FF // Arabic Extended-A
            | 0xFB50..=0xFDFF // Arabic Presentation Forms-A
            | 0xFE70..=0xFEFF // Arabic Presentation Forms-B
    ) {
        if matches!(u, 0x0660..=0x0669) {
            return BidiClass::An;
        }
        if matches!(u, 0x06F0..=0x06F9) {
            return BidiClass::En;
        }
        if u == 0x066A {
            return BidiClass::Et;
        }
        if matches!(u, 0x066B | 0x066C) {
            return BidiClass::An;
        }
        if matches!(
            u,
            0x0610..=0x061A
                | 0x064B..=0x065F
                | 0x0670
                | 0x06D6..=0x06DC
                | 0x06DF..=0x06E4
                | 0x06E7..=0x06E8
                | 0x06EA..=0x06ED
                | 0x0711
                | 0x0730..=0x074A
        ) {
            return BidiClass::Nsm;
        }
        return BidiClass::Al;
    }

    // Hebrew, Thaana, NKo, Samaritan, Mandaic (R / NSM)
    if matches!(
        u,
        0x0590..=0x05FF // Hebrew
            | 0x0780..=0x07BF // Thaana
            | 0x07C0..=0x07FF // NKo
            | 0x0800..=0x085F // Samaritan / Mandaic
            | 0xFB1D..=0xFB4F // Hebrew Presentation Forms
    ) {
        if matches!(
            u,
            0x0591..=0x05BD
                | 0x05BF
                | 0x05C1..=0x05C2
                | 0x05C4..=0x05C5
                | 0x05C7
                | 0x07A6..=0x07B0
        ) {
            return BidiClass::Nsm;
        }
        return BidiClass::R;
    }

    // General combining non-spacing marks
    if matches!(
        u,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
    ) {
        return BidiClass::Nsm;
    }

    // Paired brackets, punctuation, and symbols -> Other Neutral
    if ch.is_ascii_punctuation()
        || matches!(
            ch,
            '«' | '»'
                | '‹'
                | '›'
                | '·'
                | '•'
                | '—'
                | '–'
                | '…'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '（'
                | '）'
                | '［'
                | '］'
                | '｛'
                | '｝'
                | '《'
                | '》'
                | '〈'
                | '〉'
                | '「'
                | '」'
                | '『'
                | '』'
                | '【'
                | '】'
                | '，'
                | '。'
                | '、'
                | '：'
                | '；'
                | '！'
                | '？'
        )
    {
        return BidiClass::On;
    }

    BidiClass::L
}

/// Returns true if `text` contains any strong Right-to-Left script character (Arabic, Hebrew, Syriac, Thaana, ...).
#[inline]
pub fn has_rtl_chars(text: &str) -> bool {
    text.chars()
        .any(|ch| matches!(classify_bidi_char(ch), BidiClass::R | BidiClass::Al))
}

/// Mirrors paired brackets for visual display inside an RTL run (UAX #9 L4).
#[inline]
pub fn mirror_bracket(ch: char) -> char {
    match ch {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        '（' => '）',
        '）' => '（',
        '［' => '］',
        '］' => '［',
        '｛' => '｝',
        '｝' => '｛',
        '《' => '》',
        '》' => '《',
        '〈' => '〉',
        '〉' => '〈',
        '「' => '」',
        '」' => '「',
        '『' => '』',
        '』' => '『',
        '【' => '】',
        '】' => '【',
        other => other,
    }
}

/// Applies bracket mirroring across a string slice belonging to an RTL visual run.
pub fn mirror_rtl_run_text(text: &str) -> String {
    text.chars().map(mirror_bracket).collect()
}

/// A single visually ordered directional run on a single logical line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualRun {
    pub byte_start: usize,
    pub byte_end: usize,
    pub rtl: bool,
    pub level: u8,
}

/// Resolves a single logical line into visually ordered (left-to-right) [`VisualRun`] spans
/// following UAX #9 rules W1–W7, N0–N2, I1–I2, and L1–L2.
pub fn resolve_visual_runs(line: &str, base_rtl: bool) -> Vec<VisualRun> {
    rh_text::directional_runs(line, Some(base_rtl))
        .into_iter()
        .map(|run| VisualRun {
            byte_start: run.start,
            byte_end: run.end,
            rtl: run.level % 2 == 1,
            level: run.level,
        })
        .collect()
}

fn snap_to_char_boundary(s: &str, mut byte_idx: usize) -> usize {
    if byte_idx >= s.len() {
        return s.len();
    }
    while byte_idx > 0 && !s.is_char_boundary(byte_idx) {
        byte_idx -= 1;
    }
    byte_idx
}

/// Maps a logical UTF-8 byte offset within a single line to its exact visual X coordinate
/// (measured from the left visual origin `0.0` of the line).
pub fn logical_to_visual_x(
    line: &str,
    base_rtl: bool,
    logical_byte: usize,
    measure_range: impl Fn(usize, usize) -> f32,
) -> f32 {
    if line.is_empty() {
        return 0.0;
    }
    let pos = snap_to_char_boundary(line, logical_byte);
    let runs = resolve_visual_runs(line, base_rtl);
    if runs.is_empty() {
        return 0.0;
    }

    let mut run_spans: Vec<(VisualRun, f32, f32)> = Vec::with_capacity(runs.len());
    let mut x = 0.0f32;
    for r in runs {
        let w = measure_range(r.byte_start, r.byte_end).max(0.0);
        run_spans.push((r, x, x + w));
        x += w;
    }

    // 1. Exact interior hit inside a run
    for &(r, x0, x1) in &run_spans {
        if pos > r.byte_start && pos < r.byte_end {
            let delta = measure_range(r.byte_start, pos).max(0.0);
            return if r.rtl {
                (x1 - delta).max(x0)
            } else {
                (x0 + delta).min(x1)
            };
        }
    }

    // 2. Boundary hit: prefer the run whose direction matches paragraph direction (`base_rtl`),
    //    so caret affinity at run transitions stays anchored to the paragraph flow.
    let mut fallback: Option<f32> = None;
    for &(r, x0, x1) in &run_spans {
        if pos == r.byte_start || pos == r.byte_end {
            let coord = if pos == r.byte_start {
                if r.rtl { x1 } else { x0 }
            } else if r.rtl {
                x0
            } else {
                x1
            };
            if r.rtl == base_rtl {
                return coord;
            }
            if fallback.is_none() {
                fallback = Some(coord);
            }
        }
    }

    fallback.unwrap_or(if base_rtl { 0.0 } else { x })
}

/// Hit-tests a visual X coordinate (relative to line left origin `0.0`) back to the nearest
/// logical UTF-8 grapheme boundary on `line`.
pub fn visual_x_to_logical(
    line: &str,
    base_rtl: bool,
    target_x: f32,
    measure_range: impl Fn(usize, usize) -> f32,
) -> usize {
    if line.is_empty() {
        return 0;
    }
    let runs = resolve_visual_runs(line, base_rtl);
    if runs.is_empty() {
        return 0;
    }

    let mut run_spans: Vec<(VisualRun, f32, f32)> = Vec::with_capacity(runs.len());
    let mut x = 0.0f32;
    for r in runs {
        let w = measure_range(r.byte_start, r.byte_end).max(0.0);
        run_spans.push((r, x, x + w));
        x += w;
    }

    // Left of entire line -> leftmost visual edge
    if target_x <= 0.0 {
        let first = run_spans[0].0;
        return if first.rtl {
            first.byte_end
        } else {
            first.byte_start
        };
    }
    // Right of entire line -> rightmost visual edge
    if target_x >= x {
        let last = run_spans[run_spans.len() - 1].0;
        return if last.rtl {
            last.byte_start
        } else {
            last.byte_end
        };
    }

    // Locate the visual run containing `target_x`
    let (run, rx0, rx1) = run_spans
        .iter()
        .copied()
        .find(|&(_, x0, x1)| target_x >= x0 && target_x <= x1)
        .unwrap_or_else(|| *run_spans.last().unwrap());

    let slice = &line[run.byte_start..run.byte_end];
    if !run.rtl {
        let local_x = (target_x - rx0).max(0.0);
        let mut acc = 0.0f32;
        for (rel_pos, g) in slice.grapheme_indices(true) {
            let g_start = run.byte_start + rel_pos;
            let g_end = g_start + g.len();
            let adv = measure_range(g_start, g_end).max(0.0);
            if local_x < acc + adv * 0.5 {
                return g_start;
            }
            acc += adv;
        }
        run.byte_end
    } else {
        // Inside an RTL run, logical `byte_start` sits at `rx1` and progresses leftward toward `rx0`.
        let dist_from_right = (rx1 - target_x).max(0.0);
        let mut acc = 0.0f32;
        for (rel_pos, g) in slice.grapheme_indices(true) {
            let g_start = run.byte_start + rel_pos;
            let g_end = g_start + g.len();
            let adv = measure_range(g_start, g_end).max(0.0);
            if dist_from_right < acc + adv * 0.5 {
                return g_start;
            }
            acc += adv;
        }
        run.byte_end
    }
}

/// Builds the strictly left-to-right visual sequence of unique grapheme boundary byte offsets on `line`.
pub fn visual_caret_stops(line: &str, base_rtl: bool) -> Vec<usize> {
    if line.is_empty() {
        return vec![0];
    }
    let runs = resolve_visual_runs(line, base_rtl);
    // Collect `(byte_offset, preferred_priority)` across visual runs left-to-right.
    let mut raw: Vec<(usize, bool)> = Vec::new();
    for r in &runs {
        let slice = &line[r.byte_start..r.byte_end];
        let mut bounds: Vec<usize> = slice
            .grapheme_indices(true)
            .map(|(rel, _)| r.byte_start + rel)
            .collect();
        bounds.push(r.byte_end);
        if r.rtl {
            bounds.reverse();
        }
        let pref = r.rtl == base_rtl;
        for b in bounds {
            raw.push((b, pref));
        }
    }

    // Deduplicate boundary offsets shared by adjacent runs, preserving the occurrence whose run
    // direction matches `base_rtl` (matching `logical_to_visual_x` caret affinity!).
    let mut chosen_idx: std::collections::HashMap<usize, (usize, bool)> =
        std::collections::HashMap::new();
    for (idx, &(b, pref)) in raw.iter().enumerate() {
        match chosen_idx.get(&b) {
            None => {
                chosen_idx.insert(b, (idx, pref));
            }
            Some(&(_, prev_pref)) => {
                if !prev_pref && pref {
                    chosen_idx.insert(b, (idx, pref));
                }
            }
        }
    }

    let mut stops = Vec::with_capacity(chosen_idx.len());
    for (idx, &(b, _)) in raw.iter().enumerate() {
        if chosen_idx.get(&b).is_some_and(|&(best_i, _)| best_i == idx) {
            stops.push(b);
        }
    }
    stops
}

/// Steps the caret visually left (`delta_visual < 0`) or right (`delta_visual > 0`) on `line`.
/// Returns `Some(new_logical_byte)` or `None` if movement would cross past the line's visual edge.
pub fn move_caret_visual(
    line: &str,
    base_rtl: bool,
    logical_byte: usize,
    delta_visual: isize,
) -> Option<usize> {
    if delta_visual == 0 {
        return Some(snap_to_char_boundary(line, logical_byte));
    }
    let stops = visual_caret_stops(line, base_rtl);
    if stops.is_empty() {
        return None;
    }
    let pos = snap_to_char_boundary(line, logical_byte);
    let cur_idx = stops.iter().position(|&b| b == pos).unwrap_or_else(|| {
        // Find closest stop if `pos` wasn't on a grapheme boundary
        stops
            .iter()
            .enumerate()
            .min_by_key(|&(_, &b)| b.abs_diff(pos))
            .map(|(i, _)| i)
            .unwrap_or(0)
    });

    let target = cur_idx as isize + delta_visual;
    if target < 0 || target >= stops.len() as isize {
        return None;
    }
    Some(stops[target as usize])
}

/// Computes visual selection `[x0, x1]` spans for logical byte range `sel_start..sel_end` on `line`.
/// Produces contiguous or disjoint visual rectangles when a logical selection crosses an LTR/RTL boundary!
pub fn visual_selection_ranges(
    line: &str,
    base_rtl: bool,
    sel_start: usize,
    sel_end: usize,
    measure_range: impl Fn(usize, usize) -> f32,
) -> Vec<(f32, f32)> {
    let s_all = snap_to_char_boundary(line, sel_start.min(sel_end));
    let e_all = snap_to_char_boundary(line, sel_start.max(sel_end));
    if line.is_empty() || s_all >= e_all {
        return Vec::new();
    }

    let runs = resolve_visual_runs(line, base_rtl);
    let mut raw_ranges: Vec<(f32, f32)> = Vec::new();
    let mut x = 0.0f32;
    for r in runs {
        let w = measure_range(r.byte_start, r.byte_end).max(0.0);
        let x0 = x;
        let x1 = x + w;
        x = x1;

        let s = s_all.max(r.byte_start);
        let e = e_all.min(r.byte_end);
        if s < e {
            let (sx0, sx1) = if !r.rtl {
                (
                    x0 + measure_range(r.byte_start, s).max(0.0),
                    x0 + measure_range(r.byte_start, e).max(0.0),
                )
            } else {
                (
                    (x1 - measure_range(r.byte_start, e).max(0.0)).max(x0),
                    (x1 - measure_range(r.byte_start, s).max(0.0)).max(x0),
                )
            };
            if sx1 - sx0 > 0.1 {
                raw_ranges.push((sx0, sx1));
            }
        }
    }

    // Merge touching visual spans while keeping disjoint spans across BiDi boundaries distinct.
    let mut merged: Vec<(f32, f32)> = Vec::with_capacity(raw_ranges.len());
    for (a, b) in raw_ranges {
        if let Some(last) = merged.last_mut() {
            if (a - last.1).abs() <= 0.25 {
                last.1 = last.1.max(b);
                continue;
            }
        }
        merged.push((a, b));
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_width_measure(line: &str) -> impl Fn(usize, usize) -> f32 + '_ {
        move |a: usize, b: usize| {
            line[a..b]
                .chars()
                .map(|c| {
                    if classify_bidi_char(c) == BidiClass::Nsm {
                        0.0
                    } else {
                        10.0
                    }
                })
                .sum()
        }
    }

    #[test]
    fn bidi_visual_runs_mixed_arabic_english_digits_and_bracket_mirroring() {
        // RTL paragraph with embedded LTR word + digits: "مرحبا RHEngine 123 عالم"
        let rtl_line = "مرحبا RHEngine 123 عالم";
        let runs = resolve_visual_runs(rtl_line, true);
        let texts: Vec<(&str, bool)> = runs
            .iter()
            .map(|r| (&rtl_line[r.byte_start..r.byte_end], r.rtl))
            .collect();
        assert_eq!(
            texts,
            vec![(" عالم", true), ("RHEngine 123", false), ("مرحبا ", true),],
            "RTL paragraph must place first RTL word on visual right, embedded LTR+digits centered LTR, final RTL word on visual left"
        );

        // LTR paragraph with embedded RTL word + digits: "Hello مرحبا 2026"
        let ltr_line = "Hello مرحبا 2026";
        let ltr_runs = resolve_visual_runs(ltr_line, false);
        let ltr_texts: Vec<(&str, bool)> = ltr_runs
            .iter()
            .map(|r| (&ltr_line[r.byte_start..r.byte_end], r.rtl))
            .collect();
        assert_eq!(
            ltr_texts,
            vec![("Hello ", false), ("2026", false), ("مرحبا ", true),],
            "LTR paragraph with Arabic + number must coalesce same-level RTL run ('Hello ' | '2026' | 'مرحبا ')"
        );

        // Paired bracket mirroring inside RTL run
        assert_eq!(mirror_bracket('('), ')');
        assert_eq!(mirror_bracket(')'), '(');
        assert_eq!(mirror_bracket('['), ']');
        assert_eq!(mirror_bracket(']'), '[');
        assert_eq!(mirror_bracket('{'), '}');
        assert_eq!(mirror_bracket('}'), '{');
        assert_eq!(mirror_bracket('«'), '»');
        assert_eq!(mirror_rtl_run_text("(مرحبا) [1]"), ")مرحبا( ]1[");
    }

    #[test]
    fn bidi_caret_visual_navigation_and_disjoint_selection_rectangles() {
        let line = "مرحبا RHEngine 123 عالم";
        let m = fixed_width_measure(line);
        let total_w = m(0, line.len());

        // Logical 0 in RTL paragraph sits at visual right edge (`total_w`), logical end sits at `0.0`
        assert!((logical_to_visual_x(line, true, 0, &m) - total_w).abs() < 0.01);
        assert!(logical_to_visual_x(line, true, line.len(), &m).abs() < 0.01);

        // Stepping visually Left (-1) from logical 0 traverses the entire line with strictly decreasing X!
        let mut cur = 0usize;
        let mut xs = vec![logical_to_visual_x(line, true, cur, &m)];
        while let Some(next) = move_caret_visual(line, true, cur, -1) {
            let nx = logical_to_visual_x(line, true, next, &m);
            assert!(
                nx <= *xs.last().unwrap() + 0.01,
                "visual Left must move monotonically leftward: prev_x={} next_x={} (cur={cur} next={next})",
                xs.last().unwrap(),
                nx
            );
            xs.push(nx);
            cur = next;
        }
        assert_eq!(
            cur,
            line.len(),
            "stepping visual Left from start of RTL line must reach logical end"
        );
        assert!(xs.len() >= 15);

        // Stepping visually Right (+1) reverses back to logical 0!
        while let Some(next) = move_caret_visual(line, true, cur, 1) {
            cur = next;
        }
        assert_eq!(
            cur, 0,
            "stepping visual Right back from visual left edge must return to logical 0"
        );

        // Hit-test round-trip at far left and far right
        assert_eq!(visual_x_to_logical(line, true, 0.0, &m), line.len());
        assert_eq!(visual_x_to_logical(line, true, total_w + 5.0, &m), 0);

        // Disjoint visual selection rectangles across LTR/RTL run boundary!
        // In "Hello مرحبا 2026" (visual: "Hello " | "2026" | " " | "مرحبا"):
        // Logical selection "llo مرح" covers end of "Hello " (left) AND start of "مرحبا" (far right),
        // skipping "2026" in the middle -> MUST produce 2 disjoint selection rectangles!
        let mixed = "Hello مرحبا 2026";
        let mm = fixed_width_measure(mixed);
        let sel_start = 2; // "llo ..."
        let sel_end = "Hello مرح".len();
        let rects = visual_selection_ranges(mixed, false, sel_start, sel_end, mm);
        assert_eq!(
            rects.len(),
            2,
            "selection crossing LTR/RTL boundary in 'Hello مرحبا 2026' must emit 2 disjoint visual rects, got {rects:?}"
        );
        assert!(
            rects[0].1 < rects[1].0 - 20.0,
            "disjoint rects must leave gap over unselected '2026' in between: {rects:?}"
        );
    }
}
