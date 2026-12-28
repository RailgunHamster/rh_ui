//! `<CodeEditor>` — Syntax-Highlighted Code Editor (`M17.01`, `M17.02`).
//!
//! Features:
//! - Line numbers gutter + collapsible fold gutter (`{ ... }` / `<Tag>...</Tag>` / `#region`)
//! - Fast single-pass tokenizer for Slang/HLSL, C#, XML (`.rhui`), and CSS (`.rhss`)
//! - Matching `()[]{}` bracket highlight
//! - Integrated Find & Replace overlay (`Ctrl+F` / `Ctrl+H`)
//! - `Tab` / `Shift+Tab` smart indentation (4 spaces)
//! - Diagnostic red/yellow underline squiggles (`{ line, col_start, col_end, severity, message }`)
//!   with hover tooltip & clickable gutter/diagnostics.

use crate::display::ClipboardProvider;
use crate::editor_widgets::{push_aa_segment, push_solid_vector_quad};
use crate::rhmotion::UiVectorVertex;
use crate::rich_text_editor::{RichTextEditor, collect_line_ranges};
use crate::widget_theme::CodeEditorTheme;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CodeLanguage {
    Slang,
    Hlsl,
    CSharp,
    Xml,
    Css,
    #[default]
    PlainText,
}

