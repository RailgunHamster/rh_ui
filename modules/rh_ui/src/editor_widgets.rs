//! Pure-Rust Editor Widget Primitives for `rh_ui` (Track U1):
//! - `<DragNumber>`: continuous horizontal drag scrubbing (`Shift`=0.1x, `Ctrl`=10x) + inline edit + axis pill + unit suffix
//! - `<ColorPicker>`: HSVA/RGBA/Hex conversion + floating 2D SV pad / Hue bar / Alpha bar geometry & hit-testing
//! - `<Splitter>`: interactive resize drag handle for hybrid floating-dockable panels

use crate::guide_primitives::solve_tooltip_avoidance_rect_scaled;
use crate::rhmotion::UiVectorVertex;
use crate::style::{
    clamp_and_snap_popup_rect, normalize_dpi_scale, parse_css_color, snap_dp_to_physical_px,
    snap_size_rect_dp, snap_stroke_dp,
};
use serde::{Deserialize, Serialize};

/// Active pointer capture for continuous drag scrubbing across `<DragNumber>`, `<ColorPicker>`, `<Slider>`, `<Splitter>`, `<ScrollBar>`, `<TreeDataGrid>`, `<NodeGraphCanvas>`, `<TimelineCanvas>`, `<CurveEditor>`, `<ColorRamp>`, and `<TabBar>`.
#[derive(Clone, Debug)]
pub enum ActivePointerCapture {
    DragNumber {
        node_id: String,
        vm_key: String,
        start_px: f32,
        start_py: f32,
        last_px: f32,
        current_val: f32,
        initial_val: f32,
        min_v: f32,
        max_v: f32,
        step: f32,
        precision: usize,
        moved_beyond_3px: bool,
    },
    Slider {
        node_id: String,
        vm_key: String,
        rect: [f32; 4],
        min_v: f32,
        max_v: f32,
        step: f32,
        last_val: f32,
    },
    ColorPickerPad {
        picker_id: String,
        vm_key: String,
        pad_rect: [f32; 4],
    },
    ColorPickerHue {
        picker_id: String,
        vm_key: String,
        bar_rect: [f32; 4],
    },
    ColorPickerAlpha {
        picker_id: String,
        vm_key: String,
        bar_rect: [f32; 4],
    },
    ColorPickerHdr {
        picker_id: String,
        vm_key: String,
        bar_rect: [f32; 4],
    },
    Splitter {
        node_id: String,
        last_px: f32,
        last_py: f32,
        start_px: f32,
        start_py: f32,
    },
    ScrollBarThumb {
        node_id: String,
        vertical: bool,
        start_mouse: f32,
        start_scroll: f32,
        max_scroll: f32,
        track_rect: [f32; 4],
        thumb_rect: [f32; 4],
    },
    TreeColumnResize {
        grid_id: String,
        col_index: usize,
        start_px: f32,
        start_width: f32,
    },
    TreeRowDrag {
        grid_id: String,
        src_node_id: u32,
        start_py: f32,
        active: bool,
    },
    NodeGraph {
        graph_id: String,
        rect: [f32; 4],
        last_px: f32,
        last_py: f32,
        start_px: f32,
        start_py: f32,
        moved: bool,
    },
    Timeline {
        timeline_id: String,
        rect: [f32; 4],
        last_px: f32,
        last_py: f32,
        start_px: f32,
        start_py: f32,
    },
    CurveEditor {
        curve_id: String,
        rect: [f32; 4],
        last_px: f32,
        last_py: f32,
    },
    ColorRamp {
        ramp_id: String,
        rect: [f32; 4],
    },
    TabDrag {
        tabbar_id: String,
        from_index: usize,
        start_px: f32,
        rect: [f32; 4],
        tab_rects: Vec<[f32; 4]>,
    },
}

/// Safe arithmetic expression evaluator (`+`, `-`, `*`, `/`, parentheses, unary `-`) for inline `<DragNumber>` input.
pub fn eval_math_expr(expr: &str) -> Option<f32> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(direct) = trimmed.parse::<f32>() {
        return direct.is_finite().then_some(direct);
    }
    struct Parser<'a> {
        bytes: &'a [u8],
        pos: usize,
        depth: usize,
    }
    impl<'a> Parser<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }
        fn parse_expr(&mut self) -> Option<f64> {
            let mut val = self.parse_term()?;
            loop {
                self.skip_ws();
                if self.pos >= self.bytes.len() {
                    break;
                }
                match self.bytes[self.pos] {
                    b'+' => {
                        self.pos += 1;
                        val += self.parse_term()?;
                    }
                    b'-' => {
                        self.pos += 1;
                        val -= self.parse_term()?;
                    }
                    _ => break,
                }
            }
            Some(val)
        }
        fn parse_term(&mut self) -> Option<f64> {
            let mut val = self.parse_factor()?;
            loop {
                self.skip_ws();
                if self.pos >= self.bytes.len() {
                    break;
                }
                match self.bytes[self.pos] {
                    b'*' => {
                        self.pos += 1;
                        val *= self.parse_factor()?;
                    }
                    b'/' => {
                        self.pos += 1;
                        let rhs = self.parse_factor()?;
                        if rhs.abs() < 1e-12 {
                            return None;
                        }
                        val /= rhs;
                    }
                    _ => break,
                }
            }
            Some(val)
        }
        fn parse_factor(&mut self) -> Option<f64> {
            self.skip_ws();
            if self.depth >= 64 || self.pos >= self.bytes.len() {
                return None;
            }
            match self.bytes[self.pos] {
                b'+' => {
                    self.pos += 1;
                    self.depth += 1;
                    let v = self.parse_factor();
                    self.depth -= 1;
                    v
                }
                b'-' => {
                    self.pos += 1;
                    self.depth += 1;
                    let v = self.parse_factor().map(|x| -x);
                    self.depth -= 1;
                    v
                }
                b'(' => {
                    self.pos += 1;
                    self.depth += 1;
                    let v = self.parse_expr()?;
                    self.depth -= 1;
                    self.skip_ws();
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b')' {
                        self.pos += 1;
                        Some(v)
                    } else {
                        None
                    }
                }
                _ => {
                    let start = self.pos;
                    let mut saw_digit = false;
                    while self.pos < self.bytes.len() {
                        let b = self.bytes[self.pos];
                        if b.is_ascii_digit() {
                            saw_digit = true;
                            self.pos += 1;
                        } else if b == b'.' {
                            self.pos += 1;
                        } else if (b == b'e' || b == b'E') && saw_digit {
                            self.pos += 1;
                            if self.pos < self.bytes.len()
                                && (self.bytes[self.pos] == b'+' || self.bytes[self.pos] == b'-')
                            {
                                self.pos += 1;
                            }
                        } else {
                            break;
                        }
                    }
                    if !saw_digit {
                        return None;
                    }
                    std::str::from_utf8(&self.bytes[start..self.pos])
                        .ok()?
                        .parse::<f64>()
                        .ok()
                }
            }
        }
    }
    let mut p = Parser {
        bytes: trimmed.as_bytes(),
        pos: 0,
        depth: 0,
    };
    let val = p.parse_expr()?;
    p.skip_ws();
    if p.pos == p.bytes.len() && val.is_finite() {
        Some(val as f32)
    } else {
        None
    }
}

fn default_one_dpi_scale() -> f32 {
    1.0
}

/// Real floating `<Select>` / `<ComboBox>` dropdown popover state (`M02.01`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenComboBoxState {
    pub node_id: String,
    pub vm_key: String,
    pub on_change: Option<String>,
    pub anchor_rect: [f32; 4],
    pub options: Vec<String>,
    pub multi: bool,
    pub searchable: bool,
    pub search_query: String,
    pub highlighted_index: usize,
    pub hovered_index: Option<usize>,
    pub scroll_y: f32,
    pub row_height: f32,
    pub popover_rect: [f32; 4],
    pub search_rect: [f32; 4],
    pub list_rect: [f32; 4],
    #[serde(default = "default_one_dpi_scale")]
    pub dpi_scale: f32,
}

