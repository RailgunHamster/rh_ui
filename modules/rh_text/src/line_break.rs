//! Unicode Line-Breaking, East-Asian Kinsoku Shori (`禁则处理`), and Southeast-Asian
//! Syllable-Cluster-Safe Wrapping (`Thai`, `Lao`, `Khmer`, `Myanmar`).
//!
//! Uses `unicode-segmentation` extended grapheme clusters and `unicode-linebreak` UAX #14
//! line-break opportunities; consumed by `rh_ui` for both horizontal multi-line text wrapping
//! (`measure_rich_text_bounds_scaled` / `layout_rich_text_v2`) and vertical column wrapping
//! (`writing-mode: vertical-rl`).

use serde::{Deserialize, Serialize};
use unicode_linebreak::{BreakOpportunity, linebreaks};
use unicode_segmentation::UnicodeSegmentation;

/// A single wrapped line slice referencing UTF-8 byte offsets in the original input string.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LineWrapSpan {
    pub byte_start: usize,
    pub byte_end: usize,
    pub width: f32,
    pub hard_break_after: bool,
}

/// East-Asian Kinsoku Shori (`行頭禁則`): characters forbidden at the start (column 0) of a wrapped line.
#[inline]
pub fn is_kinsoku_no_start(ch: char) -> bool {
    matches!(
        ch,
        // CJK / Japanese closing & sentence punctuation
        '。' | '、' | '，' | '．' | '！' | '？' | '：' | '；'
        | '）' | '》' | '」' | '』' | '】' | '〉' | '〕' | '〗' | '〙' | '〛'
        | 'ー' | '・' | '…' | '—' | '～'
        // Small Hiragana & Katakana (sokuon / yoon)
        | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ヵ' | 'ヶ'
        | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ'
        // ASCII closing / sentence punctuation
        | '.' | ',' | '!' | '?' | ';' | ':' | ')' | ']' | '}'
        // Vertical presentation closing forms
        | '﹂' | '﹄' | '︶' | '︼' | '︾' | '﹀' | '︺' | '︱' | '︙'
    )
}

/// East-Asian Kinsoku Shori (`行末禁則`): characters forbidden at the end of a wrapped line.
#[inline]
pub fn is_kinsoku_no_end(ch: char) -> bool {
    matches!(
        ch,
        '（' | '《' | '「' | '『' | '【' | '〈' | '〔' | '〖' | '〘' | '〚'
        | '¥' | '￥'
        | '(' | '[' | '{' | '"'
        // Vertical presentation opening forms
        | '﹁' | '﹃' | '︵' | '︻' | '︽' | '︿' | '︹'
    )
}

/// Returns true if `ch` belongs to an unspaced Southeast-Asian script (`Thai`, `Lao`, `Khmer`, `Myanmar`).
#[inline]
pub fn is_sea_script(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0E00..=0x0E7F // Thai
        | 0x0E80..=0x0EFF // Lao
        | 0x1780..=0x17FF // Khmer
        | 0x1000..=0x109F // Myanmar
    )
}

#[inline]
fn is_thai_leading_vowel(ch: char) -> bool {
    matches!(ch as u32, 0x0E40..=0x0E44)
}

#[inline]
fn is_thai_consonant(ch: char) -> bool {
    matches!(ch as u32, 0x0E01..=0x0E2E)
}

#[cfg(test)]
#[inline]
fn is_thai_trailing_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0E31 | 0x0E33 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E
    )
}

#[inline]
fn is_lao_leading_vowel(ch: char) -> bool {
    matches!(ch as u32, 0x0EC0..=0x0EC4)
}

#[inline]
fn is_lao_consonant(ch: char) -> bool {
    matches!(ch as u32, 0x0E81..=0x0EAE)
}

#[cfg(test)]
#[inline]
fn is_lao_trailing_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0EB1 | 0x0EB3 | 0x0EB4..=0x0EBC | 0x0EC8..=0x0ECD
    )
}

#[inline]
fn is_khmer_consonant(ch: char) -> bool {
    matches!(ch as u32, 0x1780..=0x17A2)
}

#[cfg(test)]
#[inline]
fn is_khmer_trailing_mark(ch: char) -> bool {
    matches!(ch as u32, 0x17B6..=0x17D1 | 0x17D3 | 0x17DD)
}

#[inline]
fn is_myanmar_consonant(ch: char) -> bool {
    matches!(ch as u32, 0x1000..=0x102A)
}

#[inline]
fn is_myanmar_trailing_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x102B..=0x1038
        | 0x103A..=0x103E
        | 0x1056..=0x1059
        | 0x105E..=0x1060
        | 0x1062..=0x1064
        | 0x1067..=0x106D
        | 0x1071..=0x1074
        | 0x1082..=0x108D
        | 0x108F
        | 0x109A..=0x109D
    )
}