impl CodeLanguage {
    pub fn from_attr(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "slang" => Self::Slang,
            "hlsl" | "glsl" => Self::Hlsl,
            "csharp" | "cs" | "c#" => Self::CSharp,
            "xml" | "rhui" | "html" => Self::Xml,
            "css" | "rhss" => Self::Css,
            _ => Self::PlainText,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeTokenKind {
    Plain,
    Keyword,
    Type,
    String,
    Number,
    Comment,
    Operator,
    Attribute,
    Tag,
    Function,
}

impl CodeTokenKind {
    pub fn color(self, dark_theme: bool) -> [f32; 4] {
        self.color_themed(&CodeEditorTheme::from_dark(dark_theme))
    }

    pub fn color_themed(self, theme: &CodeEditorTheme) -> [f32; 4] {
        match self {
            Self::Plain => theme.plain,
            Self::Keyword => theme.keyword,
            Self::Type => theme.ty,
            Self::String => theme.string,
            Self::Number => theme.number,
            Self::Comment => theme.comment,
            Self::Operator => theme.operator,
            Self::Attribute => theme.attribute,
            Self::Tag => theme.tag,
            Self::Function => theme.function,
        }
    }

    pub fn hex_rgb(self, dark_theme: bool) -> String {
        self.hex_rgb_themed(&CodeEditorTheme::from_dark(dark_theme))
    }

    pub fn hex_rgb_themed(self, theme: &CodeEditorTheme) -> String {
        let c = self.color_themed(theme);
        format!(
            "#{:02X}{:02X}{:02X}",
            (c[0] * 255.0).round() as u8,
            (c[1] * 255.0).round() as u8,
            (c[2] * 255.0).round() as u8
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeToken {
    pub start_utf8: usize,
    pub end_utf8: usize,
    pub kind: CodeTokenKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CodeDiagnosticSeverity {
    #[default]
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeDiagnostic {
    pub line: usize,
    pub col_start: usize,
    pub col_end: usize,
    #[serde(default)]
    pub severity: CodeDiagnosticSeverity,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CodeEditorState {
    pub id: String,
    pub language: CodeLanguage,
    pub editor: RichTextEditor,
    #[serde(default)]
    pub diagnostics: Vec<CodeDiagnostic>,
    #[serde(default)]
    pub folded_lines: HashSet<usize>,
    #[serde(default)]
    pub find_open: bool,
    #[serde(default)]
    pub replace_open: bool,
    #[serde(default)]
    pub find_query: String,
    #[serde(default)]
    pub replace_query: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub active_match_index: usize,
}

impl CodeEditorState {
    pub fn new(id: impl Into<String>, language: CodeLanguage, text: &str) -> Self {
        let id_s = id.into();
        let mut ed = RichTextEditor::with_text(id_s.clone(), true, text);
        ed.font_size = 13.0;
        ed.line_height = 1.4;
        Self {
            id: id_s,
            language,
            editor: ed,
            diagnostics: Vec::new(),
            folded_lines: HashSet::new(),
            find_open: false,
            replace_open: false,
            find_query: String::new(),
            replace_query: String::new(),
            case_sensitive: false,
            active_match_index: 0,
        }
    }

    pub fn gutter_width(&self, rect_w: f32) -> f32 {
        let line_cnt = self.editor.text().lines().count().max(1);
        let digits = ((line_cnt as f32).log10().floor() as usize + 1).max(2);
        let w = 22.0 + digits as f32 * 8.5 + 14.0;
        w.min((rect_w * 0.35).max(36.0))
    }

    pub fn set_diagnostics_json(&mut self, json_str: &str) -> Result<(), String> {
        let diags: Vec<CodeDiagnostic> =
            serde_json::from_str(json_str).map_err(|e| e.to_string())?;
        self.diagnostics = diags;
        Ok(())
    }

    pub fn fold_regions(&self) -> Vec<(usize, usize)> {
        let lines: Vec<&str> = self.editor.text().split('\n').collect();
        let mut regions = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        for (idx, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("#region") {
                stack.push(idx);
                continue;
            }
            if trimmed.starts_with("#endregion") {
                if let Some(start) = stack.pop() {
                    if idx > start {
                        regions.push((start, idx));
                    }
                }
                continue;
            }
            for ch in line.chars() {
                if ch == '{' {
                    stack.push(idx);
                } else if ch == '}' {
                    if let Some(start) = stack.pop() {
                        if idx > start {
                            regions.push((start, idx));
                        }
                    }
                }
            }
        }
        regions
    }

    pub fn toggle_fold(&mut self, line_idx: usize) -> bool {
        if self.folded_lines.contains(&line_idx) {
            self.folded_lines.remove(&line_idx);
            true
        } else if self.fold_regions().iter().any(|&(s, _)| s == line_idx) {
            self.folded_lines.insert(line_idx);
            true
        } else {
            false
        }
    }

    pub fn visible_line_indices(&self) -> Vec<usize> {
        let regions = self.fold_regions();
        let line_cnt = self.editor.text().split('\n').count().max(1);
        let mut hidden = vec![false; line_cnt];
        for (start, end) in regions {
            if self.folded_lines.contains(&start) {
                for l in (start + 1)..=end.min(line_cnt - 1) {
                    hidden[l] = true;
                }
            }
        }
        (0..line_cnt).filter(|&i| !hidden[i]).collect()
    }

    pub fn find_matching_bracket(&self) -> Option<(usize, usize)> {
        let text = self.editor.text();
        let bytes = text.as_bytes();
        if bytes.is_empty() {
            return None;
        }
        let caret = self.editor.caret_utf8().min(bytes.len());
        let check_pos = if caret < bytes.len() && is_bracket(bytes[caret]) {
            caret
        } else if caret > 0 && is_bracket(bytes[caret - 1]) {
            caret - 1
        } else {
            return None;
        };
        let b = bytes[check_pos];
        let (target, dir): (u8, isize) = match b {
            b'(' => (b')', 1),
            b'[' => (b']', 1),
            b'{' => (b'}', 1),
            b')' => (b'(', -1),
            b']' => (b'[', -1),
            b'}' => (b'{', -1),
            _ => return None,
        };
        let mut depth = 0i32;
        let mut pos = check_pos as isize;
        while pos >= 0 && (pos as usize) < bytes.len() {
            let cur = bytes[pos as usize];
            if cur == b {
                depth += 1;
            } else if cur == target {
                depth -= 1;
                if depth == 0 {
                    return Some((check_pos, pos as usize));
                }
            }
            pos += dir;
        }
        None
    }

    pub fn open_find(&mut self) {
        self.find_open = true;
        if self.editor.has_selection() {
            let sel = self.editor.selected_text().to_string();
            if !sel.contains('\n') {
                self.find_query = sel;
            }
        }
    }

    pub fn open_replace(&mut self) {
        self.open_find();
        self.replace_open = true;
    }

    pub fn close_find(&mut self) {
        self.find_open = false;
        self.replace_open = false;
    }

    pub fn find_matches(&self) -> Vec<(usize, usize)> {
        if self.find_query.is_empty() {
            return Vec::new();
        }
        let text = self.editor.text();
        if self.case_sensitive || (text.is_ascii() && self.find_query.is_ascii()) {
            let query = if self.case_sensitive {
                self.find_query.clone()
            } else {
                self.find_query.to_ascii_lowercase()
            };
            let ascii;
            let hay = if self.case_sensitive {
                text
            } else {
                ascii = text.to_ascii_lowercase();
                &ascii
            };
            return hay
                .match_indices(&query)
                .map(|(pos, m)| (pos, pos + m.len()))
                .collect();
        }
        // Track source boundaries. A lowercase mapping can expand (İ) or shrink (K).
        let mut folded = String::new();
        let mut offsets = Vec::new();
        for (pos, ch) in text.char_indices() {
            offsets.push((folded.len(), pos));
            folded.extend(ch.to_lowercase());
        }
        offsets.push((folded.len(), text.len()));
        let query = self
            .find_query
            .chars()
            .flat_map(char::to_lowercase)
            .collect::<String>();
        let original = |i| {
            offsets
                .binary_search_by_key(&i, |p| p.0)
                .ok()
                .map(|j| offsets[j].1)
        };
        folded
            .match_indices(&query)
            .filter_map(|(s, m)| Some((original(s)?, original(s + m.len())?)))
            .collect()
    }

    pub fn find_next(&mut self) -> Option<(usize, usize)> {
        let matches = self.find_matches();
        if matches.is_empty() {
            return None;
        }
        let caret = self.editor.caret_utf8();
        let idx = matches.iter().position(|&(s, _)| s >= caret).unwrap_or(0);
        self.active_match_index = idx;
        let (s, e) = matches[idx];
        self.editor.set_selection(s, e);
        Some((s, e))
    }

    pub fn find_prev(&mut self) -> Option<(usize, usize)> {
        let matches = self.find_matches();
        if matches.is_empty() {
            return None;
        }
        let (sel_s, _) = self.editor.selection_range();
        let idx = matches
            .iter()
            .rposition(|&(s, _)| s < sel_s)
            .unwrap_or(matches.len() - 1);
        self.active_match_index = idx;
        let (s, e) = matches[idx];
        self.editor.set_selection(s, e);
        Some((s, e))
    }

    pub fn replace_current(&mut self) -> bool {
        let matches = self.find_matches();
        if matches.is_empty() {
            return false;
        }
        let cur_sel = self.editor.selection_range();
        let target = matches
            .iter()
            .copied()
            .find(|&m| m == cur_sel)
            .or_else(|| self.find_next());
        let Some((s, e)) = target else {
            return false;
        };
        let mut full = self.editor.text().to_string();
        full.replace_range(s..e, &self.replace_query);
        self.editor.replace_document(&full);
        let new_caret = s + self.replace_query.len();
        self.editor.set_selection(new_caret, new_caret);
        let _ = self.find_next();
        true
    }

    pub fn replace_all(&mut self) -> usize {
        let matches = self.find_matches();
        if matches.is_empty() {
            return 0;
        }
        let count = matches.len();
        let mut full = self.editor.text().to_string();
        for &(s, e) in matches.iter().rev() {
            full.replace_range(s..e, &self.replace_query);
        }
        self.editor.replace_document(&full);
        count
    }

    /// Smart indentation on `Tab` / `Shift+Tab` across current line or multi-line selection.
    pub fn indent_selection_or_caret(&mut self, unindent: bool) -> bool {
        let (sel_s, sel_e) = self.editor.selection_range();
        let text = self.editor.text().to_string();
        let lines = collect_line_ranges(&text);
        if !unindent && sel_s == sel_e {
            self.editor.insert_text("    ");
            return true;
        }
        let mut new_text = String::with_capacity(text.len() + 32);
        let mut delta_start = 0isize;
        let mut delta_end = 0isize;
        let mut changed = false;
        for (li, &(ls, le)) in lines.iter().enumerate() {
            let line = &text[ls..le];
            let touches = (ls..=le).contains(&sel_s)
                || (ls..=le).contains(&sel_e)
                || (ls >= sel_s && le <= sel_e);
            if touches {
                if unindent {
                    let remove_cnt = line.bytes().take(4).take_while(|&b| b == b' ').count();
                    let remove_cnt = if remove_cnt == 0 && line.starts_with('\t') {
                        1
                    } else {
                        remove_cnt
                    };
                    if remove_cnt > 0 {
                        changed = true;
                        new_text.push_str(&line[remove_cnt..]);
                        if ls <= sel_s {
                            delta_start -= remove_cnt as isize;
                        }
                        if ls <= sel_e {
                            delta_end -= remove_cnt as isize;
                        }
                    } else {
                        new_text.push_str(line);
                    }
                } else {
                    changed = true;
                    new_text.push_str("    ");
                    new_text.push_str(line);
                    if ls <= sel_s {
                        delta_start += 4;
                    }
                    if ls <= sel_e {
                        delta_end += 4;
                    }
                }
            } else {
                new_text.push_str(line);
            }
            if li + 1 < lines.len() {
                new_text.push('\n');
            }
        }
        if !changed {
            return false;
        }
        self.editor.replace_document(&new_text);
        let ns = (sel_s as isize + delta_start).max(0) as usize;
        let ne = (sel_e as isize + delta_end).max(0) as usize;
        self.editor.set_selection(ns, ne);
        true
    }

    pub fn handle_key_combo(&mut self, combo: &str, clipboard: &dyn ClipboardProvider) -> bool {
        let low = combo.trim().to_ascii_lowercase();
        match low.as_str() {
            "ctrl+f" | "cmd+f" => {
                self.open_find();
                true
            }
            "ctrl+h" | "cmd+h" => {
                self.open_replace();
                true
            }
            "esc" | "escape" if self.find_open => {
                self.close_find();
                true
            }
            "tab" => self.indent_selection_or_caret(false),
            "shift+tab" => self.indent_selection_or_caret(true),
            "f3" => self.find_next().is_some(),
            "shift+f3" => self.find_prev().is_some(),
            _ => self.editor.handle_key_combo(combo, clipboard),
        }
    }

    pub fn diagnostic_at_point(&self, rect: [f32; 4], px: f32, py: f32) -> Option<&CodeDiagnostic> {
        let gw = self.gutter_width(rect[2]);
        let lh = (self.editor.font_size * self.editor.line_height).max(12.0);
        let char_w = (self.editor.font_size * 0.56).max(6.0);
        let vis_lines = self.visible_line_indices();
        let rel_y = py - rect[1] - 4.0 + self.editor.scroll_y;
        if rel_y < 0.0 {
            return None;
        }
        let vis_row = (rel_y / lh).floor() as usize;
        let line_0 = *vis_lines.get(vis_row)?;
        let col = if px <= rect[0] + gw {
            None
        } else {
            Some(((px - (rect[0] + gw + 6.0)) / char_w).floor().max(0.0) as usize)
        };
        self.diagnostics.iter().find(|d| {
            let d_line0 = d.line.saturating_sub(1);
            if d_line0 != line_0 {
                return false;
            }
            match col {
                None => true, // Hovering/clicking gutter matches line diagnostic!
                Some(c) => {
                    let c0 = d.col_start.saturating_sub(1);
                    let c1 = d.col_end.max(c0 + 1);
                    c >= c0 && c <= c1
                }
            }
        })
    }

    /// Tokenizes every line in `editor.text()` preserving multi-line `/* ... */` block comment state.
    pub fn tokenize_all_lines(&self) -> Vec<Vec<CodeToken>> {
        let mut in_block = false;
        self.editor
            .text()
            .split('\n')
            .map(|line| tokenize_line(self.language, line, &mut in_block))
            .collect()
    }

    /// Formats one line into `<color=#RRGGBB>...</color>` rich-text markup safely escaping `<` / `>` / `&`.
    pub fn format_line_markup(line: &str, tokens: &[CodeToken], dark_theme: bool) -> String {
        Self::format_line_markup_themed(line, tokens, &CodeEditorTheme::from_dark(dark_theme))
    }

    /// Formats one line into `<color=#RRGGBB>...</color>` rich-text markup using a scoped [`CodeEditorTheme`].
    pub fn format_line_markup_themed(
        line: &str,
        tokens: &[CodeToken],
        theme: &CodeEditorTheme,
    ) -> String {
        if tokens.is_empty() {
            return escape_rich_text(line);
        }
        let mut out = String::with_capacity(line.len() + tokens.len() * 24);
        let mut cursor = 0usize;
        for tok in tokens {
            if tok.start_utf8 > cursor {
                out.push_str(&escape_rich_text(&line[cursor..tok.start_utf8]));
            }
            let slice = &line[tok.start_utf8..tok.end_utf8];
            let hex = tok.kind.hex_rgb_themed(theme);
            out.push_str("<color=");
            out.push_str(&hex);
            out.push('>');
            out.push_str(&escape_rich_text(slice));
            out.push_str("</color>");
            cursor = tok.end_utf8;
        }
        if cursor < line.len() {
            out.push_str(&escape_rich_text(&line[cursor..]));
        }
        out
    }

    pub fn build_vector_geometry(
        &self,
        rect: [f32; 4],
        dark_theme: bool,
        verts: &mut Vec<UiVectorVertex>,
    ) {
        self.build_vector_geometry_themed(rect, &CodeEditorTheme::from_dark(dark_theme), verts);
    }

    pub fn build_vector_geometry_themed(
        &self,
        rect: [f32; 4],
        theme: &CodeEditorTheme,
        verts: &mut Vec<UiVectorVertex>,
    ) {
        let [rx, ry, rw, rh] = rect;
        let gw = self.gutter_width(rw);
        let bg_col = theme.bg;
        let gutter_col = theme.gutter_bg;
        let is_dark = (theme.bg[0] * 0.299 + theme.bg[1] * 0.587 + theme.bg[2] * 0.114) < 0.45;
        let sep_col = if is_dark {
            [1.0, 1.0, 1.0, 0.10]
        } else {
            [0.1, 0.14, 0.22, 0.14]
        };

        push_solid_vector_quad(verts, rect, bg_col, 0.0);
        push_solid_vector_quad(verts, [rx, ry, gw, rh], gutter_col, 0.0);
        push_aa_segment(
            verts,
            [rx + gw, ry],
            [rx + gw, ry + rh],
            0.5,
            0.5,
            sep_col,
            0.0,
        );

        let fs = self.editor.font_size.max(10.0);
        let lh = (fs * self.editor.line_height).max(12.0);
        let char_w = fs * 0.56;
        let code_x = rx + gw + 6.0;
        let vis_lines = self.visible_line_indices();

        // Highlight matching brackets
        if let Some((b0, b1)) = self.find_matching_bracket() {
            let line_ranges = collect_line_ranges(self.editor.text());
            for boff in [b0, b1] {
                if let Some((li, &(ls, _))) = line_ranges
                    .iter()
                    .enumerate()
                    .find(|&(_, &(s, e))| boff >= s && boff <= e)
                {
                    if let Some(vis_row) = vis_lines.iter().position(|&l| l == li) {
                        let col = self.editor.text()[ls..boff].chars().count();
                        let bx = code_x + col as f32 * char_w;
                        let by = ry + 4.0 + vis_row as f32 * lh - self.editor.scroll_y;
                        let bracket_col = [
                            theme.selection[0],
                            theme.selection[1],
                            theme.selection[2],
                            (theme.selection[3] * 0.7).clamp(0.18, 0.45),
                        ];
                        push_solid_vector_quad(
                            verts,
                            [bx, by, char_w.max(6.0), lh],
                            bracket_col,
                            0.0,
                        );
                    }
                }
            }
        }

        // Render diagnostic underline squiggles
        for diag in &self.diagnostics {
            let d_line0 = diag.line.saturating_sub(1);
            let Some(vis_row) = vis_lines.iter().position(|&l| l == d_line0) else {
                continue;
            };
            let sy = ry + 4.0 + (vis_row as f32 + 1.0) * lh - self.editor.scroll_y - 2.0;
            if sy < ry || sy > ry + rh {
                continue;
            }
            let c0 = diag.col_start.saturating_sub(1);
            let c1 = diag.col_end.max(c0 + 1);
            let x0 = code_x + c0 as f32 * char_w;
            let x1 = code_x + c1 as f32 * char_w;
            let scol = match diag.severity {
                CodeDiagnosticSeverity::Error => [0.95, 0.28, 0.30, 0.96],
                CodeDiagnosticSeverity::Warning => [0.96, 0.76, 0.22, 0.96],
                CodeDiagnosticSeverity::Info => [0.32, 0.72, 0.98, 0.92],
            };
            let mut sx = x0;
            let step = 3.5f32;
            let mut up = true;
            while sx < x1 {
                let nx = (sx + step).min(x1);
                let y0 = if up { sy - 1.5 } else { sy + 1.5 };
                let y1 = if up { sy + 1.5 } else { sy - 1.5 };
                push_aa_segment(verts, [sx, y0], [nx, y1], 0.75, 0.5, scol, 0.15);
                sx = nx;
                up = !up;
            }
        }

        // Find & Replace overlay card top-right
        if self.find_open {
            let ow = (rw * 0.42).clamp(180.0, 290.0);
            let oh = if self.replace_open { 54.0 } else { 30.0 };
            let ox = rx + rw - ow - 12.0;
            let oy = ry + 6.0;
            push_solid_vector_quad(verts, [ox, oy, ow, oh], [0.14, 0.17, 0.23, 0.97], 0.0);
            let ob = [0.23, 0.51, 0.97, 0.65];
            push_aa_segment(verts, [ox, oy], [ox + ow, oy], 0.7, 0.5, ob, 0.0);
            push_aa_segment(verts, [ox + ow, oy], [ox + ow, oy + oh], 0.7, 0.5, ob, 0.0);
            push_aa_segment(verts, [ox + ow, oy + oh], [ox, oy + oh], 0.7, 0.5, ob, 0.0);
            push_aa_segment(verts, [ox, oy + oh], [ox, oy], 0.7, 0.5, ob, 0.0);
        }
    }
}

fn is_bracket(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'[' | b']' | b'{' | b'}')
}

fn escape_rich_text(s: &str) -> String {
    if !s.contains('<') && !s.contains('>') && !s.contains('&') {
        return s.to_string();
    }
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Fast single-pass tokenizer for Slang/HLSL, C#, XML (`.rhui`), and CSS (`.rhss`).
pub fn tokenize_line(
    lang: CodeLanguage,
    line: &str,
    in_block_comment: &mut bool,
) -> Vec<CodeToken> {
    if lang == CodeLanguage::PlainText || line.is_empty() {
        return Vec::new();
    }
    if lang == CodeLanguage::Xml {
        return tokenize_xml_line(line, in_block_comment);
    }
    if lang == CodeLanguage::Css {
        return tokenize_css_line(line, in_block_comment);
    }

    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;

    while i < n {
        if *in_block_comment {
            if let Some(end_rel) = line[i..].find("*/") {
                let end = i + end_rel + 2;
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: end,
                    kind: CodeTokenKind::Comment,
                });
                *in_block_comment = false;
                i = end;
                continue;
            } else {
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: n,
                    kind: CodeTokenKind::Comment,
                });
                break;
            }
        }

        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment
        if i + 1 < n && b == b'/' && bytes[i + 1] == b'/' {
            tokens.push(CodeToken {
                start_utf8: i,
                end_utf8: n,
                kind: CodeTokenKind::Comment,
            });
            break;
        }
        // Block comment start
        if i + 1 < n && b == b'/' && bytes[i + 1] == b'*' {
            if let Some(end_rel) = line[i + 2..].find("*/") {
                let end = i + 2 + end_rel + 2;
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: end,
                    kind: CodeTokenKind::Comment,
                });
                i = end;
            } else {
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: n,
                    kind: CodeTokenKind::Comment,
                });
                *in_block_comment = true;
                break;
            }
            continue;
        }
        // Preprocessor / Attributes (`#include`, `[Attribute]`)
        if b == b'#' {
            let start = i;
            i += 1;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(CodeToken {
                start_utf8: start,
                end_utf8: i,
                kind: CodeTokenKind::Attribute,
            });
            continue;
        }
        // Strings & char literals
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' && i + 1 < n {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push(CodeToken {
                start_utf8: start,
                end_utf8: i,
                kind: CodeTokenKind::String,
            });
            continue;
        }
        // Numbers
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < n
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            tokens.push(CodeToken {
                start_utf8: start,
                end_utf8: i,
                kind: CodeTokenKind::Number,
            });
            continue;
        }
        // Identifiers / Keywords / Types / Function calls
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &line[start..i];
            let kind = if is_keyword(lang, ident) {
                CodeTokenKind::Keyword
            } else if is_builtin_type(lang, ident) {
                CodeTokenKind::Type
            } else if i < n && bytes[i] == b'(' {
                CodeTokenKind::Function
            } else {
                CodeTokenKind::Plain
            };
            if kind != CodeTokenKind::Plain {
                tokens.push(CodeToken {
                    start_utf8: start,
                    end_utf8: i,
                    kind,
                });
            }
            continue;
        }
        // Operators / punctuation
        if matches!(
            b,
            b'+' | b'-' | b'*' | b'/' | b'=' | b'<' | b'>' | b'!' | b'&' | b'|' | b'^' | b':'
        ) {
            tokens.push(CodeToken {
                start_utf8: i,
                end_utf8: i + 1,
                kind: CodeTokenKind::Operator,
            });
            i += 1;
            continue;
        }
        let ch_len = line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        i += ch_len;
    }
    tokens
}

