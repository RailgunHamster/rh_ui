//! Roadmap Section 19.1 — Dynamic CJK MSDF Glyph Atlas (LRU Eviction) + Rich-Text Markup + ICU Plurals
//! + Automated 1.5× Pseudo-Localization UI Bounding-Box Overflow Detector.

use crate::TextShapingEngine;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DynamicGlyphSlot {
    pub codepoint: char,
    pub atlas_x: u32,
    pub atlas_y: u32,
    pub width: u32,
    pub height: u32,
    pub last_used_frame: u64,
    pub is_cjk: bool,
}

/// On-demand CJK/Latin MSDF Glyph Atlas with deterministic LRU slot eviction so huge CJK character sets
/// never blow VRAM budgets on PC or Mobile!
pub struct DynamicCjkMsdfAtlas {
    max_slots: usize,
    cell_px: u32,
    cols: u32,
    slots: BTreeMap<char, DynamicGlyphSlot>,
    lru_order: VecDeque<char>,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub lru_evictions: u64,
}

impl DynamicCjkMsdfAtlas {
    pub fn new(cols: u32, rows: u32, cell_px: u32) -> Self {
        Self {
            max_slots: (cols * rows).max(1) as usize,
            cell_px,
            cols: cols.max(1),
            slots: BTreeMap::new(),
            lru_order: VecDeque::new(),
            cache_hits: 0,
            cache_misses: 0,
            lru_evictions: 0,
        }
    }