impl OpenComboBoxState {
    #[allow(clippy::too_many_arguments)]
    pub fn from_node(
        node_id: String,
        vm_key: String,
        on_change: Option<String>,
        anchor_rect: [f32; 4],
        options: Vec<String>,
        multi: bool,
        explicit_searchable: bool,
        current_val: &str,
        viewport_w: f32,
        viewport_h: f32,
    ) -> Self {
        Self::from_node_scaled(
            node_id,
            vm_key,
            on_change,
            anchor_rect,
            options,
            multi,
            explicit_searchable,
            current_val,
            viewport_w,
            viewport_h,
            1.0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_node_scaled(
        node_id: String,
        vm_key: String,
        on_change: Option<String>,
        anchor_rect: [f32; 4],
        options: Vec<String>,
        multi: bool,
        explicit_searchable: bool,
        current_val: &str,
        viewport_w: f32,
        viewport_h: f32,
        dpi_scale: f32,
    ) -> Self {
        let searchable = explicit_searchable || options.len() > 8;
        let highlighted_index = options
            .iter()
            .position(|o| Self::is_option_selected(o, current_val))
            .unwrap_or(0);
        let s = normalize_dpi_scale(dpi_scale);
        let mut st = Self {
            node_id,
            vm_key,
            on_change,
            anchor_rect,
            options,
            multi,
            searchable,
            search_query: String::new(),
            highlighted_index,
            hovered_index: None,
            scroll_y: 0.0,
            row_height: snap_dp_to_physical_px(24.0, s),
            popover_rect: [0.0; 4],
            search_rect: [0.0; 4],
            list_rect: [0.0; 4],
            dpi_scale: s,
        };
        st.compute_rects_scaled(viewport_w, viewport_h, s);
        st
    }

    pub fn filtered_options(&self) -> Vec<String> {
        let q = self.search_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.options.clone();
        }
        self.options
            .iter()
            .filter(|o| o.to_ascii_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    pub fn is_option_selected(opt: &str, current_vm_val: &str) -> bool {
        let t = opt.trim();
        if current_vm_val.trim() == t {
            return true;
        }
        current_vm_val
            .split(',')
            .map(str::trim)
            .any(|part| !part.is_empty() && part == t)
    }

    pub fn toggle_or_select_value(&self, opt: &str, current_vm_val: &str) -> String {
        if !self.multi {
            return opt.to_string();
        }
        let mut selected: Vec<String> = current_vm_val
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if let Some(pos) = selected.iter().position(|s| s == opt) {
            selected.remove(pos);
        } else {
            selected.push(opt.to_string());
        }
        selected.join(",")
    }

    pub fn max_scroll(&self) -> f32 {
        let cnt = self.filtered_options().len();
        ((cnt as f32 * self.row_height) - self.list_rect[3]).max(0.0)
    }

    pub fn compute_rects(&mut self, viewport_w: f32, viewport_h: f32) {
        self.compute_rects_scaled(viewport_w, viewport_h, self.dpi_scale);
    }

    pub fn compute_rects_scaled(&mut self, viewport_w: f32, viewport_h: f32, dpi_scale: f32) {
        let s = normalize_dpi_scale(dpi_scale);
        self.dpi_scale = s;
        let row_h = snap_dp_to_physical_px(24.0, s);
        self.row_height = row_h;

        let filtered_cnt = self.filtered_options().len().max(1);
        let search_h = if self.searchable {
            snap_dp_to_physical_px(28.0, s)
        } else {
            0.0
        };
        let pad_v = snap_dp_to_physical_px(5.0, s);
        let pop_w = snap_dp_to_physical_px(
            self.anchor_rect[2]
                .max(168.0)
                .min((viewport_w - 16.0).max(120.0)),
            s,
        );
        let desired_list_h = (filtered_cnt as f32 * row_h)
            .min(snap_dp_to_physical_px(220.0, s))
            .max(row_h);
        let pop_h = snap_dp_to_physical_px(
            (search_h + desired_list_h + pad_v * 2.0).min((viewport_h - 16.0).max(60.0)),
            s,
        );

        let below_y = self.anchor_rect[1] + self.anchor_rect[3] + 3.0;
        let desired_y = if below_y + pop_h <= viewport_h - 8.0 {
            below_y
        } else if self.anchor_rect[1] - pop_h - 3.0 >= 8.0 {
            self.anchor_rect[1] - pop_h - 3.0
        } else {
            (viewport_h - pop_h - 8.0).max(8.0)
        };

        self.popover_rect = clamp_and_snap_popup_rect(
            self.anchor_rect[0],
            desired_y,
            pop_w,
            pop_h,
            8.0,
            8.0,
            viewport_w,
            viewport_h,
            s,
        );
        let [px, py, pop_w, pop_h] = self.popover_rect;
        self.search_rect = if self.searchable {
            snap_size_rect_dp([px + 6.0, py + pad_v, (pop_w - 12.0).max(20.0), 22.0], s)
        } else {
            [0.0; 4]
        };
        let list_y = snap_dp_to_physical_px(py + pad_v + search_h, s);
        let list_h = snap_dp_to_physical_px((pop_h - pad_v * 2.0 - search_h).max(row_h), s);
        self.list_rect = snap_size_rect_dp([px + 4.0, list_y, (pop_w - 8.0).max(20.0), list_h], s);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
    }
}

/// Global floating cascading `<ContextMenu>` item (`M01.02`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContextMenuItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub shortcut: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub checkable: bool,
    #[serde(default)]
    pub checked: bool,
    #[serde(default)]
    pub radio: bool,
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub submenu: Vec<ContextMenuItem>,
}

impl ContextMenuItem {
    /// Only an empty separator is a horizontal rule. A section title is laid out as
    /// text, but remains a separator for navigation, command dispatch and hit testing.
    pub(crate) fn is_rule(&self) -> bool {
        self.separator && self.label.trim().is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenContextMenuLevel {
    pub items: Vec<ContextMenuItem>,
    pub rect: [f32; 4],
    pub item_rects: Vec<[f32; 4]>,
    pub hovered_index: Option<usize>,
}

impl OpenContextMenuLevel {
    // Keep one set of row positions for paint, hit testing and submenu anchors.
    // The offset is recoverable from the first row, including after serde round trips.
    pub(crate) fn row_clip(&self, scale: f32) -> [f32; 4] {
        let pad = ContextMenuMetrics::for_dpi(scale).popup_margin;
        let [x, y, w, h] = self.rect;
        [x, y + pad, w, (h - 2.0 * pad).max(0.0)]
    }

    pub(crate) fn scroll_extents(&self, scale: f32) -> (f32, f32) {
        let (Some(first), Some(last)) = (self.item_rects.first(), self.item_rects.last()) else {
            return (0.0, 0.0);
        };
        let [_, top, _, height] = self.row_clip(scale);
        let extent = snap_dp_to_physical_px(last[1] + last[3] - first[1] - height, scale).max(0.0);
        let offset = snap_dp_to_physical_px(top - first[1], scale).clamp(0.0, extent);
        (offset, extent)
    }

    pub(crate) fn scroll_by(&mut self, delta: f32, scale: f32) -> bool {
        let (offset, extent) = self.scroll_extents(scale);
        let next = snap_dp_to_physical_px((offset + delta).clamp(0.0, extent), scale);
        if next == offset {
            return false;
        }
        for row in &mut self.item_rects {
            row[1] = snap_dp_to_physical_px(row[1] + (offset - next), scale);
        }
        true
    }

    pub(crate) fn reveal_row(&mut self, index: usize, scale: f32) {
        let [_, top, _, height] = self.row_clip(scale);
        let [_, y, _, h] = self.item_rects[index];
        let delta = if y < top { y - top } else { (y + h - top - height).max(0.0) };
        self.scroll_by(delta, scale);
    }

    fn row_at(&self, y: f32, scale: f32) -> Option<usize> {
        let [_, top, _, height] = self.row_clip(scale);
        if y < top || y >= top + height {
            return None;
        }
        self.item_rects.iter().position(|r| y >= r[1] && y < r[1] + r[3])
    }
}

/// Shared physical-pixel-quantized layout metrics for `<ContextMenu>` across any `dpi_scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContextMenuMetrics {
    pub dpi_scale: f32,
    pub font_size: f32,
    pub popup_margin: f32,
    pub margin_x: f32,
    pub v_sep: f32,
    pub h_sep: f32,
    pub scrollbar_reserve: f32,
    pub icon_size: f32,
    pub small_icon_size: f32,
    pub text_item_h: f32,
    pub icon_item_h: f32,
    pub sep_content_h: f32,
    pub check_box_size: f32,
}

impl ContextMenuMetrics {
    pub fn for_dpi(dpi_scale: f32) -> Self {
        let s = normalize_dpi_scale(dpi_scale);
        let popup_margin = snap_dp_to_physical_px(9.6, s);
        let margin_x = snap_dp_to_physical_px(popup_margin * 2.0, s);
        let v_sep = snap_dp_to_physical_px(7.2, s);
        let h_sep = snap_dp_to_physical_px(7.0, s);
        // Each side of the track has an independently snapped inset and padding.
        let scrollbar_reserve =
            2.0 * (snap_dp_to_physical_px(3.0, s) + snap_dp_to_physical_px(4.0, s));
        let icon_size = snap_dp_to_physical_px(16.0, s);
        let small_icon_size = snap_dp_to_physical_px(12.0, s);
        let font_size = 14.0;
        let pad_y_px = if s >= 1.0 { 4.0 } else { 4.0 * s };
        let text_item_h = snap_dp_to_physical_px(font_size + pad_y_px / s, s);
        let icon_item_h = icon_size.max(text_item_h);
        let sep_content_h = snap_stroke_dp(2.0, s);
        let check_box_size = snap_dp_to_physical_px(14.0, s);
        Self {
            dpi_scale: s,
            font_size,
            popup_margin,
            margin_x,
            v_sep,
            h_sep,
            scrollbar_reserve,
            icon_size,
            small_icon_size,
            text_item_h,
            icon_item_h,
            sep_content_h,
            check_box_size,
        }
    }

    // Split the inter-row gap and the content independently. For odd
    // pixel counts the extra pixel always belongs below the icon.
    pub(crate) fn icon_inset_y(&self, row_height: f32, icon_height: f32) -> f32 {
        let s = self.dpi_scale;
        let gap = (self.v_sep * s).round();
        let content = (row_height * s).round() - gap;
        let extra = (content - (icon_height * s).round()).max(0.0);
        ((gap * 0.5).floor() + (extra * 0.5).floor()) / s
    }
}

// Wire-only layout data, indexed by row path so duplicate and absent
// command IDs are supported without changing public item literals.
#[derive(Default)]
pub(crate) struct MenuIndent {
    pub depth: u8,
    pub children: Vec<Self>,
}

#[derive(Default)]
pub(crate) struct MenuIndents {
    rows: Vec<MenuIndent>,
    path: Vec<usize>,
}

impl MenuIndents {
    pub fn new(rows: Vec<MenuIndent>) -> Self {
        Self {
            rows,
            path: Vec::new(),
        }
    }

    pub fn level(&self, level: usize) -> &[MenuIndent] {
        let mut rows = self.rows.as_slice();
        for &index in self.path.iter().take(level) {
            let Some(row) = rows.get(index) else {
                return &[];
            };
            rows = &row.children;
        }
        rows
    }

    fn enter(&mut self, level: usize, index: usize) -> &[MenuIndent] {
        self.path.truncate(level);
        self.path.push(index);
        self.level(level + 1)
    }
}

impl MenuIndent {
    pub fn offset(rows: &[Self], index: usize, scale: f32) -> f32 {
        // Indent steps are physical pixels in the menu wire format.
        rows.get(index)
            .map_or(0.0, |r| f32::from(r.depth) * 10.0 / scale)
    }
}

fn default_menu_dpi_scale() -> f32 {
    2.5
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenContextMenuState {
    pub anchor_pos: [f32; 2],
    pub target_node_id: Option<String>,
    pub levels: Vec<OpenContextMenuLevel>,
    #[serde(default = "default_menu_dpi_scale")]
    pub dpi_scale: f32,
}

impl OpenContextMenuState {
    pub fn from_items(
        anchor_pos: [f32; 2],
        target_node_id: Option<String>,
        items: Vec<ContextMenuItem>,
        viewport_w: f32,
        viewport_h: f32,
    ) -> Self {
        Self::from_items_with_measure_scaled(
            anchor_pos,
            target_node_id,
            items,
            viewport_w,
            viewport_h,
            2.5,
            |s, sz| s.chars().count() as f32 * sz * 0.54,
        )
    }

    pub fn from_items_with_measure<F>(
        anchor_pos: [f32; 2],
        target_node_id: Option<String>,
        items: Vec<ContextMenuItem>,
        viewport_w: f32,
        viewport_h: f32,
        measure_text: F,
    ) -> Self
    where
        F: FnMut(&str, f32) -> f32,
    {
        Self::from_items_with_measure_scaled(
            anchor_pos,
            target_node_id,
            items,
            viewport_w,
            viewport_h,
            2.5,
            measure_text,
        )
    }

    pub fn from_items_with_measure_scaled<F>(
        anchor_pos: [f32; 2],
        target_node_id: Option<String>,
        items: Vec<ContextMenuItem>,
        viewport_w: f32,
        viewport_h: f32,
        dpi_scale: f32,
        measure_text: F,
    ) -> Self
    where
        F: FnMut(&str, f32) -> f32,
    {
        Self::from_items_with_measure_scaled_path(
            anchor_pos,
            target_node_id,
            items,
            viewport_w,
            viewport_h,
            dpi_scale,
            &[],
            measure_text,
        )
    }

    pub fn from_items_with_measure_scaled_path<F>(
        anchor_pos: [f32; 2],
        target_node_id: Option<String>,
        items: Vec<ContextMenuItem>,
        viewport_w: f32,
        viewport_h: f32,
        dpi_scale: f32,
        open_submenu_path: &[String],
        measure_text: F,
    ) -> Self
    where
        F: FnMut(&str, f32) -> f32,
    {
        Self::from_indented_items(
            anchor_pos,
            target_node_id,
            items,
            viewport_w,
            viewport_h,
            dpi_scale,
            open_submenu_path,
            &mut MenuIndents::default(),
            measure_text,
        )
    }

    pub(crate) fn from_indented_items<F>(
        anchor_pos: [f32; 2],
        target_node_id: Option<String>,
        items: Vec<ContextMenuItem>,
        viewport_w: f32,
        viewport_h: f32,
        dpi_scale: f32,
        open_submenu_path: &[String],
        indents: &mut MenuIndents,
        mut measure_text: F,
    ) -> Self
    where
        F: FnMut(&str, f32) -> f32,
    {
        let root = Self::layout_level_with_measure(
            anchor_pos[0],
            anchor_pos[1],
            None,
            items,
            viewport_w,
            viewport_h,
            dpi_scale,
            indents.level(0),
            &mut measure_text,
        );
        let mut levels = vec![root];
        for seg in open_submenu_path {
            let needle = seg.trim().trim_end_matches("...");
            if needle.is_empty() {
                break;
            }
            let Some(parent) = levels.last_mut() else {
                break;
            };
            let Some(ii) = parent.items.iter().position(|it| {
                !it.disabled
                    && !it.separator
                    && !it.submenu.is_empty()
                    && (it.id.eq_ignore_ascii_case(seg.trim())
                        || it.label.eq_ignore_ascii_case(seg.trim())
                        || it
                            .label
                            .trim()
                            .trim_end_matches("...")
                            .eq_ignore_ascii_case(needle))
            }) else {
                break;
            };
            parent.hovered_index = Some(ii);
            parent.reveal_row(ii, dpi_scale);
            let ir = parent.item_rects[ii];
            let pr = parent.rect;
            let sub_items = parent.items[ii].submenu.clone();
            let sub = Self::layout_level_with_measure(
                pr[0] + pr[2],
                ir[1] - 4.0,
                Some(pr),
                sub_items,
                viewport_w,
                viewport_h,
                dpi_scale,
                indents.enter(levels.len() - 1, ii),
                &mut measure_text,
            );
            levels.push(sub);
        }
        Self {
            anchor_pos,
            target_node_id,
            levels,
            dpi_scale,
        }
    }

    fn layout_level_with_measure<F>(
        anchor_x: f32,
        anchor_y: f32,
        parent_rect: Option<[f32; 4]>,
        items: Vec<ContextMenuItem>,
        viewport_w: f32,
        viewport_h: f32,
        dpi_scale: f32,
        rows: &[MenuIndent],
        measure_text: &mut F,
    ) -> OpenContextMenuLevel
    where
        F: FnMut(&str, f32) -> f32,
    {
        // Proportional Godot Modern PopupMenu geometry quantized to physical pixels at any DPI:
        // Base logical metrics: margin = 9.6dp, v_sep = 7.2dp, h_sep = 7dp, icon = 16dp.
        let m = ContextMenuMetrics::for_dpi(dpi_scale);
        let s = m.dpi_scale;

        let mut body_max_w = 0.0f32;
        let mut accel_max_w = 0.0f32;
        let mut has_icon_gutter = false;
        let mut has_check_gutter = false;
        let mut gutter_compact = true;
        let mut total_h = m.popup_margin * 2.0;
        let mut item_heights = Vec::with_capacity(items.len());
        for (index, it) in items.iter().enumerate() {
            let content_h = if it.is_rule() {
                m.sep_content_h
            } else {
                let is_small_ic = matches!(
                    it.icon.as_deref(),
                    Some("gd_ico_tree_arrow_down" | "gd_ico_tree_arrow_right")
                );
                let has_ic = it.icon.is_some();
                let has_chk = it.checkable || it.checked;
                if has_ic {
                    has_icon_gutter = true;
                }
                if has_chk {
                    has_check_gutter = true;
                    if has_ic {
                        gutter_compact = false;
                    }
                }
                let mut body_w = MenuIndent::offset(rows, index, m.dpi_scale)
                    + measure_text(&it.label, m.font_size);
                if !it.submenu.is_empty() {
                    body_w += m.icon_size;
                }
                body_max_w = body_max_w.max(body_w);
                if let Some(sc) = it.shortcut.as_deref().filter(|sc| !sc.is_empty()) {
                    accel_max_w = accel_max_w.max(m.h_sep * 2.0 + measure_text(sc, m.font_size));
                }
                if (has_ic && !is_small_ic) || has_chk {
                    m.icon_item_h
                } else {
                    m.text_item_h
                }
            };
            let item_h = snap_dp_to_physical_px(content_h + m.v_sep, s);
            total_h += item_h;
            item_heights.push(item_h);
        }
        let gutter_slot_w = m.icon_size + m.h_sep;
        // Compact menus always reserve a single column for the check mark.
        let layout_gutter_w = if gutter_compact {
            gutter_slot_w
        } else {
            (if has_icon_gutter { gutter_slot_w } else { 0.0 })
                + (if has_check_gutter { gutter_slot_w } else { 0.0 })
        };
        let max_w = (viewport_w - 8.0).max(60.0);
        // Gutter, margins and measured content already give a minimum. A fixed
        // width leaves a large empty hit target on short submenus.
        let raw_w = (m.popup_margin * 4.0
            + m.scrollbar_reserve
            + layout_gutter_w
            + body_max_w
            + accel_max_w)
            .min(max_w);
        let raw_h = total_h.min((viewport_h - 16.0).max(40.0));

        let desired_x = if let Some(pr) = parent_rect {
            let sub_overlap = snap_dp_to_physical_px(2.0, s);
            if pr[0] + pr[2] - sub_overlap + raw_w <= viewport_w - 4.0 {
                pr[0] + pr[2] - sub_overlap
            } else if pr[0] + sub_overlap - raw_w >= 4.0 {
                pr[0] + sub_overlap - raw_w
            } else {
                (viewport_w - raw_w - 4.0).max(4.0)
            }
        } else {
            anchor_x
        };
        let rect = clamp_and_snap_popup_rect(
            desired_x, anchor_y, raw_w, raw_h, 4.0, 8.0, viewport_w, viewport_h, s,
        );
        let [x, y, width, _height] = rect;

        let mut item_rects = Vec::with_capacity(items.len());
        let mut cy = snap_dp_to_physical_px(y + m.popup_margin, s);
        for item_h in item_heights {
            item_rects.push(snap_size_rect_dp([x, cy, width, item_h], s));
            cy = snap_dp_to_physical_px(cy + item_h, s);
        }
        OpenContextMenuLevel {
            items,
            rect,
            item_rects,
            hovered_index: None,
        }
    }

    pub fn contains_point(&self, px: f32, py: f32) -> bool {
        self.levels.iter().any(|lvl| {
            px >= lvl.rect[0]
                && py >= lvl.rect[1]
                && px <= lvl.rect[0] + lvl.rect[2]
                && py <= lvl.rect[1] + lvl.rect[3]
        })
    }

    pub fn update_hover(&mut self, px: f32, py: f32, viewport_w: f32, viewport_h: f32) {
        self.update_indented_hover(
            px,
            py,
            viewport_w,
            viewport_h,
            &mut MenuIndents::default(),
            |s, sz| s.chars().count() as f32 * sz * 0.54,
        );
    }

    pub(crate) fn update_indented_hover(
        &mut self,
        px: f32,
        py: f32,
        viewport_w: f32,
        viewport_h: f32,
        indents: &mut MenuIndents,
        mut measure_text: impl FnMut(&str, f32) -> f32,
    ) {
        let mut matched_level: Option<(usize, usize)> = None;
        for (li, lvl) in self.levels.iter().enumerate().rev() {
            if px >= lvl.rect[0]
                && py >= lvl.rect[1]
                && px <= lvl.rect[0] + lvl.rect[2]
                && py <= lvl.rect[1] + lvl.rect[3]
            {
                if let Some(ii) = lvl.row_at(py, self.dpi_scale) {
                    matched_level = Some((li, ii));
                }
                break;
            }
        }
        let Some((li, ii)) = matched_level else {
            for lvl in &mut self.levels {
                lvl.hovered_index = None;
            }
            return;
        };
        // Don't shape text or rebuild an unchanged child on each mouse move.
        if self.levels.len() == li + 2
            && self.levels[li].hovered_index == Some(ii)
            && indents.path.get(li) == Some(&ii)
        {
            // Returning to the parent must disarm the previous child action.
            self.levels[li + 1].hovered_index = None;
            return;
        }
        self.levels[li].hovered_index = Some(ii);
        let item = self.levels[li].items[ii].clone();
        self.levels.truncate(li + 1);
        if !item.disabled && !item.separator && !item.submenu.is_empty() {
            let ir = self.levels[li].item_rects[ii];
            let pr = self.levels[li].rect;
            let sub = Self::layout_level_with_measure(
                pr[0] + pr[2],
                ir[1] - 4.0,
                Some(pr),
                item.submenu,
                viewport_w,
                viewport_h,
                self.dpi_scale,
                indents.enter(li, ii),
                &mut measure_text,
            );
            self.levels.push(sub);
        }
    }

    pub fn hit_test_item(&self, px: f32, py: f32) -> Option<ContextMenuItem> {
        for lvl in self.levels.iter().rev() {
            if px >= lvl.rect[0]
                && py >= lvl.rect[1]
                && px <= lvl.rect[0] + lvl.rect[2]
                && py <= lvl.rect[1] + lvl.rect[3]
            {
                let it = &lvl.items[lvl.row_at(py, self.dpi_scale)?];
                return (!it.separator && !it.disabled).then(|| it.clone());
            }
        }
        None
    }
}

/// 400ms hover dwell `<Tooltip>` state (`M01.05`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ActiveTooltipState {
    pub node_id: String,
    pub title: String,
    pub body: String,
    pub shortcut: Option<String>,
    pub anchor_rect: [f32; 4],
    pub hover_time_s: f32,
    pub visible: bool,
    pub popup_rect: [f32; 4],
    pub placement: String,
    #[serde(default = "default_one_dpi_scale")]
    pub dpi_scale: f32,
}

fn estimate_tooltip_text_width_dp(text: &str, font_size: f32) -> f32 {
    let mut best = 0.0f32;
    for line in text.split('\n') {
        let mut w = 0.0f32;
        for ch in line.chars() {
            if ch == '\r' {
                continue;
            }
            w += if (ch as u32) > 0x7F {
                font_size * 1.04
            } else if ch.is_ascii_whitespace() {
                font_size * 0.32
            } else {
                font_size * 0.60
            };
        }
        best = best.max(w);
    }
    best
}

fn estimate_tooltip_wrapped_lines(text: &str, font_size: f32, max_w: f32) -> f32 {
    let cap = max_w.max(font_size * 1.5);
    let mut lines = 0.0f32;
    for raw in text.split('\n') {
        let mut cur = 0.0f32;
        let mut count = 1.0f32;
        for ch in raw.chars() {
            if ch == '\r' {
                continue;
            }
            let cw = if (ch as u32) > 0x7F {
                font_size * 1.04
            } else if ch.is_ascii_whitespace() {
                font_size * 0.32
            } else {
                font_size * 0.60
            };
            if cur > 0.0 && cur + cw > cap {
                count += 1.0;
                cur = cw;
            } else {
                cur += cw;
            }
        }
        lines += count;
    }
    lines.max(1.0)
}

impl ActiveTooltipState {
    pub const DWELL_THRESHOLD_S: f32 = 0.40;

    pub fn reset(&mut self) {
        self.node_id.clear();
        self.title.clear();
        self.body.clear();
        self.shortcut = None;
        self.hover_time_s = 0.0;
        self.visible = false;
        self.popup_rect = [0.0; 4];
        self.placement.clear();
    }

    pub fn update_target(
        &mut self,
        node_id: Option<&str>,
        title: String,
        body: String,
        shortcut: Option<String>,
        anchor_rect: [f32; 4],
    ) {
        let Some(nid) = node_id else {
            self.reset();
            return;
        };
        if title.trim().is_empty() && body.trim().is_empty() {
            self.reset();
            return;
        }
        if self.node_id != nid {
            self.node_id = nid.to_string();
            self.title = title;
            self.body = body;
            self.shortcut = shortcut;
            self.anchor_rect = anchor_rect;
            self.hover_time_s = 0.0;
            self.visible = false;
            self.popup_rect = [0.0; 4];
            self.placement.clear();
        } else {
            self.title = title;
            self.body = body;
            self.shortcut = shortcut;
            self.anchor_rect = anchor_rect;
        }
    }

    pub fn advance(
        &mut self,
        dt_s: f32,
        viewport_w: f32,
        viewport_h: f32,
        avoid_rects: &[[f32; 4]],
    ) {
        let s = if self.dpi_scale > 0.01 {
            self.dpi_scale
        } else {
            1.0
        };
        self.advance_scaled(dt_s, viewport_w, viewport_h, avoid_rects, s);
    }

    pub fn advance_scaled(
        &mut self,
        dt_s: f32,
        viewport_w: f32,
        viewport_h: f32,
        avoid_rects: &[[f32; 4]],
        dpi_scale: f32,
    ) {
        if self.node_id.is_empty() {
            return;
        }
        let s = normalize_dpi_scale(dpi_scale);
        self.dpi_scale = s;
        self.hover_time_s += dt_s.max(0.0);
        if self.hover_time_s >= Self::DWELL_THRESHOLD_S {
            self.visible = true;
            let title_w = if self.title.is_empty() {
                0.0
            } else {
                estimate_tooltip_text_width_dp(&self.title, 11.5)
            };
            let sc_w = self
                .shortcut
                .as_deref()
                .map(|sc| (sc.chars().count() as f32 * 6.8 + 10.0).clamp(24.0, 62.0) + 10.0)
                .unwrap_or(0.0);
            let body_w = if self.body.is_empty() {
                0.0
            } else {
                estimate_tooltip_text_width_dp(&self.body, 10.5)
            };
            let desired_w = (title_w + sc_w + 20.0).max(body_w.min(336.0) + 20.0);
            let bw = snap_dp_to_physical_px(desired_w.clamp(112.0, 360.0), s);
            let title_avail = if self.shortcut.is_some() {
                (bw - 18.0 - sc_w).max(48.0)
            } else {
                (bw - 16.0).max(48.0)
            };
            let title_lines = if self.title.is_empty() {
                0.0
            } else {
                estimate_tooltip_wrapped_lines(&self.title, 11.5, title_avail)
            };
            let body_lines = if self.body.is_empty() {
                0.0
            } else {
                estimate_tooltip_wrapped_lines(&self.body, 10.5, (bw - 16.0).max(48.0))
            };
            let mut raw_h = 12.0;
            if title_lines > 0.0 {
                raw_h += title_lines * 16.5;
            }
            if body_lines > 0.0 {
                if title_lines > 0.0 {
                    raw_h += 3.0;
                }
                raw_h += body_lines * 15.5;
            }
            let bh = snap_dp_to_physical_px(raw_h.max(28.0), s);
            let (rect, place) = solve_tooltip_avoidance_rect_scaled(
                self.anchor_rect,
                bw,
                bh,
                viewport_w,
                viewport_h,
                avoid_rects,
                s,
            );
            self.popup_rect = rect;
            self.placement = place;
        }
    }
}

/// Inline numeric text editing state when a `<DragNumber>` is clicked without dragging or double-clicked.
#[derive(Clone, Debug)]
pub struct DragNumberEditState {
    pub node_id: String,
    pub vm_key: String,
    pub original_val: f32,
    pub min_v: f32,
    pub max_v: f32,
    pub precision: usize,
}

/// State of the currently open floating `<ColorPicker>` popover.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenColorPickerState {
    pub picker_id: String,
    pub vm_key: String,
    pub anchor_rect: [f32; 4],
    pub hdr: bool,
    pub hdr_intensity: f32, // 0.0..8.0 multiplier when hdr=true
    pub hue: f32,           // 0..360
    pub sat: f32,           // 0..1
    pub val: f32,           // 0..1
    pub alpha: f32,         // 0..1
    pub swatches: Vec<String>,
    /// Computed popover panel rect in logical DP (clamped inside viewport and snapped to physical pixels).
    pub popover_rect: [f32; 4],
    pub sv_rect: [f32; 4],
    pub hue_rect: [f32; 4],
    pub alpha_rect: [f32; 4],
    pub hdr_rect: [f32; 4],
    pub close_rect: [f32; 4],
    pub eyedropper_rect: [f32; 4],
    pub hex_input_rect: [f32; 4],
    pub swatch_rects: Vec<[f32; 4]>,
    pub add_swatch_rect: [f32; 4],
    #[serde(default = "default_one_dpi_scale")]
    pub dpi_scale: f32,
}

impl OpenColorPickerState {
    pub fn from_rgba(
        picker_id: String,
        vm_key: String,
        anchor_rect: [f32; 4],
        hdr: bool,
        rgba: [f32; 4],
        viewport_w: f32,
        viewport_h: f32,
    ) -> Self {
        Self::from_rgba_scaled(
            picker_id,
            vm_key,
            anchor_rect,
            hdr,
            rgba,
            viewport_w,
            viewport_h,
            1.0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_rgba_scaled(
        picker_id: String,
        vm_key: String,
        anchor_rect: [f32; 4],
        hdr: bool,
        rgba: [f32; 4],
        viewport_w: f32,
        viewport_h: f32,
        dpi_scale: f32,
    ) -> Self {
        let (h, s, v) = rgb_to_hsv(rgba[0], rgba[1], rgba[2]);
        let scale = normalize_dpi_scale(dpi_scale);
        let mut st = Self {
            picker_id,
            vm_key,
            anchor_rect,
            hdr,
            hdr_intensity: 1.0,
            hue: h,
            sat: s,
            val: v,
            alpha: rgba[3].clamp(0.0, 1.0),
            swatches: vec![
                "#FFFFFF".into(),
                "#FF4444".into(),
                "#44CC66".into(),
                "#3B82F6".into(),
                "#00F0FF".into(),
                "#FF2D95".into(),
            ],
            popover_rect: [0.0; 4],
            sv_rect: [0.0; 4],
            hue_rect: [0.0; 4],
            alpha_rect: [0.0; 4],
            hdr_rect: [0.0; 4],
            close_rect: [0.0; 4],
            eyedropper_rect: [0.0; 4],
            hex_input_rect: [0.0; 4],
            swatch_rects: Vec::new(),
            add_swatch_rect: [0.0; 4],
            dpi_scale: scale,
        };
        st.compute_rects_scaled(viewport_w, viewport_h, scale);
        st
    }

    pub fn compute_rects(&mut self, viewport_w: f32, viewport_h: f32) {
        self.compute_rects_scaled(viewport_w, viewport_h, self.dpi_scale);
    }

    pub fn compute_rects_scaled(&mut self, viewport_w: f32, viewport_h: f32, dpi_scale: f32) {
        let s = normalize_dpi_scale(dpi_scale);
        self.dpi_scale = s;
        let pop_w = snap_dp_to_physical_px(232.0f32, s);
        let hdr_extra = if self.hdr {
            snap_dp_to_physical_px(24.0, s)
        } else {
            0.0
        };
        let pop_h = snap_dp_to_physical_px(282.0f32, s) + hdr_extra;
        let mut desired_x = self.anchor_rect[0] + self.anchor_rect[2] - pop_w;
        if desired_x < 8.0 {
            desired_x = self.anchor_rect[0];
        }
        let mut desired_y = self.anchor_rect[1] + self.anchor_rect[3] + 6.0;
        if desired_y + pop_h > viewport_h - 8.0 {
            desired_y = (self.anchor_rect[1] - pop_h - 6.0).max(8.0);
        }

        self.popover_rect = clamp_and_snap_popup_rect(
            desired_x, desired_y, pop_w, pop_h, 8.0, 8.0, viewport_w, viewport_h, s,
        );
        let [px, py, pop_w, _] = self.popover_rect;
        self.eyedropper_rect = snap_size_rect_dp([px + pop_w - 52.0, py + 8.0, 20.0, 20.0], s);
        self.close_rect = snap_size_rect_dp([px + pop_w - 28.0, py + 8.0, 20.0, 20.0], s);
        self.sv_rect = snap_size_rect_dp([px + 12.0, py + 34.0, pop_w - 24.0, 118.0], s);
        self.hue_rect = snap_size_rect_dp([px + 12.0, py + 160.0, pop_w - 24.0, 14.0], s);
        self.alpha_rect = snap_size_rect_dp([px + 12.0, py + 180.0, pop_w - 24.0, 12.0], s);
        self.hdr_rect = if self.hdr {
            snap_size_rect_dp([px + 12.0, py + 198.0, pop_w - 24.0, 14.0], s)
        } else {
            [0.0; 4]
        };
        let hex_y = py + 216.0 + hdr_extra;
        self.hex_input_rect = snap_size_rect_dp([px + 54.0, hex_y, pop_w - 66.0, 24.0], s);

        let sw_y = hex_y + 32.0;
        let sw_sz = snap_dp_to_physical_px(18.0f32, s);
        let gap = snap_dp_to_physical_px(5.0f32, s);
        let max_sw = ((pop_w - 24.0 - sw_sz - gap) / (sw_sz + gap))
            .floor()
            .max(1.0) as usize;
        self.swatch_rects.clear();
        let shown = self.swatches.len().min(max_sw);
        for i in 0..shown {
            self.swatch_rects.push(snap_size_rect_dp(
                [px + 12.0 + i as f32 * (sw_sz + gap), sw_y, sw_sz, sw_sz],
                s,
            ));
        }
        self.add_swatch_rect = snap_size_rect_dp(
            [px + 12.0 + shown as f32 * (sw_sz + gap), sw_y, sw_sz, sw_sz],
            s,
        );
    }

    pub fn rgba(&self) -> [f32; 4] {
        let [r, g, b] = hsv_to_rgb(self.hue, self.sat, self.val);
        [r, g, b, self.alpha.clamp(0.0, 1.0)]
    }

    pub fn hdr_rgba(&self) -> [f32; 4] {
        let [r, g, b, a] = self.rgba();
        let mult = if self.hdr {
            self.hdr_intensity.clamp(0.0, 8.0)
        } else {
            1.0
        };
        [r * mult, g * mult, b * mult, a]
    }

    pub fn hex_string(&self) -> String {
        rgba_to_hex(self.rgba())
    }
}

/// Infers sensible decimal precision from step size (e.g. `0.01 -> 2`, `1.0 -> 0`).
pub fn infer_precision(step: f32, explicit: Option<usize>) -> usize {
    if let Some(p) = explicit {
        return p.min(6);
    }
    let s = step.abs();
    if s >= 1.0 {
        0
    } else if s >= 0.1 {
        1
    } else if s >= 0.01 {
        2
    } else {
        3
    }
}

/// Formats a DragNumber value cleanly (eliminating `-0.00`).
pub fn format_drag_number(val: f32, precision: usize) -> String {
    let mut v = if val.is_finite() { val } else { 0.0 };
    let eps = 0.5 * 10.0f32.powi(-(precision as i32));
    if v.abs() < eps {
        v = 0.0;
    }
    match precision {
        0 => format!("{v:.0}"),
        1 => format!("{v:.1}"),
        2 => format!("{v:.2}"),
        3 => format!("{v:.3}"),
        4 => format!("{v:.4}"),
        5 => format!("{v:.5}"),
        _ => format!("{v:.6}"),
    }
}

/// Resolves axis accent pill color (`X`/`R` red, `Y`/`G` green, `Z`/`B` blue, `W`/`A` amber).
pub fn axis_badge_color(axis: &str) -> [f32; 4] {
    match axis.trim().to_ascii_uppercase().as_str() {
        "X" | "R" => [0.880, 0.380, 0.470, 1.0],
        "Y" | "G" => [0.760, 0.930, 0.400, 1.0],
        "Z" | "B" => [0.420, 0.670, 0.960, 1.0],
        "W" | "A" => [0.750, 0.750, 0.750, 1.0],
        _ => [0.520, 0.600, 0.720, 1.0],
    }
}

/// Parses a hex or CSS color string into `[r, g, b, a]` in `0.0..=1.0`.
pub fn parse_color_or_default(raw: &str, fallback: [f32; 4]) -> [f32; 4] {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback;
    }
    parse_css_color(trimmed).unwrap_or(fallback)
}

/// Converts normalized RGBA (`0..1`) to uppercase `#RRGGBB` or `#RRGGBBAA` when alpha < 1.
pub fn rgba_to_hex(rgba: [f32; 4]) -> String {
    let r = (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = (rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8;
    if a < 255 {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

/// Converts normalized RGB (`0..1`) to `(hue_deg 0..360, sat 0..1, val 0..1)`.
pub fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let r = r.clamp(0.0, 1.0);
    let g = g.clamp(0.0, 1.0);
    let b = b.clamp(0.0, 1.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max <= 1e-6 { 0.0 } else { d / max };
    let h = if d <= 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-6 {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s, max)
}

/// Converts `(hue_deg 0..360, sat 0..1, val 0..1)` to normalized `[r, g, b]` in `0..1`.
pub fn hsv_to_rgb(h_deg: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h_deg.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [r1 + m, g1 + m, b1 + m]
}

/// Builds 2D SV gradient pad + 6-stop rainbow Hue bar + Alpha bar vertices into `verts`.
pub fn build_color_picker_gradient_meshes(
    verts: &mut Vec<UiVectorVertex>,
    sv_rect: [f32; 4],
    hue_rect: [f32; 4],
    alpha_rect: [f32; 4],
    hue_deg: f32,
    sat: f32,
    val: f32,
    alpha: f32,
) {
    let mk_v = |pos: [f32; 2], color: [f32; 4], edge_alpha: f32| UiVectorVertex {
        pos,
        uv: [0.5, 0.5],
        color,
        edge_alpha,
        emissive: 0.0,
        material_id: 0.0,
        _pad: 0.0,
    };

    // 1. 2D Saturation-Value Pad: bilinear grid (subdivided 8x8 for accurate HSV interpolation)
    let pure_rgb = hsv_to_rgb(hue_deg, 1.0, 1.0);
    let [sx, sy, sw, sh] = sv_rect;
    let steps = 8usize;
    for iy in 0..steps {
        let v0 = 1.0 - (iy as f32 / steps as f32);
        let v1 = 1.0 - ((iy + 1) as f32 / steps as f32);
        let y0 = sy + (iy as f32 / steps as f32) * sh;
        let y1 = sy + ((iy + 1) as f32 / steps as f32) * sh;
        for ix in 0..steps {
            let s0 = ix as f32 / steps as f32;
            let s1 = (ix + 1) as f32 / steps as f32;
            let x0 = sx + s0 * sw;
            let x1 = sx + s1 * sw;
            let sample = |s: f32, v: f32| -> [f32; 4] {
                [
                    v * (1.0 - s + s * pure_rgb[0]),
                    v * (1.0 - s + s * pure_rgb[1]),
                    v * (1.0 - s + s * pure_rgb[2]),
                    1.0,
                ]
            };
            let tl = mk_v([x0, y0], sample(s0, v0), 1.0);
            let tr = mk_v([x1, y0], sample(s1, v0), 1.0);
            let br = mk_v([x1, y1], sample(s1, v1), 1.0);
            let bl = mk_v([x0, y1], sample(s0, v1), 1.0);
            verts.extend_from_slice(&[tl, tr, br, tl, br, bl]);
        }
    }

    // 2. Rainbow Hue Bar (6 stops: 0, 60, 120, 180, 240, 300, 360)
    let [hx, hy, hw, hh] = hue_rect;
    let hue_stops: [[f32; 4]; 7] = [
        [1.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 1.0, 1.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 0.0, 1.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
    ];
    for i in 0..6 {
        let x0 = hx + (i as f32 / 6.0) * hw;
        let x1 = hx + ((i + 1) as f32 / 6.0) * hw;
        let c0 = hue_stops[i];
        let c1 = hue_stops[i + 1];
        let tl = mk_v([x0, hy], c0, 1.0);
        let tr = mk_v([x1, hy], c1, 1.0);
        let br = mk_v([x1, hy + hh], c1, 1.0);
        let bl = mk_v([x0, hy + hh], c0, 1.0);
        verts.extend_from_slice(&[tl, tr, br, tl, br, bl]);
    }

    // 3. Alpha Bar (dark checkerboard backdrop + transparent->opaque color gradient)
    let [ax, ay, aw, ah] = alpha_rect;
    let rgb = hsv_to_rgb(hue_deg, sat, val);
    let cells = 16usize;
    let cw = aw / cells as f32;
    let ch = ah * 0.5;
    for row in 0..2 {
        for col in 0..cells {
            let light = (row + col) % 2 == 0;
            let bg = if light {
                [0.45, 0.48, 0.54, 1.0]
            } else {
                [0.24, 0.26, 0.30, 1.0]
            };
            let cx0 = ax + col as f32 * cw;
            let cy0 = ay + row as f32 * ch;
            let tl = mk_v([cx0, cy0], bg, 1.0);
            let tr = mk_v([cx0 + cw, cy0], bg, 1.0);
            let br = mk_v([cx0 + cw, cy0 + ch], bg, 1.0);
            let bl = mk_v([cx0, cy0 + ch], bg, 1.0);
            verts.extend_from_slice(&[tl, tr, br, tl, br, bl]);
        }
    }
    let a_l = [rgb[0], rgb[1], rgb[2], 0.0];
    let a_r = [rgb[0], rgb[1], rgb[2], 1.0];
    let tl = mk_v([ax, ay], a_l, 1.0);
    let tr = mk_v([ax + aw, ay], a_r, 1.0);
    let br = mk_v([ax + aw, ay + ah], a_r, 1.0);
    let bl = mk_v([ax, ay + ah], a_l, 1.0);
    verts.extend_from_slice(&[tl, tr, br, tl, br, bl]);

    // 4. SV Cursor Ring + Hue & Alpha Thumb Markers
    let cx = sx + sat.clamp(0.0, 1.0) * sw;
    let cy = sy + (1.0 - val.clamp(0.0, 1.0)) * sh;
    push_aa_ring(verts, [cx, cy], 5.5, 1.6, [1.0, 1.0, 1.0, 0.98], 0.2);
    push_aa_ring(verts, [cx, cy], 7.1, 1.0, [0.08, 0.10, 0.14, 0.92], 0.0);

    let hue_x = hx + (hue_deg.rem_euclid(360.0) / 360.0) * hw;
    push_aa_ring(
        verts,
        [hue_x, hy + hh * 0.5],
        5.0,
        1.8,
        [1.0, 1.0, 1.0, 0.98],
        0.2,
    );

    let alp_x = ax + alpha.clamp(0.0, 1.0) * aw;
    push_aa_ring(
        verts,
        [alp_x, ay + ah * 0.5],
        4.5,
        1.6,
        [1.0, 1.0, 1.0, 0.98],
        0.2,
    );
}

/// Appends an anti-aliased stroked circle ring into `UiVectorVertex` list.
pub fn push_aa_ring(
    verts: &mut Vec<UiVectorVertex>,
    center: [f32; 2],
    radius: f32,
    thickness: f32,
    color: [f32; 4],
    emissive: f32,
) {
    let segs = 20usize;
    let half_t = (thickness * 0.5).max(0.4);
    let aa = 1.0f32;
    for s in 0..segs {
        let a0 = (s as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((s + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let p0 = [center[0] + a0.cos() * radius, center[1] + a0.sin() * radius];
        let p1 = [center[0] + a1.cos() * radius, center[1] + a1.sin() * radius];
        push_aa_segment(verts, p0, p1, half_t, aa, color, emissive);
    }
}

/// Appends an anti-aliased line segment with 1px feathered edges into `UiVectorVertex` list.
pub fn push_aa_segment(
    verts: &mut Vec<UiVectorVertex>,
    a: [f32; 2],
    b: [f32; 2],
    half_t: f32,
    aa_t: f32,
    col: [f32; 4],
    emissive: f32,
) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-4 {
        return;
    }
    let nx = -dy / len;
    let ny = dx / len;
    let mk = |pt: [f32; 2], off: f32, ea: f32| UiVectorVertex {
        pos: [pt[0] + nx * off, pt[1] + ny * off],
        uv: [0.5, 0.5],
        color: col,
        edge_alpha: ea,
        emissive,
        material_id: 0.0,
        _pad: 0.0,
    };
    let a_in_l = mk(a, -half_t, 1.0);
    let a_in_r = mk(a, half_t, 1.0);
    let b_in_l = mk(b, -half_t, 1.0);
    let b_in_r = mk(b, half_t, 1.0);
    let a_out_l = mk(a, -(half_t + aa_t), 0.0);
    let a_out_r = mk(a, half_t + aa_t, 0.0);
    let b_out_l = mk(b, -(half_t + aa_t), 0.0);
    let b_out_r = mk(b, half_t + aa_t, 0.0);
    verts.extend_from_slice(&[
        a_in_l, b_in_l, b_in_r, a_in_l, b_in_r, a_in_r, a_out_l, b_out_l, b_in_l, a_out_l, b_in_l,
        a_in_l, a_in_r, b_in_r, b_out_r, a_in_r, b_out_r, a_out_r,
    ]);
}

/// Appends an anti-aliased filled disc into `UiVectorVertex` list.
pub fn push_aa_disc(
    verts: &mut Vec<UiVectorVertex>,
    center: [f32; 2],
    r: f32,
    col: [f32; 4],
    emissive: f32,
) {
    let segs = (r.abs().sqrt() * 7.).ceil().clamp(16., 96.) as usize;
    let aa = 1.05f32;
    let c_v = UiVectorVertex {
        pos: center,
        uv: [0.5, 0.5],
        color: col,
        edge_alpha: 1.0,
        emissive,
        material_id: 0.0,
        _pad: 0.0,
    };
    for s in 0..segs {
        let a0 = (s as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((s + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let mk = |ang: f32, rad: f32, ea: f32| UiVectorVertex {
            pos: [center[0] + ang.cos() * rad, center[1] + ang.sin() * rad],
            uv: [0.5, 0.5],
            color: col,
            edge_alpha: ea,
            emissive,
            material_id: 0.0,
            _pad: 0.0,
        };
        let i0 = mk(a0, r, 1.0);
        let i1 = mk(a1, r, 1.0);
        let o0 = mk(a0, r + aa, 0.0);
        let o1 = mk(a1, r + aa, 0.0);
        verts.extend_from_slice(&[c_v, i0, i1, i0, o0, o1, i0, o1, i1]);
    }
}

/// Appends a solid anti-aliased quad (2 triangles) into `UiVectorVertex` list.
pub fn push_solid_vector_quad(
    verts: &mut Vec<UiVectorVertex>,
    rect: [f32; 4],
    col: [f32; 4],
    emissive: f32,
) {
    let [x, y, w, h] = rect;
    let mk = |px: f32, py: f32| UiVectorVertex {
        pos: [px, py],
        uv: [0.5, 0.5],
        color: col,
        edge_alpha: 1.0,
        emissive,
        material_id: 0.0,
        _pad: 0.0,
    };
    let tl = mk(x, y);
    let tr = mk(x + w, y);
    let br = mk(x + w, y + h);
    let bl = mk(x, y + h);
    verts.extend_from_slice(&[tl, tr, br, tl, br, bl]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_phys_snapped(val_dp: f32, scale: f32, label: &str) {
        let px = val_dp * scale;
        assert!(
            (px - px.round()).abs() < 1e-3,
            "{label} = {val_dp}dp ({px}px) is not snapped to physical px at {scale}x"
        );
    }

    fn assert_rect_snapped_and_inside(
        rect: [f32; 4],
        viewport_w: f32,
        viewport_h: f32,
        scale: f32,
        label: &str,
    ) {
        assert_phys_snapped(rect[0], scale, &format!("{label}.x"));
        assert_phys_snapped(rect[1], scale, &format!("{label}.y"));
        assert_phys_snapped(rect[2], scale, &format!("{label}.w"));
        assert_phys_snapped(rect[3], scale, &format!("{label}.h"));
        assert!(
            rect[0] >= -1e-3
                && rect[1] >= -1e-3
                && rect[0] + rect[2] <= viewport_w + 1e-3
                && rect[1] + rect[3] <= viewport_h + 1e-3,
            "{label} = {rect:?} escaped viewport {viewport_w}x{viewport_h} at {scale}x"
        );
    }

    fn mk_menu_item(
        id: &str,
        label: &str,
        checkable: bool,
        checked: bool,
        submenu: Vec<ContextMenuItem>,
    ) -> ContextMenuItem {
        ContextMenuItem {
            id: id.into(),
            label: label.into(),
            shortcut: Some("Ctrl+D".into()),
            icon: None,
            disabled: false,
            checkable,
            checked,
            radio: false,
            separator: false,
            command: Some(format!("cmd.{id}")),
            submenu,
        }
    }

    #[test]
    fn context_menu_columns_round_each_scrollbar_inset_independently() {
        for (scale, track, gap) in [
            (1.0, 14.0, 7.0),
            (1.25, 18.0, 9.0),
            (1.5, 22.0, 11.0),
            (2.0, 28.0, 14.0),
            (2.5, 36.0, 18.0),
        ] {
            let m = ContextMenuMetrics::for_dpi(scale);
            assert_eq!((m.scrollbar_reserve * scale).round(), track);
            assert_eq!((m.h_sep * scale).round(), gap);
        }
    }

    #[test]
    fn context_menu_quantization_and_clamping_across_dpi_scales() {
        let scales = [1.0f32, 1.25, 1.5, 2.0];
        let vw = 1280.0;
        let vh = 720.0;
        let sub_items = vec![
            mk_menu_item("sub_a", "Submenu Alpha", false, false, Vec::new()),
            mk_menu_item("sub_b", "Submenu Beta", true, true, Vec::new()),
        ];
        let sep = ContextMenuItem {
            id: String::new(),
            label: String::new(),
            shortcut: None,
            icon: None,
            disabled: false,
            checkable: false,
            checked: false,
            radio: false,
            separator: true,
            command: None,
            submenu: Vec::new(),
        };
        let items = vec![
            mk_menu_item("copy", "Duplicate Node", false, false, Vec::new()),
            sep,
            mk_menu_item("more", "More Actions", true, false, sub_items),
        ];

        for &scale in &scales {
            let m = ContextMenuMetrics::for_dpi(scale);
            assert_phys_snapped(m.popup_margin, scale, "popup_margin");
            assert_phys_snapped(m.v_sep, scale, "v_sep");
            assert_phys_snapped(m.h_sep, scale, "h_sep");
            assert_phys_snapped(m.scrollbar_reserve, scale, "scrollbar_reserve");
            assert_phys_snapped(m.icon_size, scale, "icon_size");
            assert_phys_snapped(m.small_icon_size, scale, "small_icon_size");
            assert_phys_snapped(m.text_item_h, scale, "text_item_h");
            assert_phys_snapped(m.icon_item_h, scale, "icon_item_h");
            assert_phys_snapped(m.sep_content_h, scale, "sep_content_h");
            assert_phys_snapped(m.check_box_size, scale, "check_box_size");

            // Anchor near bottom-right corner of 1280x720 to force clamping inside viewport.
            let mut menu = OpenContextMenuState::from_items_with_measure_scaled(
                [1255.0, 700.0],
                Some("viewport_node".into()),
                items.clone(),
                vw,
                vh,
                scale,
                |s, sz| s.chars().count() as f32 * sz * 0.55,
            );
            assert_eq!(menu.levels.len(), 1);
            assert_rect_snapped_and_inside(menu.levels[0].rect, vw, vh, scale, "root_menu");
            for (ii, ir) in menu.levels[0].item_rects.iter().enumerate() {
                assert_rect_snapped_and_inside(*ir, vw, vh, scale, &format!("root_item_{ii}"));
            }

            // Hover the submenu trigger item to open cascading level 1 and verify clamping too.
            let trig = menu.levels[0].item_rects[2];
            menu.update_hover(trig[0] + trig[2] * 0.5, trig[1] + trig[3] * 0.5, vw, vh);
            assert_eq!(menu.levels.len(), 2);
            assert_rect_snapped_and_inside(menu.levels[1].rect, vw, vh, scale, "sub_menu");
            for (ii, ir) in menu.levels[1].item_rects.iter().enumerate() {
                assert_rect_snapped_and_inside(*ir, vw, vh, scale, &format!("sub_item_{ii}"));
            }
        }
    }

    #[test]
    fn combo_color_picker_tooltip_snapping_and_clamping_across_dpi_scales() {
        let scales = [1.0f32, 1.25, 1.5, 2.0];
        let vw = 1280.0;
        let vh = 720.0;
        let edge_anchor = [1180.0, 685.0, 90.0, 26.0];

        for &scale in &scales {
            let combo = OpenComboBoxState::from_node_scaled(
                "combo_1".into(),
                "vm.combo".into(),
                None,
                edge_anchor,
                (0..10).map(|i| format!("Option {i}")).collect(),
                false,
                false,
                "Option 2",
                vw,
                vh,
                scale,
            );
            assert_phys_snapped(combo.row_height, scale, "combo.row_height");
            assert_rect_snapped_and_inside(combo.popover_rect, vw, vh, scale, "combo.popover_rect");
            assert_rect_snapped_and_inside(combo.search_rect, vw, vh, scale, "combo.search_rect");
            assert_rect_snapped_and_inside(combo.list_rect, vw, vh, scale, "combo.list_rect");

            let picker = OpenColorPickerState::from_rgba_scaled(
                "picker_1".into(),
                "vm.color".into(),
                edge_anchor,
                true,
                [0.2, 0.6, 0.9, 1.0],
                vw,
                vh,
                scale,
            );
            assert_rect_snapped_and_inside(
                picker.popover_rect,
                vw,
                vh,
                scale,
                "picker.popover_rect",
            );
            assert_rect_snapped_and_inside(picker.sv_rect, vw, vh, scale, "picker.sv_rect");
            assert_rect_snapped_and_inside(picker.hue_rect, vw, vh, scale, "picker.hue_rect");
            assert_rect_snapped_and_inside(picker.alpha_rect, vw, vh, scale, "picker.alpha_rect");
            assert_rect_snapped_and_inside(picker.hdr_rect, vw, vh, scale, "picker.hdr_rect");

            let mut tip = ActiveTooltipState::default();
            tip.update_target(
                Some("tip_node"),
                "Transform Position".into(),
                "Adjusts world-space translation along local or parent axes.".into(),
                Some("Ctrl+W".into()),
                edge_anchor,
            );
            tip.advance_scaled(0.6, vw, vh, &[], scale);
            assert!(tip.visible);
            assert_rect_snapped_and_inside(tip.popup_rect, vw, vh, scale, "tooltip.popup_rect");
        }
    }

    #[test]
    fn cjk_tooltip_sizes_to_fit_single_and_multiline_text() {
        let anchor = [1200.0, 500.0, 28.0, 24.0];
        let mut cjk = ActiveTooltipState::default();
        cjk.update_target(
            Some("doc_color_theme"),
            "选择色板或直接输入色值".into(),
            String::new(),
            None,
            anchor,
        );
        cjk.advance_scaled(0.6, 1600.0, 960.0, &[], 1.0);
        assert!(cjk.visible);
        assert!(
            cjk.popup_rect[2] >= 148.0,
            "CJK tooltip width {} too narrow for 11-char CJK title",
            cjk.popup_rect[2]
        );
        assert!(cjk.popup_rect[3] >= 28.0);

        let mut long_cjk = ActiveTooltipState::default();
        long_cjk.update_target(
            Some("doc_long"),
            "这是一个用于测试自动折行与气泡高度扩展的超级长中文标题文本避免文字超出边框".into(),
            "附带一条较长的辅助说明文本用于验证双段多行计算".into(),
            Some("Ctrl+Shift+C".into()),
            anchor,
        );
        long_cjk.advance_scaled(0.6, 1600.0, 960.0, &[], 1.0);
        assert!(
            long_cjk.popup_rect[3] >= 60.0,
            "expected wrapped height, got {}",
            long_cjk.popup_rect[3]
        );
    }
}