fn tokenize_xml_line(line: &str, in_comment: &mut bool) -> Vec<CodeToken> {
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i < n {
        if *in_comment {
            if let Some(rel) = line[i..].find("-->") {
                let end = i + rel + 3;
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: end,
                    kind: CodeTokenKind::Comment,
                });
                *in_comment = false;
                i = end;
            } else {
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: n,
                    kind: CodeTokenKind::Comment,
                });
                break;
            }
            continue;
        }
        if line[i..].starts_with("<!--") {
            if let Some(rel) = line[i + 4..].find("-->") {
                let end = i + 4 + rel + 3;
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: end,
                    kind: CodeTokenKind::Comment,
                });
                i = end;
            } else {
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: n,
                    kind: CodeTokenKind::Comment,
                });
                *in_comment = true;
                break;
            }
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            let s = i;
            i += 1;
            while i < n && bytes[i] != q {
                i += 1;
            }
            if i < n {
                i += 1;
            }
            tokens.push(CodeToken {
                start_utf8: s,
                end_utf8: i,
                kind: CodeTokenKind::String,
            });
            continue;
        }
        if bytes[i] == b'<' {
            let s = i;
            i += 1;
            if i < n && bytes[i] == b'/' {
                i += 1;
            }
            while i < n && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-')) {
                i += 1;
            }
            if i > s + 1 {
                tokens.push(CodeToken {
                    start_utf8: s,
                    end_utf8: i,
                    kind: CodeTokenKind::Tag,
                });
            }
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b':' || bytes[i] == b'@' {
            let s = i;
            i += 1;
            while i < n
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b':'))
            {
                i += 1;
            }
            if i < n && bytes[i] == b'=' {
                tokens.push(CodeToken {
                    start_utf8: s,
                    end_utf8: i,
                    kind: CodeTokenKind::Attribute,
                });
            }
            continue;
        }
        let ch_len = line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        i += ch_len;
    }
    tokens
}

