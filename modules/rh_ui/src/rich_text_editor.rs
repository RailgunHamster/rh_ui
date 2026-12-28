//! Multi-Line `RichTextEditor` & Single-Line `TextInput` Editing Engine with OS CJK IME Pre-Edit Composition,
//! UTF-8 Grapheme/Codepoint-Safe Cursor Navigation, Mouse Drag & Shift+Arrow Contiguous Selection,
//! System `ClipboardProvider` (`Ctrl+A/C/X/V`), and Coalesced Per-Editor Undo/Redo History (`Ctrl+Z/Y`).

use crate::display::{ClipboardProvider, ImeCompositionEvent, TextInputAreaRect};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// Pure-safe in-memory clipboard fallback (`parking_lot::Mutex`, zero `std::sync::Mutex`!).
#[derive(Default)]
pub struct MemoryClipboardProvider {
    text: Mutex<String>,
}

impl MemoryClipboardProvider {
    pub fn new() -> Self {
        Self {
            text: Mutex::new(String::new()),
        }
    }
}

impl ClipboardProvider for MemoryClipboardProvider {
    fn get_text(&self) -> Result<String, String> {
        Ok(self.text.lock().clone())
    }

    fn set_text(&self, text: &str) -> Result<(), String> {
        *self.text.lock() = text.to_string();
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEditModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditorNavKey {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Backspace,
    Delete,
    Enter,
    Tab,
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditCoalesceKind {
    Typing,
    Delete,
    ImeCommit,
    Clipboard,
    Explicit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEditHistoryEntry {
    pub text: String,
    pub anchor_utf8: usize,
    pub caret_utf8: usize,
    pub kind: EditCoalesceKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImeUnderlineSegment {
    /// `[x, y, w, h]` in logical DP coordinates.
    pub rect: [f32; 4],
    /// `true` for the active selected conversion clause (`selection_len > 0`), `false` for dotted pre-edit span.
    pub is_target_clause: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RichTextVisualLayout {
    pub display_text: String,
    pub caret_rect: [f32; 4],
    pub ime_input_area: TextInputAreaRect,
    pub ime_cursor_offset_dp: f32,
    pub selection_rects: Vec<[f32; 4]>,
    pub ime_underline_segments: Vec<ImeUnderlineSegment>,
    pub line_count: usize,
    pub total_height: f32,
}

/// Stateful UTF-8 grapheme/codepoint-safe text editor supporting both single-line `<TextInput>`
/// and multi-line `<RichTextEditor>` with full CJK IME pre-edit composition and coalesced Undo/Redo.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RichTextEditor {
    pub id: String,
    pub multiline: bool,
    text: String,
    anchor_utf8: usize,
    caret_utf8: usize,
    ime: Option<ImeCompositionEvent>,
    preferred_x_px: Option<f32>,
    pub scroll_y: f32,
    pub font_size: f32,
    pub line_height: f32,
    #[serde(default)]
    pub base_rtl: bool,
    undo_stack: Vec<TextEditHistoryEntry>,
    redo_stack: Vec<TextEditHistoryEntry>,
    coalesce_kind: Option<EditCoalesceKind>,
    last_edit_caret: Option<usize>,
    pub max_history: usize,
    #[serde(skip)]
    stops: Option<TextStops>,
}

// Reuse the renderer's shaped advances for caret, hit tests, selection and IME.
// Store one boundary per extended grapheme, including a stop inside Latin ligatures.
#[derive(Clone, Debug)]
struct TextStops {
    text: String,
    style: (f32, rh_text::FontFamilyKind, u16, f32),
    offsets: Vec<(usize, f32)>,
}

impl TextStops {
    fn x(&self, pos: usize) -> f32 {
        let end = self.offsets.partition_point(|&(byte, _)| byte <= pos);
        self.offsets[end.saturating_sub(1)].1
    }
}

impl RichTextEditor {
    pub(crate) fn shape_for_input(
        &mut self,
        engine: &rh_text::TextShapingEngine,
        text: &str,
        size: f32,
        family: rh_text::FontFamilyKind,
        weight: u16,
        spacing: f32,
    ) {
        let style = (size, family, weight, spacing);
        if self
            .stops
            .as_ref()
            .is_some_and(|s| s.style == style && s.text == text)
        {
            return;
        }
        let mut offsets = Vec::new();
        for (start, end) in collect_line_ranges(text) {
            let line = &text[start..end];
            let shaped = engine.shape_text_styled(line, size, family, weight);
            let mut runs = std::collections::BTreeMap::<usize, f32>::new();
            for g in &shaped.glyphs {
                *runs.entry(g.cluster as usize).or_default() += g.x_advance + spacing;
            }
            let mut pen = 0.0;
            let mut graphemes = line.grapheme_indices(true).peekable();
            let mut runs = runs.into_iter().peekable();
            if runs.peek().is_none() {
                // A headless host may have no font installed.
                for (pos, cluster) in graphemes {
                    offsets.push((start + pos, pen));
                    pen += measure_slice_px(cluster, size);
                }
            } else {
                while let Some((_, advance)) = runs.next() {
                    let next = runs.peek().map_or(line.len(), |r| r.0);
                    let first = offsets.len();
                    while let Some((pos, _)) = graphemes.next_if(|&(pos, _)| pos < next) {
                        offsets.push((start + pos, pen));
                    }
                    let count = (offsets.len() - first) as f32;
                    for (i, (_, x)) in offsets[first..].iter_mut().enumerate() {
                        *x += advance * i as f32 / count;
                    }
                    pen += advance;
                }
            }
            offsets.push((end, pen));
        }
        self.stops = Some(TextStops {
            text: text.into(),
            style,
            offsets,
        });
    }

    fn width(&self, text: &str, start: usize, end: usize, fs: f32) -> f32 {
        if let Some(s) = self
            .stops
            .as_ref()
            .filter(|s| s.style.0 == fs && s.text == text)
        {
            return s.x(end) - s.x(start);
        }
        measure_slice_px(&text[start..end], fs)
    }

    fn line_uses_bidi(&self, line: &str) -> bool {
        self.base_rtl || crate::bidi::has_rtl_chars(line)
    }

    fn caret_visual_x(&self, text: &str, ls: usize, le: usize, offset: usize, fs: f32) -> f32 {
        let line = &text[ls..le];
        if !self.line_uses_bidi(line) {
            return self.width(text, ls, offset, fs);
        }
        crate::bidi::logical_to_visual_x(
            line,
            self.base_rtl,
            offset.saturating_sub(ls).min(line.len()),
            |a, b| self.width(text, ls + a, ls + b, fs),
        )
    }

    fn line_hit(&self, start: usize, end: usize, x: f32) -> usize {
        let line = &self.text[start..end];
        if self.line_uses_bidi(line) {
            return start
                + crate::bidi::visual_x_to_logical(line, self.base_rtl, x, |a, b| {
                    self.width(&self.text, start + a, start + b, self.font_size)
                });
        }
        if let Some(s) = self
            .stops
            .as_ref()
            .filter(|s| s.style.0 == self.font_size && s.text == self.text)
        {
            let idx = s.offsets.partition_point(|&(pos, _)| pos < start);
            for pair in s.offsets[idx..].windows(2) {
                if pair[0].0 >= end || x < (pair[0].1 + pair[1].1) * 0.5 {
                    return pair[0].0;
                }
            }
            return end;
        }
        start + hit_test_line_x(line, x, self.font_size)
    }

    pub fn new(id: impl Into<String>, multiline: bool) -> Self {
        Self {
            id: id.into(),
            multiline,
            text: String::new(),
            anchor_utf8: 0,
            caret_utf8: 0,
            ime: None,
            preferred_x_px: None,
            scroll_y: 0.0,
            font_size: 15.0,
            line_height: 1.35,
            base_rtl: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            coalesce_kind: None,
            last_edit_caret: None,
            max_history: 256,
            stops: None,
        }
    }

    pub fn set_base_rtl(&mut self, rtl: bool) {
        self.base_rtl = rtl;
    }

    pub fn base_rtl(&self) -> bool {
        self.base_rtl
    }

    pub fn with_text(id: impl Into<String>, multiline: bool, initial: &str) -> Self {
        let mut ed = Self::new(id, multiline);
        ed.set_text_silent(initial);
        ed
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret_utf8(&self) -> usize {
        self.caret_utf8
    }

    pub fn anchor_utf8(&self) -> usize {
        self.anchor_utf8
    }

    pub fn ime_composition(&self) -> Option<&ImeCompositionEvent> {
        self.ime.as_ref()
    }

    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.redo_stack.len()
    }

    /// Record one user operation even when a command replaces many disjoint spans.
    pub fn replace_document(&mut self, raw: &str) {
        let norm = normalize_newlines(raw, self.multiline);
        if norm == self.text {
            return;
        }
        self.record_undo(EditCoalesceKind::Explicit, false);
        self.assign_text(norm);
    }
    fn assign_text(&mut self, norm: String) {
        self.ime = None;
        self.stops = None;
        self.text = norm;
        self.set_selection(self.anchor_utf8, self.caret_utf8);
    }

    /// Replaces text externally (e.g. initial ViewModel sync) without adding an undo entry, clamping cursor safely.
    pub fn set_text_silent(&mut self, raw: &str) {
        let norm = normalize_newlines(raw, self.multiline);
        if self.text != norm {
            self.undo_stack.clear();
            self.redo_stack.clear();
            self.assign_text(norm);
        }
    }

    pub fn selection_range(&self) -> (usize, usize) {
        let a = snap_grapheme_boundary(&self.text, self.anchor_utf8);
        let b = snap_grapheme_boundary(&self.text, self.caret_utf8);
        if a <= b { (a, b) } else { (b, a) }
    }

    pub fn has_selection(&self) -> bool {
        let (s, e) = self.selection_range();
        s < e
    }

    pub fn selected_text(&self) -> &str {
        let (s, e) = self.selection_range();
        &self.text[s..e]
    }

    pub fn set_selection(&mut self, anchor: usize, caret: usize) {
        self.ime = None;
        self.anchor_utf8 = snap_grapheme_boundary(&self.text, anchor.min(self.text.len()));
        self.caret_utf8 = snap_grapheme_boundary(&self.text, caret.min(self.text.len()));
        self.preferred_x_px = None;
        self.flush_undo_coalesce();
    }

    pub fn select_all(&mut self) {
        self.ime = None;
        self.anchor_utf8 = 0;
        self.caret_utf8 = self.text.len();
        self.preferred_x_px = None;
        self.flush_undo_coalesce();
    }

    pub fn flush_undo_coalesce(&mut self) {
        self.coalesce_kind = None;
        self.last_edit_caret = None;
    }

    fn record_undo(&mut self, kind: EditCoalesceKind, allow_coalesce: bool) {
        let can_coalesce = allow_coalesce
            && self.coalesce_kind == Some(kind)
            && self.last_edit_caret == Some(self.caret_utf8)
            && !self.has_selection()
            && !self.undo_stack.is_empty();

        if !can_coalesce {
            if self.undo_stack.len() >= self.max_history.max(8) {
                self.undo_stack.remove(0);
            }
            self.undo_stack.push(TextEditHistoryEntry {
                text: self.text.clone(),
                anchor_utf8: self.anchor_utf8,
                caret_utf8: self.caret_utf8,
                kind,
            });
        }
        self.redo_stack.clear();
        self.coalesce_kind = if allow_coalesce { Some(kind) } else { None };
    }

    /// Updates live OS CJK IME pre-edit composition (`SDL_EVENT_TEXT_EDITING`) without mutating committed text.
    pub fn set_ime_composition(&mut self, comp: ImeCompositionEvent) {
        self.flush_undo_coalesce();
        if comp.is_empty() {
            self.ime = None;
        } else {
            let start = snap_grapheme_boundary(&comp.preedit_text, comp.cursor_utf8);
            let end = comp
                .cursor_utf8
                .saturating_add(comp.selection_len)
                .min(comp.preedit_text.len());
            let last = snap_grapheme_boundary(&comp.preedit_text, end);
            let end = if comp.selection_len == 0 {
                start
            } else if last == end {
                end
            } else {
                next_grapheme_boundary(&comp.preedit_text, last)
            };
            self.ime = Some(ImeCompositionEvent::new(
                comp.preedit_text,
                start,
                end.saturating_sub(start),
            ));
        }
    }

    pub fn clear_ime_composition(&mut self) {
        self.ime = None;
    }

    /// Commits finalized CJK IME text (`SDL_EVENT_TEXT_INPUT`), clearing pre-edit state and recording an atomic undo step.
    pub fn commit_ime_text(&mut self, committed: &str) {
        self.ime = None;
        let clean = normalize_newlines(committed, self.multiline);
        if clean.is_empty() {
            return;
        }
        self.flush_undo_coalesce();
        self.record_undo(EditCoalesceKind::ImeCommit, false);
        self.replace_selection_internal(&clean);
        self.flush_undo_coalesce();
    }

    /// Inserts typed text at the current cursor / replacing any active selection, coalescing contiguous typing runs.
    pub fn insert_text(&mut self, input: &str) {
        self.ime = None;
        let clean = normalize_newlines(input, self.multiline);
        if clean.is_empty() {
            return;
        }
        let single_unit = clean.chars().count() == 1 && clean != "\n" && clean != " ";
        let allow_coalesce = single_unit && !self.has_selection();
        self.record_undo(
            if allow_coalesce {
                EditCoalesceKind::Typing
            } else {
                EditCoalesceKind::Explicit
            },
            allow_coalesce,
        );
        self.replace_selection_internal(&clean);
        self.last_edit_caret = if allow_coalesce {
            Some(self.caret_utf8)
        } else {
            None
        };
    }

    fn replace_selection_internal(&mut self, replacement: &str) {
        let (s, e) = self.selection_range();
        self.text.replace_range(s..e, replacement);
        // Edits can join clusters across the splice, e.g. two regional indicators.
        let insertion_end = s + replacement.len();
        let leading = snap_grapheme_boundary(&self.text, insertion_end);
        let next = if !replacement.is_empty() && leading != insertion_end {
            next_grapheme_boundary(&self.text, leading)
        } else {
            leading
        };
        self.caret_utf8 = next;
        self.anchor_utf8 = next;
        self.preferred_x_px = None;
    }

    pub fn copy(&self, clipboard: &dyn ClipboardProvider) -> Result<String, String> {
        let sel = self.selected_text().to_string();
        if !sel.is_empty() {
            clipboard.set_text(&sel)?;
        }
        Ok(sel)
    }

    pub fn cut(&mut self, clipboard: &dyn ClipboardProvider) -> Result<String, String> {
        if !self.has_selection() {
            return Ok(String::new());
        }
        let sel = self.selected_text().to_string();
        clipboard.set_text(&sel)?;
        self.ime = None;
        self.flush_undo_coalesce();
        self.record_undo(EditCoalesceKind::Clipboard, false);
        self.replace_selection_internal("");
        self.flush_undo_coalesce();
        Ok(sel)
    }

    pub fn paste(&mut self, clipboard: &dyn ClipboardProvider) -> Result<String, String> {
        let raw = clipboard.get_text()?;
        let clean = normalize_newlines(&raw, self.multiline);
        if clean.is_empty() {
            return Ok(String::new());
        }
        self.ime = None;
        self.flush_undo_coalesce();
        self.record_undo(EditCoalesceKind::Clipboard, false);
        self.replace_selection_internal(&clean);
        self.flush_undo_coalesce();
        Ok(clean)
    }

    pub fn undo(&mut self) -> bool {
        self.ime = None;
        self.flush_undo_coalesce();
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(TextEditHistoryEntry {
            text: self.text.clone(),
            anchor_utf8: self.anchor_utf8,
            caret_utf8: self.caret_utf8,
            kind: prev.kind,
        });
        self.text = prev.text;
        self.anchor_utf8 = snap_grapheme_boundary(&self.text, prev.anchor_utf8);
        self.caret_utf8 = snap_grapheme_boundary(&self.text, prev.caret_utf8);
        self.preferred_x_px = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        self.ime = None;
        self.flush_undo_coalesce();
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(TextEditHistoryEntry {
            text: self.text.clone(),
            anchor_utf8: self.anchor_utf8,
            caret_utf8: self.caret_utf8,
            kind: next.kind,
        });
        self.text = next.text;
        self.anchor_utf8 = snap_grapheme_boundary(&self.text, next.anchor_utf8);
        self.caret_utf8 = snap_grapheme_boundary(&self.text, next.caret_utf8);
        self.preferred_x_px = None;
        true
    }

    pub fn handle_key(
        &mut self,
        key: EditorNavKey,
        mods: TextEditModifiers,
        clipboard: &dyn ClipboardProvider,
    ) -> bool {
        // While IME composition is active, navigation/editing keys belong to the OS IME until commit/cancel
        if self.ime.is_some() {
            return false;
        }
        match key {
            EditorNavKey::SelectAll => {
                self.select_all();
                true
            }
            EditorNavKey::Copy => self.copy(clipboard).is_ok(),
            EditorNavKey::Cut => self.cut(clipboard).is_ok(),
            EditorNavKey::Paste => self.paste(clipboard).is_ok(),
            EditorNavKey::Undo => self.undo(),
            EditorNavKey::Redo => self.redo(),
            EditorNavKey::Left => {
                self.flush_undo_coalesce();
                let ls = line_start_offset(&self.text, self.caret_utf8);
                let le = line_end_offset(&self.text, self.caret_utf8);
                let cur_line = &self.text[ls..le];
                let use_bidi = !mods.ctrl && self.line_uses_bidi(cur_line);
                if !mods.shift && self.has_selection() && !mods.ctrl {
                    let (s, e) = self.selection_range();
                    let target = if use_bidi {
                        // Collapse to visually leftmost selection edge
                        let sls = line_start_offset(&self.text, s);
                        let sle = line_end_offset(&self.text, s);
                        let els = line_start_offset(&self.text, e);
                        let ele = line_end_offset(&self.text, e);
                        if sls == els {
                            let sx = self.caret_visual_x(&self.text, sls, sle, s, self.font_size);
                            let ex = self.caret_visual_x(&self.text, els, ele, e, self.font_size);
                            if sx <= ex { s } else { e }
                        } else {
                            s
                        }
                    } else {
                        s
                    };
                    self.caret_utf8 = target;
                    self.anchor_utf8 = target;
                } else {
                    let next = if mods.ctrl {
                        prev_word_boundary(&self.text, self.caret_utf8)
                    } else if use_bidi {
                        if let Some(rel) = crate::bidi::move_caret_visual(
                            cur_line,
                            self.base_rtl,
                            self.caret_utf8.saturating_sub(ls),
                            -1,
                        ) {
                            ls + rel
                        } else if self.multiline {
                            // Cross line boundary at visual left edge
                            if self.base_rtl {
                                if le < self.text.len() {
                                    le + 1
                                } else {
                                    self.caret_utf8
                                }
                            } else if ls > 0 {
                                ls - 1
                            } else {
                                self.caret_utf8
                            }
                        } else {
                            self.caret_utf8
                        }
                    } else {
                        prev_grapheme_boundary(&self.text, self.caret_utf8)
                    };
                    self.caret_utf8 = next;
                    if !mods.shift {
                        self.anchor_utf8 = next;
                    }
                }
                self.preferred_x_px = None;
                true
            }
            EditorNavKey::Right => {
                self.flush_undo_coalesce();
                let ls = line_start_offset(&self.text, self.caret_utf8);
                let le = line_end_offset(&self.text, self.caret_utf8);
                let cur_line = &self.text[ls..le];
                let use_bidi = !mods.ctrl && self.line_uses_bidi(cur_line);
                if !mods.shift && self.has_selection() && !mods.ctrl {
                    let (s, e) = self.selection_range();
                    let target = if use_bidi {
                        // Collapse to visually rightmost selection edge
                        let sls = line_start_offset(&self.text, s);
                        let sle = line_end_offset(&self.text, s);
                        let els = line_start_offset(&self.text, e);
                        let ele = line_end_offset(&self.text, e);
                        if sls == els {
                            let sx = self.caret_visual_x(&self.text, sls, sle, s, self.font_size);
                            let ex = self.caret_visual_x(&self.text, els, ele, e, self.font_size);
                            if sx >= ex { s } else { e }
                        } else {
                            e
                        }
                    } else {
                        e
                    };
                    self.caret_utf8 = target;
                    self.anchor_utf8 = target;
                } else {
                    let next = if mods.ctrl {
                        next_word_boundary(&self.text, self.caret_utf8)
                    } else if use_bidi {
                        if let Some(rel) = crate::bidi::move_caret_visual(
                            cur_line,
                            self.base_rtl,
                            self.caret_utf8.saturating_sub(ls),
                            1,
                        ) {
                            ls + rel
                        } else if self.multiline {
                            // Cross line boundary at visual right edge
                            if self.base_rtl {
                                if ls > 0 { ls - 1 } else { self.caret_utf8 }
                            } else if le < self.text.len() {
                                le + 1
                            } else {
                                self.caret_utf8
                            }
                        } else {
                            self.caret_utf8
                        }
                    } else {
                        next_grapheme_boundary(&self.text, self.caret_utf8)
                    };
                    self.caret_utf8 = next;
                    if !mods.shift {
                        self.anchor_utf8 = next;
                    }
                }
                self.preferred_x_px = None;
                true
            }
            EditorNavKey::Home => {
                self.flush_undo_coalesce();
                let next = if mods.ctrl {
                    0
                } else {
                    line_start_offset(&self.text, self.caret_utf8)
                };
                self.caret_utf8 = next;
                if !mods.shift {
                    self.anchor_utf8 = next;
                }
                self.preferred_x_px = None;
                true
            }
            EditorNavKey::End => {
                self.flush_undo_coalesce();
                let next = if mods.ctrl {
                    self.text.len()
                } else {
                    line_end_offset(&self.text, self.caret_utf8)
                };
                self.caret_utf8 = next;
                if !mods.shift {
                    self.anchor_utf8 = next;
                }
                self.preferred_x_px = None;
                true
            }
            EditorNavKey::Up => {
                if !self.multiline {
                    return false;
                }
                self.flush_undo_coalesce();
                self.move_vertical(-1, mods.shift);
                true
            }
            EditorNavKey::Down => {
                if !self.multiline {
                    return false;
                }
                self.flush_undo_coalesce();
                self.move_vertical(1, mods.shift);
                true
            }
            EditorNavKey::Backspace => {
                if self.has_selection() {
                    self.flush_undo_coalesce();
                    self.record_undo(EditCoalesceKind::Delete, false);
                    self.replace_selection_internal("");
                    self.flush_undo_coalesce();
                    return true;
                }
                if self.caret_utf8 == 0 {
                    return false;
                }
                let target = if mods.ctrl {
                    prev_word_boundary(&self.text, self.caret_utf8)
                } else {
                    prev_grapheme_boundary(&self.text, self.caret_utf8)
                };
                let allow_coalesce = !mods.ctrl;
                self.record_undo(EditCoalesceKind::Delete, allow_coalesce);
                self.anchor_utf8 = target;
                self.replace_selection_internal("");
                self.last_edit_caret = if allow_coalesce {
                    Some(self.caret_utf8)
                } else {
                    None
                };
                true
            }
            EditorNavKey::Delete => {
                if self.has_selection() {
                    self.flush_undo_coalesce();
                    self.record_undo(EditCoalesceKind::Delete, false);
                    self.replace_selection_internal("");
                    self.flush_undo_coalesce();
                    return true;
                }
                if self.caret_utf8 >= self.text.len() {
                    return false;
                }
                let end = if mods.ctrl {
                    next_word_boundary(&self.text, self.caret_utf8)
                } else {
                    next_grapheme_boundary(&self.text, self.caret_utf8)
                };
                self.record_undo(EditCoalesceKind::Delete, !mods.ctrl);
                self.anchor_utf8 = end;
                self.replace_selection_internal("");
                self.last_edit_caret = Some(self.caret_utf8);
                true
            }
            EditorNavKey::Enter => {
                if !self.multiline {
                    return false;
                }
                self.flush_undo_coalesce();
                self.record_undo(EditCoalesceKind::Explicit, false);
                self.replace_selection_internal("\n");
                self.flush_undo_coalesce();
                true
            }
            EditorNavKey::Tab => {
                if !self.multiline {
                    return false;
                }
                self.flush_undo_coalesce();
                self.record_undo(EditCoalesceKind::Explicit, false);
                self.replace_selection_internal("    ");
                self.flush_undo_coalesce();
                true
            }
        }
    }

    /// Parses human-readable shortcut strings (`"Shift+ArrowRight"`, `"Ctrl+X"`, `"Ctrl+Z"`, `"Home"`, etc.).
    pub fn handle_key_combo(&mut self, combo: &str, clipboard: &dyn ClipboardProvider) -> bool {
        let mut mods = TextEditModifiers::default();
        let mut base = "";
        for part in combo.split('+').map(str::trim).filter(|s| !s.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmd" | "meta" => mods.ctrl = true,
                "shift" => mods.shift = true,
                "alt" | "option" => mods.alt = true,
                _ => base = part,
            }
        }
        let b_low = base.to_ascii_lowercase();
        let key = match b_low.as_str() {
            "a" if mods.ctrl => Some(EditorNavKey::SelectAll),
            "c" if mods.ctrl => Some(EditorNavKey::Copy),
            "x" if mods.ctrl => Some(EditorNavKey::Cut),
            "v" if mods.ctrl => Some(EditorNavKey::Paste),
            "z" if mods.ctrl && mods.shift => Some(EditorNavKey::Redo),
            "z" if mods.ctrl => Some(EditorNavKey::Undo),
            "y" if mods.ctrl => Some(EditorNavKey::Redo),
            "left" | "arrowleft" => Some(EditorNavKey::Left),
            "right" | "arrowright" => Some(EditorNavKey::Right),
            "up" | "arrowup" => Some(EditorNavKey::Up),
            "down" | "arrowdown" => Some(EditorNavKey::Down),
            "home" => Some(EditorNavKey::Home),
            "end" => Some(EditorNavKey::End),
            "backspace" | "back" => Some(EditorNavKey::Backspace),
            "delete" | "del" => Some(EditorNavKey::Delete),
            "enter" | "return" => Some(EditorNavKey::Enter),
            "tab" => Some(EditorNavKey::Tab),
            _ => None,
        };
        if let Some(k) = key {
            self.handle_key(k, mods, clipboard)
        } else {
            false
        }
    }

    fn move_vertical(&mut self, delta_lines: isize, extend_selection: bool) {
        let lines = collect_line_ranges(&self.text);
        let cur_line_idx = find_line_for_offset(&lines, self.caret_utf8);
        let (ls, le) = lines[cur_line_idx];
        let cur_x = self.preferred_x_px.unwrap_or_else(|| {
            self.caret_visual_x(&self.text, ls, le, self.caret_utf8, self.font_size)
        });
        self.preferred_x_px = Some(cur_x);

        let target_line = if delta_lines < 0 {
            if cur_line_idx == 0 {
                let next = 0;
                self.caret_utf8 = next;
                if !extend_selection {
                    self.anchor_utf8 = next;
                }
                return;
            }
            cur_line_idx.saturating_sub((-delta_lines) as usize)
        } else {
            if cur_line_idx + 1 >= lines.len() {
                let next = self.text.len();
                self.caret_utf8 = next;
                if !extend_selection {
                    self.anchor_utf8 = next;
                }
                return;
            }
            (cur_line_idx + delta_lines as usize).min(lines.len() - 1)
        };

        let (tls, tle) = lines[target_line];
        let next = self.line_hit(tls, tle, cur_x);
        self.caret_utf8 = next;
        if !extend_selection {
            self.anchor_utf8 = next;
        }
    }

    /// Hit-tests `(local_x, local_y)` relative to the editor's inner content origin and sets/extends selection.
    pub fn pointer_down(
        &mut self,
        local_x: f32,
        local_y: f32,
        extend_selection: bool,
        font_size: f32,
        line_height_mult: f32,
    ) {
        self.ime = None;
        self.font_size = font_size.max(8.0);
        self.line_height = line_height_mult.max(1.0);
        let off = self.hit_test_offset(local_x, local_y + self.scroll_y);
        self.caret_utf8 = off;
        if !extend_selection {
            self.anchor_utf8 = off;
        }
        self.preferred_x_px = None;
        self.flush_undo_coalesce();
    }

    /// Selects the word containing `offset` (or whitespace/punct run).
    pub fn select_word_at(&mut self, offset: usize) {
        let off = snap_grapheme_boundary(&self.text, offset.min(self.text.len()));
        if self.text.is_empty() {
            self.anchor_utf8 = 0;
            self.caret_utf8 = 0;
            return;
        }
        let mut target_idx = off;
        if target_idx >= self.text.len() {
            target_idx = prev_grapheme_boundary(&self.text, self.text.len());
        }
        let target_class = self.text[target_idx..]
            .chars()
            .next()
            .map(classify_word_char)
            .unwrap_or(WordCharClass::Whitespace);
        let mut start = target_idx;
        for (idx, g) in self.text[..target_idx].grapheme_indices(true).rev() {
            if g.chars().next().map(classify_word_char) == Some(target_class) {
                start = idx;
            } else {
                break;
            }
        }
        let mut end = target_idx;
        for (idx, g) in self.text[target_idx..].grapheme_indices(true) {
            if g.chars().next().map(classify_word_char) == Some(target_class) {
                end = target_idx + idx + g.len();
            } else {
                break;
            }
        }
        self.anchor_utf8 = start;
        self.caret_utf8 = end;
        self.preferred_x_px = None;
        self.flush_undo_coalesce();
    }

    /// Selects the entire logical line containing `offset`.
    pub fn select_line_at(&mut self, offset: usize) {
        let off = snap_grapheme_boundary(&self.text, offset.min(self.text.len()));
        let ls = line_start_offset(&self.text, off);
        let le = line_end_offset(&self.text, off);
        self.anchor_utf8 = ls;
        self.caret_utf8 = le;
        self.preferred_x_px = None;
        self.flush_undo_coalesce();
    }

    /// Double-click word selection at `(local_x, local_y)`.
    pub fn double_click_select_word(
        &mut self,
        local_x: f32,
        local_y: f32,
        font_size: f32,
        line_height_mult: f32,
    ) {
        self.font_size = font_size.max(8.0);
        self.line_height = line_height_mult.max(1.0);
        let off = self.hit_test_offset(local_x, local_y + self.scroll_y);
        self.select_word_at(off);
    }

    /// Triple-click line selection at `(local_x, local_y)`.
    pub fn triple_click_select_line(
        &mut self,
        local_x: f32,
        local_y: f32,
        font_size: f32,
        line_height_mult: f32,
    ) {
        self.font_size = font_size.max(8.0);
        self.line_height = line_height_mult.max(1.0);
        let off = self.hit_test_offset(local_x, local_y + self.scroll_y);
        self.select_line_at(off);
    }

    /// Updates continuous mouse-drag selection caret as pointer moves across characters and lines.
    pub fn pointer_drag(&mut self, local_x: f32, local_y: f32) {
        let off = self.hit_test_offset(local_x, local_y + self.scroll_y);
        self.set_selection(self.anchor_utf8, off);
    }

    pub fn hit_test_offset(&self, x_px: f32, y_px: f32) -> usize {
        let lh = (self.font_size * self.line_height).max(10.0);
        let lines = collect_line_ranges(&self.text);
        let line_idx = if y_px <= 0.0 {
            0
        } else {
            ((y_px / lh).floor() as usize).min(lines.len().saturating_sub(1))
        };
        let (ls, le) = lines[line_idx];
        self.line_hit(ls, le, x_px.max(0.0))
    }

    /// Computes full visual geometry (display text with spliced IME preedit, multi-line selection highlight quads,
    /// dotted/accent IME composition underlines, live caret rect, and OS `TextInputAreaRect` for candidate window).
    pub fn compute_visual_layout(
        &self,
        content_rect: [f32; 4],
        font_size: f32,
        line_height_mult: f32,
    ) -> RichTextVisualLayout {
        let fs = font_size.max(8.0);
        let lh = (fs * line_height_mult.max(1.0)).max(10.0);
        let [ox, oy, cw, _ch] = content_rect;
        let (sel_s, sel_e) = self.selection_range();

        // Build display text + visual caret offset + IME span in display string
        let (display_text, vis_caret_utf8, ime_span) = if let Some(ref comp) = self.ime {
            let mut disp = String::with_capacity(self.text.len() + comp.preedit_text.len());
            disp.push_str(&self.text[..sel_s]);
            let ime_start = disp.len();
            disp.push_str(&comp.preedit_text);
            let ime_end = disp.len();
            disp.push_str(&self.text[sel_e..]);
            let c_off = (ime_start + comp.cursor_utf8).min(ime_end);
            (
                disp,
                c_off,
                Some((ime_start, ime_end, comp.cursor_utf8, comp.selection_len)),
            )
        } else {
            (
                self.text.clone(),
                self.caret_utf8.min(self.text.len()),
                None,
            )
        };

        let disp_lines = collect_line_ranges(&display_text);
        let mut selection_rects = Vec::new();
        if self.ime.is_none() && sel_s < sel_e {
            for (li, &(ls, le)) in disp_lines.iter().enumerate() {
                if sel_e <= ls || sel_s > le {
                    continue;
                }
                let seg_s = sel_s.max(ls);
                let seg_e = sel_e.min(le);
                let y = oy + li as f32 * lh - self.scroll_y;
                let line = &display_text[ls..le];
                if self.line_uses_bidi(line) {
                    let mut spans = crate::bidi::visual_selection_ranges(
                        line,
                        self.base_rtl,
                        seg_s.saturating_sub(ls),
                        seg_e.saturating_sub(ls),
                        |a, b| self.width(&display_text, ls + a, ls + b, fs),
                    );
                    if sel_e > le && li + 1 < disp_lines.len() {
                        let line_w = self.width(&display_text, ls, le, fs);
                        let nl_w = fs * 0.45;
                        if self.base_rtl {
                            spans.insert(0, (0.0, nl_w));
                        } else {
                            spans.push((line_w, line_w + nl_w));
                        }
                    }
                    for (rx0, rx1) in spans {
                        let w = rx1 - rx0;
                        if w > 0.5 {
                            selection_rects.push([ox + rx0, y, w, lh]);
                        }
                    }
                } else {
                    let x0 = ox + self.width(&display_text, ls, seg_s, fs);
                    let mut w = self.width(&display_text, seg_s, seg_e, fs);
                    if sel_e > le && li + 1 < disp_lines.len() {
                        w += fs * 0.45; // Visual newline selection indicator
                    }
                    if w > 0.5 {
                        selection_rects.push([x0, y, w, lh]);
                    }
                }
            }
        }

        let caret_line = find_line_for_offset(&disp_lines, vis_caret_utf8);
        let (cls, cle) = disp_lines[caret_line];
        let caret_x_rel = self.caret_visual_x(&display_text, cls, cle, vis_caret_utf8, fs);
        let caret_y = oy + caret_line as f32 * lh - self.scroll_y;
        let caret_rect = [ox + caret_x_rel, caret_y + 1.0, 2.0, (lh - 2.0).max(8.0)];

        let mut ime_underline_segments = Vec::new();
        let mut ime_area_x = ox;
        let mut ime_area_w = cw.max(32.0);
        let mut ime_cursor_off = caret_x_rel;

        if let Some((ime_s, ime_e, cur_rel, sel_len)) = ime_span {
            let line_i = find_line_for_offset(&disp_lines, ime_s);
            let (ls, le) = disp_lines[line_i];
            let clamped_e = ime_e.min(le);
            if clamped_e > ime_s {
                let pre_x0 = if self.line_uses_bidi(&display_text[ls..le]) {
                    let spans = crate::bidi::visual_selection_ranges(
                        &display_text[ls..le],
                        self.base_rtl,
                        ime_s.saturating_sub(ls),
                        clamped_e.saturating_sub(ls),
                        |a, b| self.width(&display_text, ls + a, ls + b, fs),
                    );
                    ox + spans
                        .first()
                        .map(|s| s.0)
                        .unwrap_or_else(|| self.caret_visual_x(&display_text, ls, le, ime_s, fs))
                } else {
                    ox + self.width(&display_text, ls, ime_s, fs)
                };
                let pre_w = self.width(&display_text, ime_s, clamped_e, fs).max(4.0);
                let ul_y = oy + (line_i as f32 + 1.0) * lh - self.scroll_y - 2.5;

                // Dotted pre-edit underline across entire CJK composition span
                let dash_w = 4.0f32;
                let gap_w = 2.5f32;
                let mut dx = 0.0f32;
                while dx < pre_w {
                    let seg_w = (pre_w - dx).min(dash_w);
                    ime_underline_segments.push(ImeUnderlineSegment {
                        rect: [pre_x0 + dx, ul_y, seg_w, 1.5],
                        is_target_clause: false,
                    });
                    dx += dash_w + gap_w;
                }

                // Highlighted target conversion clause underline
                if sel_len > 0 {
                    let ts = (ime_s + cur_rel).min(clamped_e);
                    let te = (ts + sel_len).min(clamped_e);
                    if te > ts {
                        let tx0 = ox + self.width(&display_text, ls, ts, fs);
                        let tw = self.width(&display_text, ts, te, fs).max(4.0);
                        ime_underline_segments.push(ImeUnderlineSegment {
                            rect: [tx0, ul_y - 0.5, tw, 2.6],
                            is_target_clause: true,
                        });
                    }
                }

                ime_area_x = pre_x0;
                ime_area_w = pre_w.max(24.0);
                ime_cursor_off = (ox + caret_x_rel - pre_x0).max(0.0);
            }
        }

        let ime_input_area = TextInputAreaRect::new(ime_area_x, caret_y, ime_area_w, lh);

        RichTextVisualLayout {
            display_text,
            caret_rect,
            ime_input_area,
            ime_cursor_offset_dp: ime_cursor_off,
            selection_rects,
            ime_underline_segments,
            line_count: disp_lines.len(),
            total_height: disp_lines.len() as f32 * lh,
        }
    }
}

fn normalize_newlines(raw: &str, multiline: bool) -> String {
    let unified = raw.replace("\r\n", "\n").replace('\r', "\n");
    if multiline {
        unified
    } else {
        unified.replace('\n', " ")
    }
}

fn snap_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn has_zero_fallback_advance(ch: char) -> bool {
    let u = ch as u32;
    matches!(
        u,
        0x0300..=0x036F // Combining Diacritical Marks
        | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF
        | 0x20D0..=0x20FF
        | 0xFE00..=0xFE0F // Variation Selectors
        | 0xFE20..=0xFE2F
        | 0x200D          // Zero-Width Joiner
        | 0x1F3FB..=0x1F3FF // Emoji Skin Tone Modifiers
    )
}

/// Immediate extended grapheme boundary strictly before the byte offset.
pub fn prev_grapheme_boundary(s: &str, offset: usize) -> usize {
    let pos = s.ceil_char_boundary(offset.min(s.len()));
    GraphemeCursor::new(pos, s.len(), true)
        .prev_boundary(s, 0)
        .expect("complete UTF-8 text")
        .unwrap_or(0)
}

/// Immediate extended grapheme boundary strictly after the byte offset.
pub fn next_grapheme_boundary(s: &str, offset: usize) -> usize {
    let pos = s.floor_char_boundary(offset.min(s.len()));
    GraphemeCursor::new(pos, s.len(), true)
        .next_boundary(s, 0)
        .expect("complete UTF-8 text")
        .unwrap_or(s.len())
}

fn snap_grapheme_boundary(s: &str, offset: usize) -> usize {
    let pos = s.floor_char_boundary(offset.min(s.len()));
    let mut cursor = GraphemeCursor::new(pos, s.len(), true);
    if cursor.is_boundary(s, 0).expect("complete UTF-8 text") {
        pos
    } else {
        cursor
            .prev_boundary(s, 0)
            .expect("complete UTF-8 text")
            .unwrap_or(0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WordCharClass {
    Whitespace,
    AsciiWord,
    Cjk,
    Punct,
}

fn classify_word_char(ch: char) -> WordCharClass {
    if ch.is_whitespace() {
        WordCharClass::Whitespace
    } else if ch.is_ascii_alphanumeric() || ch == '_' {
        WordCharClass::AsciiWord
    } else if ('\u{2E80}'..='\u{9FFF}').contains(&ch)
        || ('\u{AC00}'..='\u{D7AF}').contains(&ch)
        || ('\u{F900}'..='\u{FAFF}').contains(&ch)
    {
        WordCharClass::Cjk
    } else {
        WordCharClass::Punct
    }
}

// Keep the editor's whitespace/word/punctuation shortcut policy, applied to whole clusters.
fn word_run_edge<'a>(clusters: impl Iterator<Item = (usize, &'a str)>, end: usize) -> usize {
    let mut classes = clusters
        .map(|(i, g)| (i, classify_word_char(g.chars().next().unwrap())))
        .skip_while(|(_, class)| *class == WordCharClass::Whitespace);
    let Some((_, first)) = classes.next() else {
        return end;
    };
    classes
        .find(|(_, class)| *class != first)
        .map_or(end, |(i, _)| i)
}

pub fn prev_word_boundary(s: &str, offset: usize) -> usize {
    let cur = snap_grapheme_boundary(s, offset);
    word_run_edge(
        s[..cur]
            .grapheme_indices(true)
            .rev()
            .map(|(i, g)| (i + g.len(), g)),
        0,
    )
}

pub fn next_word_boundary(s: &str, offset: usize) -> usize {
    let cur = snap_grapheme_boundary(s, offset);
    word_run_edge(
        s[cur..].grapheme_indices(true).map(|(i, g)| (cur + i, g)),
        s.len(),
    )
}

fn line_start_offset(s: &str, offset: usize) -> usize {
    let cur = snap_char_boundary(s, offset);
    s[..cur].rfind('\n').map(|p| p + 1).unwrap_or(0)
}

fn line_end_offset(s: &str, offset: usize) -> usize {
    let cur = snap_char_boundary(s, offset);
    s[cur..].find('\n').map(|p| cur + p).unwrap_or(s.len())
}

pub(crate) fn collect_line_ranges(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        if ch == '\n' {
            out.push((start, idx));
            start = idx + 1;
        }
    }
    out.push((start, s.len()));
    out
}

pub(crate) fn find_line_for_offset(lines: &[(usize, usize)], offset: usize) -> usize {
    for (i, &(ls, le)) in lines.iter().enumerate() {
        if offset >= ls && offset <= le {
            return i;
        }
    }
    lines.len().saturating_sub(1)
}

pub(crate) fn measure_slice_px(slice: &str, font_size: f32) -> f32 {
    slice
        .chars()
        .filter(|&c| !has_zero_fallback_advance(c))
        .map(|c| rh_text::estimate_fallback_char_advance_px(c, font_size))
        .sum()
}

pub(crate) fn hit_test_line_x(line: &str, target_x: f32, font_size: f32) -> usize {
    let mut acc = 0.0f32;
    for (pos, cluster) in line.grapheme_indices(true) {
        let adv = measure_slice_px(cluster, font_size);
        if target_x < acc + adv * 0.5 {
            return pos;
        }
        acc += adv;
    }
    line.len()
}

#[cfg(test)]
mod bidi_editor_tests {
    use super::*;

    #[test]
    fn rich_text_editor_bidi_caret_visual_nav_and_disjoint_selection_rects() {
        let clipboard = MemoryClipboardProvider::new();

        // 1. RTL paragraph with embedded LTR + digits: "مرحبا RHEngine 123 عالم"
        let rtl_text = "مرحبا RHEngine 123 عالم";
        let mut ed = RichTextEditor::with_text("ar_field", false, rtl_text);
        ed.set_base_rtl(true);
        assert!(ed.base_rtl());

        let content_rect = [20.0, 10.0, 420.0, 32.0];
        ed.set_selection(0, 0);
        let vis_start = ed.compute_visual_layout(content_rect, 15.0, 1.35);
        ed.set_selection(rtl_text.len(), rtl_text.len());
        let vis_end = ed.compute_visual_layout(content_rect, 15.0, 1.35);
        // Logical start (0) must sit visually RIGHT of logical end (len) in an RTL paragraph!
        assert!(
            vis_start.caret_rect[0] > vis_end.caret_rect[0] + 50.0,
            "RTL caret at byte 0 ({}) must be to the right of byte len ({})",
            vis_start.caret_rect[0],
            vis_end.caret_rect[0]
        );
        assert!(
            (vis_start.ime_cursor_offset_dp - (vis_start.caret_rect[0] - content_rect[0])).abs()
                < 0.01
        );

        // Press Left from logical 0 -> visually moves leftward step-by-step across RTL -> LTR -> RTL runs
        ed.set_selection(0, 0);
        let mut prev_x = ed
            .compute_visual_layout(content_rect, 15.0, 1.35)
            .caret_rect[0];
        let mut steps = 0usize;
        while steps < 40 {
            let before = ed.caret_utf8();
            ed.handle_key(EditorNavKey::Left, TextEditModifiers::default(), &clipboard);
            let after = ed.caret_utf8();
            if after == before {
                break;
            }
            let cur_x = ed
                .compute_visual_layout(content_rect, 15.0, 1.35)
                .caret_rect[0];
            assert!(
                cur_x <= prev_x + 0.01,
                "EditorNavKey::Left must move visual caret leftward: prev_x={prev_x} cur_x={cur_x} (before={before} after={after})"
            );
            prev_x = cur_x;
            steps += 1;
        }
        assert_eq!(ed.caret_utf8(), rtl_text.len());
        assert!(steps >= 15);

        // 2. LTR paragraph with embedded RTL + digits: "Hello مرحبا 2026"
        // Selecting logical bytes crossing LTR/RTL boundary MUST produce 2 disjoint selection rects!
        let mixed = "Hello مرحبا 2026";
        let mut ed2 = RichTextEditor::with_text("mixed_field", false, mixed);
        ed2.set_base_rtl(false);
        ed2.set_selection(2, "Hello مرح".len());
        let vis_sel = ed2.compute_visual_layout(content_rect, 15.0, 1.35);
        assert_eq!(
            vis_sel.selection_rects.len(),
            2,
            "Mixed BiDi selection across LTR/RTL run boundary must emit 2 disjoint visual rects, got {:?}",
            vis_sel.selection_rects
        );
        // The two selection rects must be separated horizontally by the unselected "2026" run
        let r0 = vis_sel.selection_rects[0];
        let r1 = vis_sel.selection_rects[1];
        assert!(
            r0[0] + r0[2] < r1[0] - 10.0,
            "Disjoint BiDi selection rects must leave unselected gap: r0={r0:?} r1={r1:?}"
        );

        // 3. Pure LTR text regression check: normal Left/Right & single contiguous selection rect
        let mut ltr = RichTextEditor::with_text("ltr_field", false, "Hello World");
        ltr.set_selection(0, 0);
        ltr.handle_key(
            EditorNavKey::Right,
            TextEditModifiers::default(),
            &clipboard,
        );
        assert_eq!(ltr.caret_utf8(), 1);
        ltr.set_selection(2, 7);
        let vis_ltr = ltr.compute_visual_layout(content_rect, 15.0, 1.35);
        assert_eq!(vis_ltr.selection_rects.len(), 1);
    }
}
#[cfg(test)]
mod edit_transactions {
    use super::*;
    #[test]
    fn composition_is_atomic_and_host_replacement_forgets_history() {
        let mut ed = RichTextEditor::with_text("message", false, "a👩🏽‍💻b");
        ed.set_selection(ed.text().len() - 1, 1);
        ed.set_ime_composition(ImeCompositionEvent::new("e\u{301}中", 1, 2));
        let pre = ed.ime_composition().unwrap();
        assert_eq!((pre.cursor_utf8, pre.selection_len), (0, 3));
        assert!(!ed.handle_key(
            EditorNavKey::Backspace,
            Default::default(),
            &MemoryClipboardProvider::new()
        ));
        assert_eq!(ed.selected_text(), "👩🏽‍💻");
        ed.commit_ime_text("中文");
        assert_eq!(ed.text(), "a中文b");
        assert!(ed.undo());
        assert_eq!(ed.selected_text(), "👩🏽‍💻");
        assert_eq!(ed.caret_utf8(), 1);
        assert!(ed.redo());
        ed.set_text_silent("a中文b");
        assert_eq!(ed.undo_depth(), 1);
        ed.set_ime_composition(ImeCompositionEvent::new("に", 0, 0));
        ed.set_text_silent("different field");
        assert!(ed.ime_composition().is_none());
        assert!(!ed.undo() && !ed.redo());
    }
    #[test]
    fn paste_delete_and_cancel_preserve_clusters() {
        let mut ed = RichTextEditor::with_text("note", true, "A🇨🇳Z");
        let clip = MemoryClipboardProvider::new();
        ed.set_selection(1, ed.text().len() - 1);
        ed.cut(&clip).unwrap();
        assert_eq!(ed.text(), "AZ");
        ed.paste(&clip).unwrap();
        ed.set_ime_composition(ImeCompositionEvent::new("候选", 0, 0));
        ed.clear_ime_composition();
        assert_eq!(ed.undo_depth(), 2);
        assert!(ed.handle_key(EditorNavKey::Backspace, Default::default(), &clip));
        assert_eq!(ed.text(), "AZ");
        assert!(ed.undo());
        assert_eq!(ed.text(), "A🇨🇳Z");
        ed.insert_text("a");
        assert!(!ed.redo());
    }
}