/// General Unicode combining marks (`Mn`/`Mc`), variation selectors, emoji modifiers, and Indic/Arabic marks.
#[cfg(test)]
#[inline]
fn is_combining_or_extend(ch: char) -> bool {
    let u = ch as u32;
    is_thai_trailing_mark(ch)
        || is_lao_trailing_mark(ch)
        || is_khmer_trailing_mark(ch)
        || is_myanmar_trailing_mark(ch)
        || matches!(
            u,
            0x0300..=0x036F // Combining Diacritical Marks
            | 0x0483..=0x0489 // Cyrillic combining marks
            | 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7 // Hebrew marks
            | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7..=0x06E8 | 0x06EA..=0x06ED // Arabic marks
            | 0x0900..=0x0903 | 0x093A..=0x094F | 0x0951..=0x0957 | 0x0962..=0x0963 // Devanagari marks
            | 0x1AB0..=0x1AFF // Combining Diacritical Marks Extended
            | 0x1DC0..=0x1DFF // Combining Diacritical Marks Supplement
            | 0x20D0..=0x20FF // Combining Diacritical Marks for Symbols
            | 0x3099..=0x309A // Combining Katakana-Hiragana Voiced Sound Marks
            | 0xFE00..=0xFE0F // Variation Selectors
            | 0xFE20..=0xFE2F // Combining Half Marks
            | 0x1F3FB..=0x1F3FF // Emoji Skin Tone Modifiers
            | 0xE0100..=0xE01EF // Variation Selectors Supplement
        )
}

#[cfg(test)]
#[inline]
fn is_east_asian_breakable(ch: char) -> bool {
    let u = ch as u32;
    matches!(
        u,
        0x2E80..=0x2FFF // CJK Radicals / Kangxi
        | 0x3000..=0x303F // CJK Symbols & Punctuation
        | 0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0x3100..=0x312F // Bopomofo
        | 0x3130..=0x318F // Hangul Compatibility Jamo
        | 0x31F0..=0x31FF // Katakana Phonetic Extensions
        | 0x3200..=0x33FF // Enclosed CJK / Compatibility
        | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0xFE10..=0xFE1F // Vertical Forms
        | 0xFE30..=0xFE4F // CJK Compatibility Forms
        | 0xFF01..=0xFF60 // Fullwidth Forms
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1FAFF // Emoji
        | 0x20000..=0x3FFFF // CJK Extensions B..H
    )
}

#[inline]
fn is_breakable_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\u{3000}')
}

/// Segments `text` into indivisible extended grapheme / Southeast-Asian orthographic clusters
/// as `(byte_start, byte_end)`.
///
/// Extended grapheme boundaries come from `unicode-segmentation` (covering combining marks,
/// variation selectors, ZWJ emoji sequences, flags, and Indic conjuncts). SEA leading vowels,
/// Khmer coeng, and Myanmar virama are additionally glued to their following consonant so
/// emergency wrapping never splits those orthographic units.
pub fn segment_clusters(text: &str) -> Vec<(usize, usize)> {
    let mut clusters: Vec<(usize, usize)> = Vec::new();

    for (start, grapheme) in text.grapheme_indices(true) {
        let end = start + grapheme.len();
        if let Some(last) = clusters.last_mut() {
            let prev_last = text[last.0..last.1].chars().next_back();
            let next_first = grapheme.chars().next();
            let glue = match (prev_last, next_first) {
                (Some(prev), Some(next)) => {
                    (is_thai_leading_vowel(prev) && is_thai_consonant(next))
                        || (is_lao_leading_vowel(prev) && is_lao_consonant(next))
                        || (prev == '\u{17D2}' && is_khmer_consonant(next))
                        || (prev == '\u{1039}' && is_myanmar_consonant(next))
                        || (is_myanmar_trailing_mark(next) && matches!(prev as u32, 0x1000..=0x109f))
                        // Fallback for engines/data without GB9c Indic conjunct handling.
                        || (prev == '\u{094D}' && matches!(next as u32, 0x0915..=0x0939))
                }
                _ => false,
            };
            if glue {
                last.1 = end;
                continue;
            }
        }
        clusters.push((start, end));
    }

    clusters
}