fn tokenize_css_line(line: &str, in_comment: &mut bool) -> Vec<CodeToken> {
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i < n {
        if *in_comment {
            if let Some(rel) = line[i..].find("*/") {
                let end = i + rel + 2;
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: end,
                    kind: CodeTokenKind::Comment,
                });
                *in_comment = false;
                i = end;
            } else {
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: n,
                    kind: CodeTokenKind::Comment,
                });
                break;
            }
            continue;
        }
        if line[i..].starts_with("/*") {
            if let Some(rel) = line[i + 2..].find("*/") {
                let end = i + 2 + rel + 2;
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: end,
                    kind: CodeTokenKind::Comment,
                });
                i = end;
            } else {
                tokens.push(CodeToken {
                    start_utf8: i,
                    end_utf8: n,
                    kind: CodeTokenKind::Comment,
                });
                *in_comment = true;
                break;
            }
            continue;
        }
        if bytes[i] == b'.' || bytes[i] == b'#' {
            let s = i;
            i += 1;
            while i < n && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-')) {
                i += 1;
            }
            let kind = if bytes[s] == b'#' && line[s + 1..i].bytes().all(|b| b.is_ascii_hexdigit())
            {
                CodeTokenKind::Number
            } else {
                CodeTokenKind::Tag
            };
            tokens.push(CodeToken {
                start_utf8: s,
                end_utf8: i,
                kind,
            });
            continue;
        }
        if bytes[i].is_ascii_digit() {
            let s = i;
            i += 1;
            while i < n
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'%')
            {
                i += 1;
            }
            tokens.push(CodeToken {
                start_utf8: s,
                end_utf8: i,
                kind: CodeTokenKind::Number,
            });
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            let s = i;
            i += 1;
            while i < n && bytes[i] != q {
                i += 1;
            }
            if i < n {
                i += 1;
            }
            tokens.push(CodeToken {
                start_utf8: s,
                end_utf8: i,
                kind: CodeTokenKind::String,
            });
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'-' {
            let s = i;
            i += 1;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
                i += 1;
            }
            if i < n && bytes[i] == b':' {
                tokens.push(CodeToken {
                    start_utf8: s,
                    end_utf8: i,
                    kind: CodeTokenKind::Attribute,
                });
            }
            continue;
        }
        let ch_len = line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        i += ch_len;
    }
    tokens
}