    pub fn request_glyph(
        &mut self,
        engine: &TextShapingEngine,
        ch: char,
        frame_index: u64,
    ) -> DynamicGlyphSlot {
        if let Some(slot) = self.slots.get_mut(&ch) {
            slot.last_used_frame = frame_index;
            self.cache_hits += 1;
            self.lru_order.retain(|&c| c != ch);
            self.lru_order.push_back(ch);
            return slot.clone();
        }
        self.cache_misses += 1;

        let (ax, ay) = if self.slots.len() >= self.max_slots {
            let victim = self.lru_order.pop_front().unwrap();
            let old = self.slots.remove(&victim).unwrap();
            self.lru_evictions += 1;
            (old.atlas_x, old.atlas_y)
        } else {
            let idx = self.slots.len() as u32;
            (
                (idx % self.cols) * self.cell_px,
                (idx / self.cols) * self.cell_px,
            )
        };

        // Trigger real MSDF generation when OS font has outline (graceful fallback on headless boxes).
        let _ = engine.generate_msdf_glyph(ch, self.cell_px, self.cell_px, 4.0);
        let is_cjk =
            ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3040}'..='\u{30FF}').contains(&ch);
        let slot = DynamicGlyphSlot {
            codepoint: ch,
            atlas_x: ax,
            atlas_y: ay,
            width: self.cell_px,
            height: self.cell_px,
            last_used_frame: frame_index,
            is_cjk,
        };
        self.slots.insert(ch, slot.clone());
        self.lru_order.push_back(ch);
        slot
    }

    pub fn resident_count(&self) -> usize {
        self.slots.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RichTextSpan {
    Text {
        content: String,
        color_hex: Option<String>,
        bold: bool,
    },
    InlineIcon {
        icon_id: String,
    },
}

/// Parses lightweight gameplay rich text: `<color=#FFAA00>HP</color> <icon=heart> <b>99</b>`.
pub fn parse_rich_text(input: &str) -> Vec<RichTextSpan> {
    let mut out = Vec::new();
    let mut cur_color: Option<String> = None;
    let mut bold = false;
    let mut buf = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    let flush = |buf: &mut String, out: &mut Vec<RichTextSpan>, c: &Option<String>, b: bool| {
        if !buf.is_empty() {
            out.push(RichTextSpan::Text {
                content: std::mem::take(buf),
                color_hex: c.clone(),
                bold: b,
            });
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel_end) = input[i..].find('>') {
                let tag = &input[i + 1..i + rel_end];
                flush(&mut buf, &mut out, &cur_color, bold);
                if let Some(hex) = tag.strip_prefix("color=") {
                    cur_color = Some(hex.to_string());
                } else if tag == "/color" {
                    cur_color = None;
                } else if tag == "b" {
                    bold = true;
                } else if tag == "/b" {
                    bold = false;
                } else if let Some(icon) = tag.strip_prefix("icon=") {
                    out.push(RichTextSpan::InlineIcon {
                        icon_id: icon.to_string(),
                    });
                }
                i += rel_end + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut buf, &mut out, &cur_color, bold);
    out
}

/// Evaluates ICU plural category (`zero`/`one`/`few`/`other`) across English, Slavic (Russian), and CJK locales.
pub fn icu_plural_category(locale: &str, count: i64) -> &'static str {
    let abs = count.abs();
    if locale.starts_with("zh") || locale.starts_with("ja") || locale.starts_with("ko") {
        return "other";
    }
    if locale.starts_with("ru") || locale.starts_with("uk") {
        let mod10 = abs % 10;
        let mod100 = abs % 100;
        if mod10 == 1 && mod100 != 11 {
            return "one";
        }
        if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
            return "few";
        }
        return "other";
    }
    match abs {
        0 => "zero",
        1 => "one",
        _ => "other",
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiTextOverflowReport {
    pub widget_id: String,
    pub box_width_px: f32,
    pub normal_width_px: f32,
    pub pseudo_width_px: f32,
    pub pseudo_text: String,
    pub overflows_under_pseudo_1_5x: bool,
}

/// Expands source text to >= 1.5× length (German/Russian UI expansion audit) and checks widget width overflow!
pub fn audit_ui_box_pseudo_l10n_1_5x(
    widget_id: &str,
    source_text: &str,
    avg_glyph_px: f32,
    box_width_px: f32,
) -> UiTextOverflowReport {
    let normal_chars = source_text.chars().count();
    let extra_needed = ((normal_chars as f32) * 0.5).ceil() as usize;
    let pad: String = "~".repeat(extra_needed.max(3));
    let pseudo_text = format!("[{source_text} {pad}]");
    let normal_width_px = normal_chars as f32 * avg_glyph_px;
    let pseudo_width_px = pseudo_text.chars().count() as f32 * avg_glyph_px;
    UiTextOverflowReport {
        widget_id: widget_id.into(),
        box_width_px,
        normal_width_px,
        pseudo_width_px,
        pseudo_text,
        overflows_under_pseudo_1_5x: pseudo_width_px > box_width_px,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_cjk_msdf_atlas_lru_rich_text_icu_and_pseudo_1_5x_overflow() {
        let eng = TextShapingEngine::with_system_defaults();
        let mut atlas = DynamicCjkMsdfAtlas::new(2, 2, 32); // 4 slots max
        for (idx, ch) in ['雨', '廊', '夜', '班'].into_iter().enumerate() {
            let s = atlas.request_glyph(&eng, ch, idx as u64 + 1);
            assert!(s.is_cjk);
        }
        assert_eq!(atlas.resident_count(), 4);
        assert_eq!(atlas.lru_evictions, 0);
        // Hit '雨' so '廊' becomes LRU victim
        let _ = atlas.request_glyph(&eng, '雨', 10);
        assert_eq!(atlas.cache_hits, 1);
        // Request 5th CJK char '灯' -> evicts '廊' and reuses its atlas coordinates!
        let s5 = atlas.request_glyph(&eng, '灯', 11);
        assert_eq!(atlas.lru_evictions, 1);
        assert_eq!(atlas.resident_count(), 4);
        assert_eq!(s5.atlas_x, 32);
        assert_eq!(s5.atlas_y, 0);

        // Rich-text parser
        let spans = parse_rich_text("<color=#FFAA00>HP</color><icon=heart><b>99</b>");
        assert_eq!(spans.len(), 3);
        assert_eq!(
            spans[1],
            RichTextSpan::InlineIcon {
                icon_id: "heart".into()
            }
        );

        // ICU plural rules across locales
        assert_eq!(icu_plural_category("en-US", 1), "one");
        assert_eq!(icu_plural_category("ru-RU", 3), "few");
        assert_eq!(icu_plural_category("ru-RU", 13), "other");
        assert_eq!(icu_plural_category("zh-CN", 1), "other");

        // 1.5x Pseudo-L10n UI box overflow audit catches tight button!
        let tight = audit_ui_box_pseudo_l10n_1_5x("btn_confirm", "Confirm", 12.0, 100.0);
        assert!(!(tight.normal_width_px > tight.box_width_px));
        assert!(
            tight.overflows_under_pseudo_1_5x,
            "1.5x pseudo expansion must detect tight UI box overflow!"
        );
    }
}
