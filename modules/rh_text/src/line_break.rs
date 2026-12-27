//! Unicode Line-Breaking, East-Asian Kinsoku Shori (`禁则处理`), and Southeast-Asian
//! Syllable-Cluster-Safe Wrapping (`Thai`, `Lao`, `Khmer`, `Myanmar`).
//!
//! Pure Rust with zero extra crate dependencies; consumed by `rh_ui` for both horizontal
//! multi-line text wrapping (`measure_rich_text_bounds_scaled` / `layout_rich_text_v2`)
//! and vertical column wrapping (`writing-mode: vertical-rl`).

use serde::{Deserialize, Serialize};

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

#[inline]
fn is_regional_indicator(ch: char) -> bool {
    matches!(ch as u32, 0x1F1E6..=0x1F1FF)
}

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

/// Segments `text` into indivisible grapheme / Southeast-Asian syllable clusters as `(byte_start, byte_end)`.
///
/// Guarantees:
/// - Thai leading vowels (`U+0E40..=U+0E44`) and Lao leading vowels (`U+0EC0..=U+0EC4`) stay glued
///   to their following consonant and all trailing combining vowels / tone marks.
/// - Khmer coeng (`U+17D2`) and Myanmar virama (`U+1039`) stay glued to their subscript consonant.
/// - All Unicode combining marks (`Mn`/`Mc`), variation selectors, ZWJ sequences, and emoji modifiers
///   stay attached to their base character.
pub fn segment_clusters(text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let n = chars.len();
    let mut clusters = Vec::with_capacity(n);
    let mut i = 0usize;

    while i < n {
        let start = chars[i].0;
        let first = chars[i].1;
        i += 1;

        // Hard newline is always its own single cluster (CRLF grouped together).
        if first == '\r' && i < n && chars[i].1 == '\n' {
            i += 1;
            let end = if i < n { chars[i].0 } else { text.len() };
            clusters.push((start, end));
            continue;
        }
        if first == '\n' {
            let end = if i < n { chars[i].0 } else { text.len() };
            clusters.push((start, end));
            continue;
        }

        // Regional indicator pair (e.g. flag emojis).
        if is_regional_indicator(first) && i < n && is_regional_indicator(chars[i].1) {
            i += 1;
        }

        // Thai / Lao leading vowel attaches to the immediately following consonant.
        if is_thai_leading_vowel(first) && i < n && is_thai_consonant(chars[i].1) {
            i += 1;
        } else if is_lao_leading_vowel(first) && i < n && is_lao_consonant(chars[i].1) {
            i += 1;
        }

        // Consume all trailing combining marks, SEA vowels/tones, Khmer coeng / Myanmar virama
        // stacked consonants, and ZWJ-joined emoji/script sequences.
        loop {
            if i >= n {
                break;
            }
            let ch = chars[i].1;
            if is_combining_or_extend(ch) {
                i += 1;
                continue;
            }
            // Khmer coeng (U+17D2) glues the following consonant into the same syllable cluster.
            if ch == '\u{17D2}' {
                i += 1;
                if i < n && is_khmer_consonant(chars[i].1) {
                    i += 1;
                }
                continue;
            }
            // Myanmar virama (U+1039) glues the following consonant into the same syllable cluster.
            if ch == '\u{1039}' {
                i += 1;
                if i < n && is_myanmar_consonant(chars[i].1) {
                    i += 1;
                }
                continue;
            }
            // Devanagari virama / halant (U+094D) glues conjunct consonant.
            if ch == '\u{094D}' {
                i += 1;
                if i < n && matches!(chars[i].1 as u32, 0x0915..=0x0939) {
                    i += 1;
                }
                continue;
            }
            // Zero-Width Joiner binds the next grapheme base.
            if ch == '\u{200D}' {
                i += 1;
                if i < n && chars[i].1 != '\n' && chars[i].1 != '\r' {
                    i += 1;
                }
                continue;
            }
            break;
        }

        let end = if i < n { chars[i].0 } else { text.len() };
        clusters.push((start, end));
    }

    clusters
}