fn is_keyword(lang: CodeLanguage, w: &str) -> bool {
    match lang {
        CodeLanguage::Slang | CodeLanguage::Hlsl => matches!(
            w,
            "shader"
                | "struct"
                | "cbuffer"
                | "ConstantBuffer"
                | "StructuredBuffer"
                | "RWStructuredBuffer"
                | "Texture2D"
                | "SamplerState"
                | "import"
                | "module"
                | "public"
                | "export"
                | "uniform"
                | "in"
                | "out"
                | "inout"
                | "return"
                | "if"
                | "else"
                | "for"
                | "while"
                | "switch"
                | "case"
                | "break"
                | "continue"
                | "discard"
                | "static"
                | "const"
                | "interface"
                | "extension"
                | "this"
                | "groupshared"
                | "true"
                | "false"
        ),
        CodeLanguage::CSharp => matches!(
            w,
            "using"
                | "namespace"
                | "public"
                | "private"
                | "protected"
                | "internal"
                | "static"
                | "readonly"
                | "sealed"
                | "abstract"
                | "override"
                | "virtual"
                | "class"
                | "struct"
                | "record"
                | "interface"
                | "enum"
                | "var"
                | "return"
                | "if"
                | "else"
                | "for"
                | "foreach"
                | "while"
                | "switch"
                | "case"
                | "break"
                | "continue"
                | "new"
                | "null"
                | "true"
                | "false"
                | "async"
                | "await"
                | "in"
                | "out"
                | "ref"
                | "is"
                | "as"
                | "this"
                | "base"
        ),
        _ => false,
    }
}