#[inline]
fn is_hard_break_char(ch: char) -> bool {
    matches!(
        ch,
        '\r' | '\n' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// Returns the byte start of a mandatory hard-break separator ending at `break_end`, if any.
fn hard_break_start(text: &str, break_end: usize) -> Option<usize> {
    if break_end == 0 || break_end > text.len() || !text.is_char_boundary(break_end) {
        return None;
    }
    let bytes = text.as_bytes();
    if break_end >= 2 && bytes[break_end - 2] == b'\r' && bytes[break_end - 1] == b'\n' {
        return Some(break_end - 2);
    }
    let ch = text[..break_end].chars().next_back()?;
    if is_hard_break_char(ch) {
        Some(break_end - ch.len_utf8())
    } else {
        None
    }
}

/// Collects UAX #14 break opportunities as `(byte_offset, mandatory)` pairs.
pub fn unicode_breaks(text: &str) -> Vec<(usize, bool)> {
    let bytes = text.as_bytes();
    let mut raw: Vec<(usize, bool)> = Vec::new();

    for (mut offset, opportunity) in linebreaks(text) {
        if offset > text.len() {
            continue;
        }
        // UAX #14's CR x LF rule should already report the break after LF.
        // Normalize defensively so CRLF always remains one two-byte separator.
        if offset > 0
            && offset < bytes.len()
            && bytes[offset - 1] == b'\r'
            && bytes[offset] == b'\n'
        {
            offset += 1;
        }
        let mandatory = matches!(opportunity, BreakOpportunity::Mandatory)
            || hard_break_start(text, offset).is_some();
        raw.push((offset, mandatory));
    }

    contextual_breaks(text, &mut raw);
    raw.sort_by_key(|&(offset, _)| offset);
    let mut out: Vec<(usize, bool)> = Vec::with_capacity(raw.len());
    for (offset, mandatory) in raw {
        if let Some(last) = out.last_mut() {
            if last.0 == offset {
                last.1 |= mandatory;
                continue;
            }
        }
        out.push((offset, mandatory));
    }
    out
}

// Unicode 15.0.0, UAX #14 LB30. Intersection of LineBreak OP/CP with
// EastAsianWidth F, W, H. These punctuation marks can break next to Latin text.
fn east_asian_bracket(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2329
            | 0x3008
            | 0x300a
            | 0x300c
            | 0x300e
            | 0x3010
            | 0x3014
            | 0x3016
            | 0x3018
            | 0x301a
            | 0x301d
            | 0xfe17
            | 0xfe35
            | 0xfe37
            | 0xfe39
            | 0xfe3b
            | 0xfe3d
            | 0xfe3f
            | 0xfe41
            | 0xfe43
            | 0xfe47
            | 0xfe59
            | 0xfe5b
            | 0xfe5d
            | 0xff08
            | 0xff3b
            | 0xff5b
            | 0xff5f
            | 0xff62
    )
}

// Unicode 15.0.0 emoji-data Extended_Pictographic intersected with
// DerivedGeneralCategory Cn. LB30b keeps a future pictograph with its modifier.
fn reserved_pictograph(ch: char) -> bool {
    matches!(ch as u32, 0x1f02c..=0x1f02f | 0x1f094..=0x1f09f | 0x1f0af..=0x1f0b0 | 0x1f0c0 | 0x1f0d0 | 0x1f0f6..=0x1f0ff | 0x1f1ae..=0x1f1e5 | 0x1f203..=0x1f20f | 0x1f23c..=0x1f23f | 0x1f249..=0x1f24f | 0x1f252..=0x1f25f | 0x1f266..=0x1f2ff | 0x1f6d8..=0x1f6db | 0x1f6ed..=0x1f6ef | 0x1f6fd..=0x1f6ff | 0x1f777..=0x1f77a | 0x1f7da..=0x1f7df | 0x1f7ec..=0x1f7ef | 0x1f7f1..=0x1f7ff | 0x1f80c..=0x1f80f | 0x1f848..=0x1f84f | 0x1f85a..=0x1f85f | 0x1f888..=0x1f88f | 0x1f8ae..=0x1f8af | 0x1f8b2..=0x1f8ff | 0x1fa54..=0x1fa5f | 0x1fa6e..=0x1fa6f | 0x1fa7d..=0x1fa7f | 0x1fa89..=0x1fa8f | 0x1fabe | 0x1fac6..=0x1facd | 0x1fadc..=0x1fadf | 0x1fae9..=0x1faef | 0x1faf9..=0x1faff | 0x1fc00..=0x1fffd)
}

// The pair table cannot see a numeric expression or East_Asian_Width.
// Apply UAX #14 Example 7 numeric tailoring and the LB30/LB30b exceptions.
// Use LB9/LB10 effective classes while retaining the original UTF-8 offsets.
fn contextual_breaks(text: &str, breaks: &mut Vec<(usize, bool)>) {
    use unicode_linebreak::{BreakClass::*, break_property};
    let mut previous = Mandatory;
    let mut base = '\0';
    let mut number = false;
    let mut closed_number = false;
    let mut joiner = false;
    let mut blocked = Vec::new();
    for (offset, ch) in text.char_indices() {
        let mut class = break_property(ch as u32);
        let zwj = class == ZeroWidthJoiner;
        if matches!(class, CombiningMark | ZeroWidthJoiner) {
            if !matches!(
                previous,
                Mandatory | CarriageReturn | LineFeed | NextLine | Space | ZeroWidthSpace
            ) {
                joiner = zwj;
                continue;
            }
            class = Alphabetic;
        }
        if matches!(class, Ambiguous | Unknown | ComplexContext | Surrogate) {
            class = Alphabetic;
        }
        if !joiner {
            let allow = match (previous, class) {
                (Alphabetic | HebrewLetter | Numeric, OpenPunctuation) => east_asian_bracket(ch),
                (InfixSeparator | Symbol, Numeric) => !number,
                (ClosePunctuation | CloseParenthesis, Prefix | Postfix) => !closed_number,
                (Prefix | Postfix, OpenPunctuation) => {
                    text[offset + ch.len_utf8()..]
                        .chars()
                        .map(|c| break_property(c as u32))
                        .find(|c| !matches!(c, CombiningMark | ZeroWidthJoiner))
                        != Some(Numeric)
                }
                _ => false,
            };
            if allow {
                breaks.push((offset, false));
            }
            if (class == EmojiModifier && reserved_pictograph(base))
                || (number && matches!(class, Prefix | Postfix))
            {
                blocked.push(offset);
            }
        }
        closed_number = number && matches!(class, ClosePunctuation | CloseParenthesis);
        number = class == Numeric || (number && matches!(class, InfixSeparator | Symbol));
        previous = class;
        base = ch;
        joiner = zwj;
    }
    if !blocked.is_empty() {
        breaks.retain(|(i, hard)| *hard || blocked.binary_search(i).is_err());
    }
}

/// Byte ranges `(separator_start, separator_end)` of mandatory hard breaks.
fn forced_break_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (offset, mandatory) in unicode_breaks(text) {
        if mandatory {
            if let Some(start) = hard_break_start(text, offset) {
                ranges.push((start, offset));
            }
        }
    }
    ranges.sort_unstable();
    ranges.dedup();
    ranges
}