/// Returns sorted legal UTF-8 byte offsets where a line break is permitted in `text`,
/// obeying East-Asian Kinsoku Shori (`no_start` / `no_end`), Southeast-Asian syllable cluster
/// integrity, Latin/word integrity, and explicit `\n` hard breaks.
pub fn find_break_opportunities(text: &str) -> Vec<usize> {
    if text.is_empty() {
        return Vec::new();
    }
    let clusters = segment_clusters(text);
    let mut opps = Vec::with_capacity(clusters.len());

    for i in 1..clusters.len() {
        let (p_start, p_end) = clusters[i - 1];
        let (n_start, n_end) = clusters[i];
        let prev_slice = &text[p_start..p_end];
        let next_slice = &text[n_start..n_end];
        let prev_first = prev_slice.chars().next().unwrap_or(' ');
        let prev_last = prev_slice.chars().next_back().unwrap_or(prev_first);
        let next_first = next_slice.chars().next().unwrap_or(' ');

        // Explicit newline is always a mandatory break opportunity immediately after it.
        if prev_last == '\n' {
            opps.push(n_start);
            continue;
        }
        // Do not introduce a redundant soft break immediately before a hard newline.
        if next_first == '\n' || next_first == '\r' {
            continue;
        }

        // Kinsoku prohibitions take absolute priority over soft breaks.
        if is_kinsoku_no_start(next_first) || is_kinsoku_no_end(prev_last) {
            continue;
        }

        let mut allow = false;

        // 1. After breakable whitespace (collapse consecutive spaces so break lands at word start).
        if is_breakable_space(prev_first) && !is_breakable_space(next_first) {
            allow = true;
        }
        // 2. After hyphen/em-dash inside compound words (but not negative numbers like `-12` or leading `-`).
        else if (prev_last == '-' || prev_last == '—')
            && i >= 2
            && !is_breakable_space(
                text[clusters[i - 2].0..clusters[i - 2].1]
                    .chars()
                    .next()
                    .unwrap_or(' '),
            )
            && !next_first.is_ascii_digit()
            && !is_breakable_space(next_first)
        {
            allow = true;
        }
        // 3. After path/URL slash `/` (avoid splitting `//` or `://`).
        else if prev_last == '/' && next_first != '/' && !is_breakable_space(next_first) {
            allow = true;
        }
        // 4. East-Asian ideographs / Kana / Hangul / fullwidth boundaries (including EA <-> Latin/digit).
        else if !is_breakable_space(next_first)
            && (is_east_asian_breakable(prev_first) || is_east_asian_breakable(next_first))
        {
            allow = true;
        }
        // 5. Southeast-Asian unspaced syllable cluster boundaries (Thai / Lao / Khmer / Myanmar).
        else if !is_breakable_space(next_first)
            && (is_sea_script(prev_first) || is_sea_script(next_first))
        {
            allow = true;
        }

        if allow {
            opps.push(n_start);
        }
    }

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
/// breaking for overlong words, and explicit `\n` hard line breaks.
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

    let bytes = text.as_bytes();
    while para_start <= text.len() {
        let mut para_end = para_start;
        let mut has_newline_after = false;
        let mut next_para_start = text.len() + 1;

        while para_end < bytes.len() {
            if bytes[para_end] == b'\n' {
                has_newline_after = true;
                next_para_start = para_end + 1;
                break;
            }
            if bytes[para_end] == b'\r'
                && para_end + 1 < bytes.len()
                && bytes[para_end + 1] == b'\n'
            {
                has_newline_after = true;
                next_para_start = para_end + 2;
                break;
            }
            para_end += 1;
        }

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
            let opps = find_break_opportunities(para);
            let clusters = segment_clusters(para);
            let mut cur = 0usize;

            while cur < para.len() {
                // Skip leading spaces introduced after a soft line wrap.
                if cur > 0 {
                    while cur < para.len() && para.as_bytes()[cur] == b' ' {
                        cur += 1;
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
                        // Ensure emergency split still respects Kinsoku when possible!
                        if fit_c < end_c_idx {
                            let next_ch = para[clusters[fit_c].0..].chars().next().unwrap_or(' ');
                            if is_kinsoku_no_start(next_ch) {
                                if fit_c > first_c_idx + 1 {
                                    fit_c -= 1;
                                } else {
                                    // Hang single trailing `no_start` char rather than starting next line with it.
                                    while fit_c < end_c_idx {
                                        let nc =
                                            para[clusters[fit_c].0..].chars().next().unwrap_or(' ');
                                        if is_kinsoku_no_start(nc) {
                                            fit_c += 1;
                                        } else {
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        while fit_c > first_c_idx + 1 {
                            let last_slice = &para[clusters[fit_c - 1].0..clusters[fit_c - 1].1];
                            let last_ch = last_slice.chars().next_back().unwrap_or(' ');
                            if is_kinsoku_no_end(last_ch) {
                                fit_c -= 1;
                            } else {
                                break;
                            }
                        }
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
}