fn is_builtin_type(lang: CodeLanguage, w: &str) -> bool {
    match lang {
        CodeLanguage::Slang | CodeLanguage::Hlsl => matches!(
            w,
            "void"
                | "bool"
                | "int"
                | "uint"
                | "half"
                | "float"
                | "double"
                | "float2"
                | "float3"
                | "float4"
                | "float3x3"
                | "float4x4"
                | "half2"
                | "half3"
                | "half4"
                | "int2"
                | "int3"
                | "int4"
                | "uint2"
                | "uint3"
                | "uint4"
                | "matrix"
        ),
        CodeLanguage::CSharp => matches!(
            w,
            "void"
                | "bool"
                | "byte"
                | "sbyte"
                | "short"
                | "ushort"
                | "int"
                | "uint"
                | "long"
                | "ulong"
                | "float"
                | "double"
                | "decimal"
                | "string"
                | "object"
                | "Task"
                | "List"
                | "Dictionary"
                | "Span"
                | "ReadOnlySpan"
        ),
        _ => false,
    }
}
#[cfg(test)]
mod transaction_regression {
    use super::*;
    #[test]
    fn unicode_replace_all_is_one_undo() {
        let mut e = CodeEditorState::new("a", CodeLanguage::PlainText, "İA Ka");
        e.case_sensitive = false;
        e.find_query = "a".into();
        e.replace_query = "国".into();
        assert_eq!(e.replace_all(), 2);
        assert_eq!(e.editor.text(), "İ国 K国");
        assert!(e.editor.undo());
        assert_eq!(e.editor.text(), "İA Ka");
        assert!(e.editor.redo());
        assert_eq!(e.editor.text(), "İ国 K国");
    }
}