/// Returns sorted legal UTF-8 byte offsets where a line break is permitted in `text`,
/// obeying East-Asian Kinsoku Shori (`no_start` / `no_end`), Southeast-Asian syllable cluster
/// integrity, and UAX #14 hard/soft break rules.
pub fn find_break_opportunities(text: &str) -> Vec<usize> {
    if text.is_empty() {
        return Vec::new();
    }
    let clusters = segment_clusters(text);
    find_break_opportunities_with_clusters(text, &clusters)
}

fn find_break_opportunities_with_clusters(text: &str, clusters: &[(usize, usize)]) -> Vec<usize> {
    if text.is_empty() {
        return Vec::new();
    }

    let cluster_starts: Vec<usize> = clusters.iter().map(|&(start, _)| start).collect();
    let boundary_index = |offset: usize| -> Option<usize> {
        if offset == 0 || offset >= text.len() {
            return None;
        }
        cluster_starts.binary_search(&offset).ok()
    };
    let mut opps = Vec::with_capacity(clusters.len() + 1);

    for (offset, mandatory) in unicode_breaks(text) {
        if mandatory {
            if offset == text.len()
                || hard_break_start(text, offset).is_some()
                || (offset > 0 && offset < text.len() && boundary_index(offset).is_some())
            {
                opps.push(offset);
            }
            continue;
        }

        let idx = match boundary_index(offset) {
            Some(idx) => idx,
            None => continue,
        };
        let (p_start, p_end) = clusters[idx - 1];
        let (n_start, n_end) = clusters[idx];
        let prev_last = text[p_start..p_end].chars().next_back().unwrap_or(' ');
        let next_first = text[n_start..n_end].chars().next().unwrap_or(' ');
        if is_hard_break_char(next_first)
            || is_kinsoku_no_start(next_first)
            || is_kinsoku_no_end(prev_last)
        {
            continue;
        }
        opps.push(offset);
    }

    // UAX #14 has no dictionary-based word breaking for unspaced SEA scripts.
    // Preserve orthographic-cluster boundaries as legal opportunities, still filtered by Kinsoku.
    for i in 1..clusters.len() {
        let (p_start, p_end) = clusters[i - 1];
        let (n_start, n_end) = clusters[i];
        let prev_first = text[p_start..p_end].chars().next().unwrap_or(' ');
        let prev_last = text[p_start..p_end]
            .chars()
            .next_back()
            .unwrap_or(prev_first);
        let next_first = text[n_start..n_end].chars().next().unwrap_or(' ');
        if is_hard_break_char(next_first)
            || is_breakable_space(next_first)
            || is_kinsoku_no_start(next_first)
            || is_kinsoku_no_end(prev_last)
        {
            continue;
        }
        if is_sea_script(prev_first) || is_sea_script(next_first) {
            opps.push(n_start);
        }
    }

    opps.sort_unstable();
    opps.dedup();
    if opps.last().copied() != Some(text.len()) {
        opps.push(text.len());
    }
    opps
}

#[inline]
fn trim_trailing_ascii_spaces(s: &str) -> &str {
    s.trim_end_matches(' ')
}

/// Wraps `text` to `max_width` using `measure`, strictly enforcing East-Asian Kinsoku Shori,
/// Southeast-Asian syllable cluster integrity, whole-word Latin wrapping, grapheme-safe emergency
/// breaking for overlong words, and UAX #14 mandatory hard line breaks (including CRLF / U+2029).
pub fn wrap_lines_kinsoku(
    text: &str,
    max_width: f32,
    measure: impl Fn(&str) -> f32,
) -> Vec<LineWrapSpan> {
    wrap_lines_kinsoku_with_first_width(text, max_width, max_width, measure)
}

/// Same as [`wrap_lines_kinsoku`], allowing a distinct available width on the very first wrapped
/// line (useful when continuing inline rich-text spans after an existing horizontal pen offset).
pub fn wrap_lines_kinsoku_with_first_width(
    text: &str,
    first_max_width: f32,
    subsequent_max_width: f32,
    measure: impl Fn(&str) -> f32,
) -> Vec<LineWrapSpan> {
    if text.is_empty() {
        return vec![LineWrapSpan {
            byte_start: 0,
            byte_end: 0,
            width: 0.0,
            hard_break_after: false,
        }];
    }

    let first_limit = first_max_width.max(1.0);
    let next_limit = subsequent_max_width.max(1.0);
    let mut out = Vec::new();
    let mut para_start = 0usize;
    let mut is_first_global_line = true;

    let forced = forced_break_ranges(text);
    let mut forced_idx = 0usize;

    loop {
        let (para_end, has_newline_after, next_para_start) = if forced_idx < forced.len() {
            let (sep_start, sep_end) = forced[forced_idx];
            (sep_start, true, sep_end)
        } else {
            (text.len(), false, text.len())
        };
        debug_assert!(para_end >= para_start);

        let para = &text[para_start..para_end];
        if para.is_empty() {
            out.push(LineWrapSpan {
                byte_start: para_start,
                byte_end: para_start,
                width: 0.0,
                hard_break_after: has_newline_after,
            });
            is_first_global_line = false;
        } else {
            let clusters = segment_clusters(para);
            let opps = find_break_opportunities_with_clusters(para, &clusters);
            let mut cur = 0usize;

            while cur < para.len() {
                // Skip leading standalone ASCII-space clusters after a soft wrap.
                if cur > 0 {
                    loop {
                        let ci = clusters.partition_point(|&(start, _)| start < cur);
                        if ci >= clusters.len() || clusters[ci].0 != cur {
                            break;
                        }
                        let (start, end) = clusters[ci];
                        if &para[start..end] == " " {
                            cur = end;
                        } else {
                            break;
                        }
                    }
                    if cur >= para.len() {
                        break;
                    }
                }

                let limit = if is_first_global_line {
                    first_limit
                } else {
                    next_limit
                };
                if !limit.is_finite() {
                    let w = measure(para[cur..].as_ref());
                    out.push(LineWrapSpan {
                        byte_start: para_start + cur,
                        byte_end: para_end,
                        width: w,
                        hard_break_after: has_newline_after,
                    });
                    is_first_global_line = false;
                    break;
                }

                // Fast path: if the entire remaining paragraph fits, emit it directly.
                let rem = &para[cur..];
                let rem_w = measure(rem);
                if rem_w <= limit + 0.01 {
                    out.push(LineWrapSpan {
                        byte_start: para_start + cur,
                        byte_end: para_end,
                        width: rem_w,
                        hard_break_after: has_newline_after,
                    });
                    is_first_global_line = false;
                    break;
                }

                // Find the furthest legal break opportunity `opp > cur` that fits in `limit`.
                let mut best_fit: Option<(usize, f32)> = None;
                let mut first_opp: Option<usize> = None;
                for &opp in &opps {
                    if opp <= cur {
                        continue;
                    }
                    if first_opp.is_none() {
                        first_opp = Some(opp);
                    }
                    let slice = &para[cur..opp];
                    let trimmed = if opp < para.len() {
                        trim_trailing_ascii_spaces(slice)
                    } else {
                        slice
                    };
                    let w = measure(trimmed);
                    if w <= limit + 0.01 {
                        best_fit = Some((opp, w));
                    } else {
                        break;
                    }
                }

                if let Some((opp, w)) = best_fit {
                    let vis_end = if opp < para.len() {
                        cur + trim_trailing_ascii_spaces(&para[cur..opp]).len()
                    } else {
                        opp
                    };
                    let hard = has_newline_after && opp >= para.len();
                    out.push(LineWrapSpan {
                        byte_start: para_start + cur,
                        byte_end: para_start + vis_end,
                        width: w,
                        hard_break_after: hard,
                    });
                    cur = opp;
                    is_first_global_line = false;
                    continue;
                }

                // No legal break opportunity fit inside `limit`.
                // Decide whether to hang kinsoku punctuation or perform a grapheme-cluster-safe
                // emergency split of an overlong unbreakable word.
                let target_end = first_opp.unwrap_or(para.len());
                let first_c_idx = clusters.partition_point(|&(s, _)| s < cur);
                let end_c_idx = clusters.partition_point(|&(s, _)| s < target_end);
                let unit_clusters = end_c_idx.saturating_sub(first_c_idx);

                let chosen_end = if unit_clusters <= 1 {
                    target_end
                } else {
                    // Check if this unbreakable unit is just a short Kinsoku sequence
                    // (e.g. single char + hanging `。` or opening `（` + single char) in a tiny box.
                    let second_ch = para[clusters[first_c_idx + 1].0..]
                        .chars()
                        .next()
                        .unwrap_or(' ');
                    let first_ch = para[clusters[first_c_idx].0..]
                        .chars()
                        .next()
                        .unwrap_or(' ');
                    if unit_clusters == 2
                        && (is_kinsoku_no_start(second_ch) || is_kinsoku_no_end(first_ch))
                    {
                        // Hang punctuation / keep opening bracket paired rather than violating Kinsoku!
                        target_end
                    } else {
                        // Emergency cluster-safe split for an overlong word (e.g. long URL/identifier).
                        let mut fit_c = first_c_idx + 1;
                        for ci in (first_c_idx + 1)..=end_c_idx {
                            let c_end = clusters[ci - 1].1;
                            if measure(&para[cur..c_end]) <= limit + 0.01 {
                                fit_c = ci;
                            } else {
                                break;
                            }
                        }
                        // Prefer a legal break before the overflow. If none fits, hang
                        // punctuation beyond the margin. Both searches are bounded.
                        let allowed = |ci: usize| {
                            let prev = para[clusters[ci - 1].0..clusters[ci - 1].1]
                                .chars()
                                .next_back()
                                .unwrap();
                            !is_kinsoku_no_end(prev)
                                && (ci == end_c_idx
                                    || !is_kinsoku_no_start(
                                        para[clusters[ci].0..].chars().next().unwrap(),
                                    ))
                        };
                        fit_c = ((first_c_idx + 1)..=fit_c)
                            .rev()
                            .find(|&ci| allowed(ci))
                            .or_else(|| ((fit_c + 1)..=end_c_idx).find(|&ci| allowed(ci)))
                            .unwrap_or(end_c_idx);
                        clusters[fit_c - 1].1
                    }
                };

                let vis_end = if chosen_end < para.len() {
                    cur + trim_trailing_ascii_spaces(&para[cur..chosen_end]).len()
                } else {
                    chosen_end
                };
                let w = measure(&para[cur..vis_end]);
                let hard = has_newline_after && chosen_end >= para.len();
                out.push(LineWrapSpan {
                    byte_start: para_start + cur,
                    byte_end: para_start + vis_end,
                    width: w,
                    hard_break_after: hard,
                });
                cur = chosen_end;
                is_first_global_line = false;
            }
        }

        if !has_newline_after {
            break;
        }
        para_start = next_para_start;
        forced_idx += 1;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono_measure(s: &str) -> f32 {
        s.chars()
            .map(|c| {
                if is_combining_or_extend(c) {
                    0.0
                } else if is_east_asian_breakable(c) {
                    10.0
                } else {
                    6.0
                }
            })
            .sum()
    }

    #[test]
    fn kinsoku_no_start_and_no_end_enforced() {
        // 4 CJK chars = 40px. Line 5th char is '。' (no_start) -> must pull '四' down so line 2 is "四。五六"!
        let text = "一二三四。五六";
        let spans = wrap_lines_kinsoku(text, 40.0, mono_measure);
        let lines: Vec<&str> = spans
            .iter()
            .map(|s| &text[s.byte_start..s.byte_end])
            .collect();
        assert_eq!(lines, vec!["一二三", "四。五六"]);
        for line in &lines {
            if let Some(first) = line.chars().next() {
                assert!(
                    !is_kinsoku_no_start(first),
                    "line started with kinsoku no_start: {line:?}"
                );
            }
            if let Some(last) = line.chars().next_back() {
                assert!(
                    !is_kinsoku_no_end(last),
                    "line ended with kinsoku no_end: {line:?}"
                );
            }
        }

        // Opening bracket '「' at column 4 must not be orphaned at end of line 1!
        let bracket_text = "一二三「星核」五";
        let b_spans = wrap_lines_kinsoku(bracket_text, 40.0, mono_measure);
        let b_lines: Vec<&str> = b_spans
            .iter()
            .map(|s| &bracket_text[s.byte_start..s.byte_end])
            .collect();
        assert_eq!(b_lines, vec!["一二三", "「星核」", "五"]);
        for line in &b_lines {
            assert!(!is_kinsoku_no_end(line.chars().next_back().unwrap()));
            assert!(!is_kinsoku_no_start(line.chars().next().unwrap()));
        }

        // Small Japanese kana 'っ' / 'ー' must not start a wrapped line!
        let jp = "テストっー完了";
        let jp_spans = wrap_lines_kinsoku(jp, 30.0, mono_measure);
        let jp_lines: Vec<&str> = jp_spans
            .iter()
            .map(|s| &jp[s.byte_start..s.byte_end])
            .collect();
        for line in &jp_lines {
            let first = line.chars().next().unwrap();
            assert!(
                !is_kinsoku_no_start(first),
                "Japanese line started with forbidden char {first:?} in {jp_lines:?}"
            );
        }
    }

    #[test]
    fn southeast_asian_thai_lao_khmer_myanmar_clusters_never_split() {
        // Thai: "เมืองไทยนี้ดี" -> leading vowels เ/ไ and combining vowels/tones ื/ี/้ must stay glued to consonants!
        let thai = "เมืองไทยนี้ดี";
        let opps = find_break_opportunities(thai);
        for &pos in &opps {
            if pos < thai.len() {
                let next_ch = thai[pos..].chars().next().unwrap();
                assert!(
                    !is_thai_trailing_mark(next_ch),
                    "break split Thai combining mark {next_ch:?} at byte {pos}"
                );
            }
            if pos > 0 {
                let prev_ch = thai[..pos].chars().next_back().unwrap();
                assert!(
                    !is_thai_leading_vowel(prev_ch),
                    "break split Thai leading vowel {prev_ch:?} from following consonant at byte {pos}"
                );
            }
        }
        let thai_spans = wrap_lines_kinsoku(thai, 18.0, mono_measure);
        assert!(thai_spans.len() >= 2);
        for sp in &thai_spans {
            let line = &thai[sp.byte_start..sp.byte_end];
            assert!(!is_thai_trailing_mark(line.chars().next().unwrap()));
            assert!(!is_thai_leading_vowel(line.chars().next_back().unwrap()));
        }

        // Khmer with coeng U+17D2: "ស្ត្រីខ្មែរ" — coeng must stay glued to subscript consonant!
        let khmer = "ស្ត្រីខ្មែរ";
        let k_opps = find_break_opportunities(khmer);
        for &pos in &k_opps {
            if pos > 0 {
                assert_ne!(khmer[..pos].chars().next_back().unwrap(), '\u{17D2}');
            }
            if pos < khmer.len() {
                assert!(!is_khmer_trailing_mark(
                    khmer[pos..].chars().next().unwrap()
                ));
            }
        }

        // Myanmar with virama U+1039: "မင်္ဂလာပါ"
        let myanmar = "မင်္ဂလာပါ";
        let m_opps = find_break_opportunities(myanmar);
        for &pos in &m_opps {
            if pos > 0 {
                assert_ne!(myanmar[..pos].chars().next_back().unwrap(), '\u{1039}');
            }
            if pos < myanmar.len() {
                assert!(!is_myanmar_trailing_mark(
                    myanmar[pos..].chars().next().unwrap()
                ));
            }
        }

        // Lao with leading vowel U+0EC0 + combining tone U+0EC8: "ເມືອງລາວ"
        let lao = "ເມືອງລາວ";
        let l_opps = find_break_opportunities(lao);
        for &pos in &l_opps {
            if pos > 0 {
                assert!(!is_lao_leading_vowel(
                    lao[..pos].chars().next_back().unwrap()
                ));
            }
            if pos < lao.len() {
                assert!(!is_lao_trailing_mark(lao[pos..].chars().next().unwrap()));
            }
        }
    }

    #[test]
    fn latin_words_hyphens_emergency_breaks_and_hard_newlines() {
        let text = "Hello world\n\nauto-layout Supercalifragilistic";
        let spans = wrap_lines_kinsoku(text, 66.0, mono_measure);
        let lines: Vec<&str> = spans
            .iter()
            .map(|s| &text[s.byte_start..s.byte_end])
            .collect();
        assert_eq!(lines[0], "Hello world");
        assert!(spans[0].hard_break_after);
        assert_eq!(lines[1], "");
        assert!(spans[1].hard_break_after);
        assert_eq!(lines[2], "auto-layout");
        assert!(!spans[2].hard_break_after);
        // "Supercalifragilistic" (20 * 6 = 120px) exceeds 66px -> emergency cluster-safe split!
        assert!(lines.len() >= 5);
        assert_eq!(lines[3..].concat(), "Supercalifragilistic");
    }

    #[test]
    fn extended_graphemes_zwj_flags_and_indic_never_split() {
        let text = "👨‍👩‍👧‍👦🇨🇳क्षि";
        let clusters = segment_clusters(text);
        let parts: Vec<&str> = clusters
            .iter()
            .map(|&(start, end)| &text[start..end])
            .collect();
        assert_eq!(parts, vec!["👨‍👩‍👧‍👦", "🇨🇳", "क्षि"]);
        assert_eq!(parts.concat(), text);

        let cluster_starts: Vec<usize> = clusters.iter().map(|&(start, _)| start).collect();
        for pos in find_break_opportunities(text) {
            if pos > 0 && pos < text.len() {
                assert!(
                    cluster_starts.binary_search(&pos).is_ok(),
                    "break at byte {pos} split a grapheme cluster in {text:?}"
                );
            }
        }

        let measure = |s: &str| s.chars().count() as f32 * 10.0;
        let spans = wrap_lines_kinsoku(text, 10.0, measure);
        let lines: Vec<&str> = spans
            .iter()
            .map(|span| &text[span.byte_start..span.byte_end])
            .collect();
        assert_eq!(lines, vec!["👨‍👩‍👧‍👦", "🇨🇳", "क्षि"]);
        assert_eq!(lines.concat(), text);
    }

    #[test]
    fn crlf_and_unicode_paragraph_separator_preserve_offsets() {
        let text = "你\r\n好\u{2029}界\r\n\r\n🙂";
        let spans = wrap_lines_kinsoku(text, 1000.0, mono_measure);
        let got: Vec<(usize, usize, &str, bool)> = spans
            .iter()
            .map(|span| {
                (
                    span.byte_start,
                    span.byte_end,
                    &text[span.byte_start..span.byte_end],
                    span.hard_break_after,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (0, 3, "你", true),
                (5, 8, "好", true),
                (11, 14, "界", true),
                (16, 16, "", true),
                (18, 22, "🙂", false),
            ]
        );
        for span in &spans {
            assert!(text.is_char_boundary(span.byte_start));
            assert!(text.is_char_boundary(span.byte_end));
        }

        let forced = "a\r\nb\u{2029}c";
        let opps = find_break_opportunities(forced);
        assert_eq!(opps, vec![3, 7, 8]);
        assert!(!opps.contains(&1));
        assert!(!opps.contains(&2));
        assert!(!opps.iter().any(|&pos| (4..7).contains(&pos)));
    }

    #[test]
    fn narrow_columns_respect_kinsoku_and_never_split_graphemes() {
        let text = "一二。三👨‍👩‍👧‍👦四「五」六";
        let spans = wrap_lines_kinsoku(text, 10.0, mono_measure);
        let lines: Vec<&str> = spans
            .iter()
            .map(|span| &text[span.byte_start..span.byte_end])
            .collect();
        assert!(lines.len() > 1);
        assert_eq!(lines.concat(), text);

        let cluster_starts: Vec<usize> = segment_clusters(text)
            .into_iter()
            .map(|(start, _)| start)
            .collect();
        for span in &spans {
            if span.byte_start > 0 && span.byte_start < text.len() {
                assert!(cluster_starts.binary_search(&span.byte_start).is_ok());
            }
            if span.byte_end > 0 && span.byte_end < text.len() {
                assert!(cluster_starts.binary_search(&span.byte_end).is_ok());
            }
        }
        for line in &lines {
            assert!(!line.is_empty());
            let first = line.chars().next().unwrap();
            let last = line.chars().next_back().unwrap();
            assert!(
                !is_kinsoku_no_start(first),
                "narrow line started with forbidden char {first:?}: {lines:?}"
            );
            assert!(
                !is_kinsoku_no_end(last),
                "narrow line ended with forbidden char {last:?}: {lines:?}"
            );
        }
    }
}
