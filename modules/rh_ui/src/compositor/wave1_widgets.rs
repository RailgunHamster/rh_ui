//! Wave 1 Desktop Interactive Widgets, Popovers, Scrollbars & Subtree Patching (`compositor/wave1_widgets.rs`).

use super::*;

// Whole-pixel menu text accumulates advances in 26.6 fixed point. Whitespace
// starts a fresh run, so rounding one word cannot shift the next column.
fn menu_run_width_px(advances: impl Iterator<Item = (bool, f32)>) -> f32 {
    let mut width = 0.0;
    let mut run = 0.0_f32;
    for (blank, advance_px) in advances {
        if blank {
            width += (run / 64.0).round();
            run = 0.0;
        }
        run += (advance_px * 64.0).round();
    }
    width + (run / 64.0).round()
}

#[test]
fn menu_width_preserves_fractional_advances_until_a_space() {
    let measure = |pairs: &[(bool, f32)]| menu_run_width_px(pairs.iter().copied());
    assert_eq!(measure(&[(false, 10.245), (false, 4.25)]), 15.0);
    assert_eq!(measure(&[(false, 10.3), (true, 4.3)]), 14.0);
    assert_eq!(measure(&[(false, 10.7), (true, 4.3), (false, 4.3)]), 20.0);
}

pub(super) fn menu_measurer<'a>(
    atlas: &'a mut MsdfGlyphAtlas,
    cov_atlas: &'a mut CoverageGlyphAtlas,
    dpi_scale: f32,
    time_s: f32,
) -> impl FnMut(&str, f32) -> f32 + 'a {
    move |text, font_size| {
        let scale = crate::style::normalize_dpi_scale(dpi_scale);
        let px = font_size * scale;
        // Keep subpixel, rich, wrapped and fallback text on the full layout path.
        if px > 20.0 && !text.contains(['[', '<', '\n', '\r', '\t']) {
            let shaped = atlas.engine.shape_text(text, font_size);
            if !shaped.glyphs.is_empty()
                && shaped.missing_glyph_count == 0
                && shaped.fallback_glyph_count == 0
                && shaped.total_advance_x < 4096.0
            {
                return menu_run_width_px(shaped.glyphs.iter().map(|glyph| {
                    let blank = text
                        .get(glyph.cluster as usize..)
                        .and_then(|tail| tail.chars().next())
                        .is_some_and(char::is_whitespace);
                    (blank, glyph.x_advance * scale)
                })) / scale;
            }
        }
        let laid = layout_rich_text(
            atlas,
            cov_atlas,
            text,
            Some(4096.0),
            [1.0; 4],
            font_size,
            1.28,
            rh_text::FontFamilyKind::Ui,
            400,
            0.0,
            0.0,
            "left",
            false,
            dpi_scale,
            true,
            time_s,
            None,
        );
        laid.width
    }
}

/// Reuse equality only within one load, after World revalidation.
pub(super) enum TemplateMatch {
    Unchanged,
    Branch(Vec<usize>),
}
use crate::code_editor::{CodeEditorState, CodeLanguage};
use crate::color_ramp::ColorRampState;
use crate::curve_editor::CurveEditorState;
use crate::editor_widgets::{
    ContextMenuItem, ContextMenuMetrics, MenuIndent, MenuIndents, OpenComboBoxState,
    OpenContextMenuState,
};
use crate::style::{
    normalize_dpi_scale, snap_dp_to_physical_px, snap_rect_dp, snap_size_rect_dp, snap_stroke_dp,
};
use crate::widget_theme::{
    CodeEditorTheme, ColorRampTheme, CurveEditorTheme, GamepadNavAction, InertiaState,
    TouchGestureEvent,
};

#[derive(Clone, Debug)]
pub(super) struct ScrollbarHitEntry {
    pub node_id: String,
    pub vertical: bool,
    pub max_scroll: f32,
    pub track_rect: [f32; 4],
    pub thumb_rect: [f32; 4],
    // Same min/max bounds as the paint commands. Keep track and thumb
    // dimensions intact for page-step and drag calculations.
    clip: [f32; 4],
}

impl ScrollbarHitEntry {
    pub fn contains_point(&self, px: f32, py: f32) -> bool {
        self.visible_hit(self.track_rect, px, py)
    }

    pub fn contains_thumb(&self, px: f32, py: f32) -> bool {
        self.visible_hit(self.thumb_rect, px, py)
    }

    fn visible_hit(&self, rect: [f32; 4], px: f32, py: f32) -> bool {
        let [left, top, right, bottom] = self.clip;
        if !(left <= px && px < right && top <= py && py < bottom) {
            return false;
        }
        let [x, y, width, height] = rect;
        // Padding must not make an entirely clipped track or thumb clickable.
        if x >= right || x + width <= left || y >= bottom || y + height <= top {
            return false;
        }
        let [l, t, r, b] = if self.vertical {
            [2.5, 2.0, 4.0, 2.0]
        } else {
            [2.0, 2.5, 2.0, 4.0]
        };
        px >= x - l && px <= x + width + r && py >= y - t && py <= y + height + b
    }
}
#[derive(Deserialize)]
struct WireMenuItem {
    #[serde(default)]
    indent: u8,
    #[serde(default)]
    submenu: Vec<Self>,
    #[serde(flatten)]
    item: ContextMenuItem,
}

impl WireMenuItem {
    fn unpack(mut self) -> (ContextMenuItem, MenuIndent) {
        let (items, children) = self.submenu.into_iter().map(Self::unpack).unzip();
        self.item.submenu = items;
        (
            self.item,
            MenuIndent {
                depth: self.indent,
                children,
            },
        )
    }
}

#[derive(Deserialize)]
struct ContextMenuPayload {
    #[serde(default)]
    x: Option<f32>,
    #[serde(default)]
    y: Option<f32>,
    #[serde(default, alias = "targetNodeId")]
    target_node_id: Option<String>,
    #[serde(default)]
    items: Vec<WireMenuItem>,
    #[serde(default, alias = "openSubmenuPath")]
    open_submenu_path: Vec<String>,
}

impl UniversalUiRuntime {
    pub fn register_curve_editor(&mut self, id: impl Into<String>, mut curve: CurveEditorState) {
        let key = id.into();
        curve.id = key.clone();
        self.curve_editors.insert(key, curve);
        self.invalidate_ui_state();
    }

    pub fn curve_editor(&self, id: &str) -> Option<&CurveEditorState> {
        self.curve_editors.get(id)
    }

    pub fn curve_editor_mut(&mut self, id: &str) -> Option<&mut CurveEditorState> {
        self.invalidate_ui_state();
        self.curve_editors.get_mut(id)
    }

    pub fn register_color_ramp(&mut self, id: impl Into<String>, mut ramp: ColorRampState) {
        let key = id.into();
        ramp.id = key.clone();
        self.color_ramps.insert(key, ramp);
        self.invalidate_ui_state();
    }

    pub fn color_ramp(&self, id: &str) -> Option<&ColorRampState> {
        self.color_ramps.get(id)
    }

    pub fn color_ramp_mut(&mut self, id: &str) -> Option<&mut ColorRampState> {
        self.invalidate_ui_state();
        self.color_ramps.get_mut(id)
    }

    pub fn register_code_editor(&mut self, id: impl Into<String>, mut code: CodeEditorState) {
        let key = id.into();
        code.id = key.clone();
        self.code_editors.insert(key, code);
        self.invalidate_ui_state();
    }

    pub fn code_editor(&self, id: &str) -> Option<&CodeEditorState> {
        self.code_editors.get(id)
    }

    pub fn code_editor_mut(&mut self, id: &str) -> Option<&mut CodeEditorState> {
        self.invalidate_ui_state();
        self.code_editors.get_mut(id)
    }

    pub fn open_context_menu(
        &mut self,
        px: f32,
        py: f32,
        target_node_id: Option<String>,
        items: Vec<ContextMenuItem>,
    ) {
        self.open_context_menu_with_path(px, py, target_node_id, items, Vec::new());
    }

    pub fn open_context_menu_with_path(
        &mut self,
        px: f32,
        py: f32,
        target_node_id: Option<String>,
        items: Vec<ContextMenuItem>,
        open_submenu_path: Vec<String>,
    ) {
        self.open_menu_with_indents(
            px,
            py,
            target_node_id,
            items,
            open_submenu_path,
            MenuIndents::default(),
        );
    }

    fn open_menu_with_indents(
        &mut self,
        px: f32,
        py: f32,
        target_node_id: Option<String>,
        items: Vec<ContextMenuItem>,
        open_submenu_path: Vec<String>,
        indents: MenuIndents,
    ) {
        self.menu_indents = indents;
        if items.is_empty() {
            self.open_context_menu = None;
            return;
        }
        let dpi_scale = self.dpi_scale;
        let time_s = self.time_s;
        let atlas = &mut self.atlas;
        let cov_atlas = &mut self.coverage_atlas;
        // A release at the opening location is not a request to expand
        // whichever row ended up under the cursor after viewport clamping.
        self.wait_for_menu_motion = open_submenu_path.is_empty().then_some([px, py]);
        self.open_context_menu = Some(OpenContextMenuState::from_indented_items(
            [px, py],
            target_node_id,
            items,
            self.env.viewport_w,
            self.env.viewport_h,
            dpi_scale,
            &open_submenu_path,
            &mut self.menu_indents,
            menu_measurer(atlas, cov_atlas, dpi_scale, time_s),
        ));
        self.invalidate_ui_state();
    }

    /// Returns `true` when keyboard focus currently resides in a text-editable control.
    pub fn is_text_input_focused(&self) -> bool {
        let Some(fid) = self.focused_id.as_deref() else {
            return false;
        };
        if self.text_editors.contains_key(fid)
            || self.code_editors.contains_key(fid)
            || self
                .drag_number_edit
                .as_ref()
                .is_some_and(|e| e.node_id == fid)
        {
            return true;
        }
        if let Some(ref combo) = self.open_combo_box {
            if combo.searchable
                && (fid == combo.node_id || fid == format!("__combo_search__{}", combo.node_id))
            {
                return true;
            }
        }
        false
    }

    /// Synchronizes `__rh.pointer_button`, `__rh.key_mods`, and `__rh.context_menu_json` from `ViewModel`.
    pub(super) fn sync_vm_input_channels(&mut self) {
        if let Some(s) = self.view_model.strings.get("__rh.pointer_button") {
            let low = s.trim().to_ascii_lowercase();
            self.pointer_button = match low.as_str() {
                "2" | "middle" | "mmb" => 2,
                "3" | "4" | "right" | "rmb" => 3,
                _ => 1,
            };
        } else if let Some(&f) = self.view_model.floats.get("__rh.pointer_button") {
            let b = f.round() as i32;
            self.pointer_button = match b {
                2 => 2,
                3 | 4 => 3,
                _ => 1,
            };
        }

        if let Some(mods) = self.view_model.strings.get("__rh.key_mods") {
            let low = mods.to_ascii_lowercase();
            self.input_shift_held = low.contains("shift");
            self.input_ctrl_held = low.contains("ctrl") || low.contains("cmd");
            self.input_alt_held = low.contains("alt");
        }

        if let Some(raw) = self
            .view_model
            .strings
            .get("__rh.context_menu_json")
            .cloned()
        {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                trimmed.hash(&mut h);
                let sig = h.finish();
                if self.last_context_menu_json_hash != Some(sig) {
                    self.last_context_menu_json_hash = Some(sig);
                    if let Ok(payload) = serde_json::from_str::<ContextMenuPayload>(trimmed) {
                        let px = payload.x.unwrap_or(self.human_cursor[0]);
                        let py = payload.y.unwrap_or(self.human_cursor[1]);
                        let (items, rows) =
                            payload.items.into_iter().map(WireMenuItem::unpack).unzip();
                        self.open_menu_with_indents(
                            px,
                            py,
                            payload.target_node_id,
                            items,
                            payload.open_submenu_path,
                            MenuIndents::new(rows),
                        );
                    } else if let Ok(wire) = serde_json::from_str::<Vec<WireMenuItem>>(trimmed) {
                        let (items, rows) = wire.into_iter().map(WireMenuItem::unpack).unzip();
                        self.open_menu_with_indents(
                            self.human_cursor[0],
                            self.human_cursor[1],
                            None,
                            items,
                            Vec::new(),
                            MenuIndents::new(rows),
                        );
                    }
                }
            } else {
                self.last_context_menu_json_hash = None;
            }
        }

        if let Some(raw_tg) = self.view_model.strings.get("__rh.touch_gesture").cloned() {
            let trimmed = raw_tg.trim();
            if !trimmed.is_empty() {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                trimmed.hash(&mut h);
                let sig = h.finish();
                if self.last_touch_gesture_sig != Some(sig) {
                    self.last_touch_gesture_sig = Some(sig);
                    if let Ok(gesture) = serde_json::from_str::<TouchGestureEvent>(trimmed) {
                        self.dispatch_touch_gesture(gesture);
                    }
                }
            } else {
                self.last_touch_gesture_sig = None;
            }
        }
    }

    fn resolve_complex_widget_source(&self, node_id: &str, attr_key: &str) -> String {
        self.template
            .as_ref()
            .and_then(|t| find_template_attr(t, node_id, attr_key))
            .unwrap_or_else(|| node_id.to_string())
    }

    pub(super) fn apply_touch_pan_to_target(&mut self, node_id: &str, dx: f32, dy: f32) -> bool {
        let info_tag = self
            .last_packet
            .nodes
            .iter()
            .find(|n| n.id == node_id)
            .map(|n| n.tag.to_ascii_lowercase());
        if info_tag.as_deref() == Some("nodegraphcanvas") || self.node_graphs.contains_key(node_id)
        {
            let gk = if self.node_graphs.contains_key(node_id) {
                node_id.to_string()
            } else {
                self.resolve_complex_widget_source(node_id, "source")
            };
            if let Some(g) = self.node_graphs.get_mut(&gk) {
                let evt = g.handle_touch_pan(dx, dy);
                self.push_widget_event(evt);
                self.invalidate_ui_state();
                return true;
            }
        }
        if info_tag.as_deref() == Some("timelinecanvas") || self.timelines.contains_key(node_id) {
            let tk = if self.timelines.contains_key(node_id) {
                node_id.to_string()
            } else {
                self.resolve_complex_widget_source(node_id, "source")
            };
            if let Some(tl) = self.timelines.get_mut(&tk) {
                let evt = tl.handle_touch_pan(dx, dy);
                self.push_widget_event(evt);
                self.invalidate_ui_state();
                return true;
            }
        }
        if info_tag.as_deref() == Some("curveeditor") || self.curve_editors.contains_key(node_id) {
            let ck = if self.curve_editors.contains_key(node_id) {
                node_id.to_string()
            } else {
                self.resolve_complex_widget_source(node_id, "source")
            };
            if let Some(c) = self.curve_editors.get_mut(&ck) {
                let evt = c.handle_touch_pan(dx, dy);
                self.push_widget_event(evt);
                self.invalidate_ui_state();
                return true;
            }
        }
        let cur = *self.scroll_offsets.get(node_id).unwrap_or(&0.0);
        let max_scroll = self
            .scrollbar_hits
            .iter()
            .find(|s| s.node_id == node_id && s.vertical)
            .map(|s| s.max_scroll);
        let next_raw = (cur - dy).max(0.0);
        let next = match max_scroll {
            Some(ms) => next_raw.min(ms),
            None => next_raw,
        };
        if (next - cur).abs() > 1e-4 {
            self.scroll_offsets.insert(node_id.to_string(), next);
            if let Some(ed) = self.text_editors.get_mut(node_id) {
                ed.scroll_y = next;
            }
            if let Some(ce) = self.code_editors.get_mut(node_id) {
                ce.editor.scroll_y = next;
            }
            self.invalidate_ui_state();
            return true;
        }
        false
    }

    pub fn dispatch_gamepad_nav(&mut self, action: GamepadNavAction) -> Vec<String> {
        let mut target: Option<(String, String, [f32; 4])> = None;
        if let Some(ref fid) = self.focused_id {
            if let Some((base, _)) = fid.split_once("_node_") {
                if let Some(n) = self.last_packet.nodes.iter().find(|n| n.id == base) {
                    target = Some((n.id.clone(), n.tag.to_ascii_lowercase(), n.rect));
                }
            }
            if target.is_none() {
                if let Some(n) = self.last_packet.nodes.iter().find(|n| &n.id == fid) {
                    target = Some((n.id.clone(), n.tag.to_ascii_lowercase(), n.rect));
                }
            }
        }
        if target.is_none() {
            if let Some(n) = self.last_packet.nodes.iter().find(|n| {
                matches!(
                    n.tag.to_ascii_lowercase().as_str(),
                    "nodegraphcanvas"
                        | "timelinecanvas"
                        | "curveeditor"
                        | "colorramp"
                        | "virtualtreedatagrid"
                        | "treedatagrid"
                )
            }) {
                target = Some((n.id.clone(), n.tag.to_ascii_lowercase(), n.rect));
                self.focused_id = Some(n.id.clone());
                self.focus_ring_visible = true;
            }
        }
        let Some((nid, tag_low, rect)) = target else {
            return Vec::new();
        };
        let src_key = self.resolve_complex_widget_source(&nid, "source");
        let evs = match tag_low.as_str() {
            "nodegraphcanvas" => {
                let gk = if self.node_graphs.contains_key(&src_key) {
                    src_key
                } else {
                    nid.clone()
                };
                self.node_graphs
                    .get_mut(&gk)
                    .map(|g| g.handle_gamepad_nav(rect, action))
                    .unwrap_or_default()
            }
            "timelinecanvas" => {
                let tk = if self.timelines.contains_key(&src_key) {
                    src_key
                } else {
                    nid.clone()
                };
                self.timelines
                    .get_mut(&tk)
                    .map(|tl| tl.handle_gamepad_nav(rect, action))
                    .unwrap_or_default()
            }
            "curveeditor" => {
                let ck = if self.curve_editors.contains_key(&src_key) {
                    src_key
                } else {
                    nid.clone()
                };
                self.curve_editors
                    .get_mut(&ck)
                    .map(|c| c.handle_gamepad_nav(rect, action))
                    .unwrap_or_default()
            }
            "colorramp" => {
                let rk = if self.color_ramps.contains_key(&src_key) {
                    src_key
                } else {
                    nid.clone()
                };
                self.color_ramps
                    .get_mut(&rk)
                    .map(|r| r.handle_gamepad_nav(action))
                    .unwrap_or_default()
            }
            "virtualtreedatagrid" | "treedatagrid" => {
                let gk = if self.tree_grids.contains_key(&src_key) {
                    src_key
                } else {
                    nid.clone()
                };
                self.tree_grids
                    .get_mut(&gk)
                    .map(|g| g.handle_gamepad_nav(action))
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        };
        for e in &evs {
            self.push_widget_event(e.clone());
        }
        if !evs.is_empty() {
            self.invalidate_ui_state();
        }
        evs
    }

    pub fn dispatch_touch_gesture(&mut self, gesture: TouchGestureEvent) -> Vec<String> {
        let (cx, cy) = match gesture {
            TouchGestureEvent::Pinch { cx, cy, .. }
            | TouchGestureEvent::Pan { cx, cy, .. }
            | TouchGestureEvent::PanEnd { cx, cy, .. } => (cx, cy),
        };
        let Some([cx, cy]) = self.presented_point(cx, cy) else {
            return Vec::new();
        };
        let mut target: Option<(String, String, [f32; 4], Option<String>)> = None;
        for (info, style) in self.pointer_entries().iter().rev() {
            let tag_low = info.tag.to_ascii_lowercase();
            let supports_touch = matches!(
                tag_low.as_str(),
                "nodegraphcanvas"
                    | "timelinecanvas"
                    | "curveeditor"
                    | "virtualtreedatagrid"
                    | "treedatagrid"
                    | "virtuallist"
                    | "richtexteditor"
                    | "codeeditor"
            ) || style.overflow == UiOverflow::Scroll;
            if !supports_touch {
                continue;
            }
            let Some([lx, ly]) = style.input_sample(info.clip_rect, cx, cy) else {
                continue;
            };
            if lx >= info.rect[0]
                && ly >= info.rect[1]
                && lx <= info.rect[0] + info.rect[2]
                && ly <= info.rect[1] + info.rect[3]
            {
                target = Some((info.id.clone(), tag_low, info.rect, info.on_click.clone()));
                break;
            }
        }
        let Some((nid, tag_low, rect, on_click)) = target else {
            return Vec::new();
        };
        let mut events = Vec::new();
        match gesture {
            TouchGestureEvent::Pinch { scale_factor, .. } => {
                self.touch_inertia.remove(&nid);
                if tag_low == "nodegraphcanvas" {
                    let gkey = on_click
                        .as_deref()
                        .and_then(|c| c.strip_prefix("ui.graph.hit:"))
                        .unwrap_or(&nid);
                    if let Some(g) = self.node_graphs.get_mut(gkey) {
                        events.push(g.handle_pinch_zoom(rect, cx, cy, scale_factor));
                    }
                } else if tag_low == "timelinecanvas" {
                    let tkey = on_click
                        .as_deref()
                        .and_then(|c| c.strip_prefix("ui.timeline.hit:"))
                        .unwrap_or(&nid);
                    if let Some(tl) = self.timelines.get_mut(tkey) {
                        events.push(tl.handle_pinch_zoom(rect, cx, scale_factor));
                    }
                } else if tag_low == "curveeditor" {
                    let ckey = on_click
                        .as_deref()
                        .and_then(|c| c.strip_prefix("ui.curve.hit:"))
                        .unwrap_or(&nid);
                    if let Some(c) = self.curve_editors.get_mut(ckey) {
                        events.push(c.handle_pinch_zoom(rect, cx, cy, scale_factor));
                    }
                }
            }
            TouchGestureEvent::Pan { dx, dy, .. } => {
                self.touch_inertia.remove(&nid);
                self.apply_touch_pan_to_target(&nid, dx, dy);
            }
            TouchGestureEvent::PanEnd { vx, vy, .. } => {
                if vx.hypot(vy) >= 2.0 {
                    self.touch_inertia
                        .insert(nid.clone(), InertiaState::new(vx, vy));
                    self.invalidate_ui_state();
                }
            }
        }
        for e in &events {
            self.push_widget_event(e.clone());
        }
        if !events.is_empty() {
            self.invalidate_ui_state();
        }
        events
    }

    pub(super) fn patch_rhui_wrapper(&mut self, rhui_text: &str) -> Result<u64, String> {
        let patch_node = parse_rhui(rhui_text)?;
        if let Some(expected) = patch_node.attrs.get("generation") {
            if expected.parse::<u64>().ok() != Some(self.template_generation()) {
                return Err("stale RHUI generation".into());
            }
        }
        let target_id = patch_node
            .attrs
            .get("target")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| patch_node.id.clone());
        let replacement = patch_node
            .children
            .into_iter()
            .next()
            .ok_or_else(|| "<RhPatch> requires a replacement child element".to_string())?;
        self.apply_subtree_replacement(&target_id, replacement)
    }

    /// Incrementally patches a single subtree (`target_id`) in `self.template` without clearing
    /// sibling retainers, focus, or scroll offsets (`M02.10`).
    pub fn patch_subtree_rhui(
        &mut self,
        target_id: &str,
        fragment_xml: &str,
    ) -> Result<u64, String> {
        let replacement = parse_rhui(fragment_xml)?;
        self.apply_subtree_replacement(target_id, replacement)
    }

    // Match the old, already resolved leaves by ID, never by program slot.
    // The parent is rebuilt so Taffy sees the new order, including flow layout.
    pub(super) fn match_leaf_layouts(
        &mut self,
        next: &UiTemplateNode,
        prior: &[u8],
        unchanged: bool,
    ) -> Option<Vec<Option<tf::NodeId>>> {
        fn plain(n: &UiTemplateNode) -> bool {
            n.attrs.is_empty()
                && n.bindings.is_empty()
                && n.variant_overrides.is_empty()
                && n.condition_expr.is_none()
                && n.loc_key.is_none()
                && n.loc_asset.is_none()
                && n.text.is_none()
                && n.space == UiPanelSpace::ScreenHud2D
                && matches!(n.tag.as_str(), "Panel" | "ProgressRing" | "ProgressBar")
        }
        fn same(a: &UiTemplateNode, b: &UiTemplateNode) -> bool {
            a.inline_style == b.inline_style
                && same_declaration_except_id(a, b)
                && match (&a.style_plan, &b.style_plan) {
                    (Some(x), Some(y)) => x.same_program(y),
                    (None, None) => true,
                    _ => false,
                }
        }
        let old = self.template.as_deref()?;
        if next.tag != "Panel"
            || !plain(next)
            || old.id != next.id
            || !same(old, next)
            || old.world_slot.is_some()
            || next.world_slot.is_some()
            || self.persistent_layout.node_ids.len() != old.children.len() + 1
        {
            return None;
        }
        let masks = self.world_bindings.paint_masks()?;
        // Taffy's order is only a hint into the old siblings. Check the
        // authored ID and uniqueness before accepting it (e.g. grid order
        // may differ). No second ID map is needed on document replacement.
        let layout = &mut self.persistent_layout;
        let mut used = vec![false; old.children.len()];
        let mut matches = Vec::with_capacity(next.children.len());
        let compatible = |a: &UiTemplateNode, b: &UiTemplateNode| match (a.world_slot, b.world_slot)
        {
            (Some(x), Some(y)) => prior
                .get(x as usize)
                .zip(masks.get(y as usize))
                .is_some_and(|(x, y)| x == y),
            (None, None) => true,
            _ => false,
        };
        let mut misses = 0;
        for n in &next.children {
            let id = *layout.node_ids.get(n.id.as_str())?;
            let pos = layout.taffy.layout(id).ok()?.order as usize;
            let a = old.children.get(pos)?;
            if used[pos]
                || a.id != n.id
                || n.id == next.id
                || !a.children.is_empty()
                || !n.children.is_empty()
                || !plain(a)
                || !plain(n)
            {
                return None;
            }
            used[pos] = true;
            // Equality covers every authored input, ID, program and slot in order.
            // Still validate the actual Taffy children and eligibility above.
            if unchanged || (compatible(a, n) && same(a, n)) {
                matches.push(Some(id));
            } else {
                misses += 1;
                matches.push(None);
            }
        }
        if misses <= next.children.len() / 2 {
            return Some(matches);
        }

        // All occupants may move even though the layout at each position is unchanged.
        // The ID pass proved uniqueness and membership. Check the entire permutation
        // before changing any Taffy key. The ordinary root walk rebinds World outputs.
        if old.children.len() != next.children.len() {
            return None;
        }
        for ((a, b), dst) in old.children.iter().zip(&next.children).zip(&mut matches) {
            if !compatible(a, b) || !same(a, b) {
                return None;
            }
            let id = *layout.node_ids.get(a.id.as_str())?;
            let ctx = layout.taffy.get_node_context(id)?;
            if ctx.node_id != a.id || ctx.layout_slot.is_some() || ctx.world_slot != a.world_slot {
                return None;
            }
            *dst = Some(id);
        }
        for (child, slot) in next.children.iter().zip(&matches) {
            let id = slot.expect("checked layout slot");
            *layout
                .node_ids
                .get_mut(child.id.as_str())
                .expect("checked permutation") = id;
            let ctx = layout
                .taffy
                .get_node_context_mut(id)
                .expect("checked layout context");
            ctx.node_id.clone_from(&child.id);
        }
        Some(matches)
    }

    pub(super) fn compare_template(&mut self, next: &UiTemplateNode) -> Option<TemplateMatch> {
        // A single splice can cover every style edit under its lowest common
        // ancestor. Reject structural changes even inside that subtree.
        fn compare<'a>(
            old: &UiTemplateNode,
            new: &'a UiTemplateNode,
        ) -> Result<Option<&'a str>, ()> {
            if old.world_slot != new.world_slot || !only_style_node(old, new) {
                return Err(());
            }
            let same = match (&old.style_plan, &new.style_plan) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same_program(b),
                _ => false,
            };
            let mut branch =
                (!same || old.inline_style != new.inline_style).then_some(new.id.as_str());
            for (a, b) in old.children.iter().zip(&new.children) {
                if let Some(id) = compare(a, b)? {
                    branch = Some(if branch.is_some() { &new.id } else { id });
                }
            }
            Ok(branch)
        }
        // Replacing the document drops the old widget contract, including
        // layout overrides on siblings outside the authored style change.
        if self.extension.installed() {
            return None;
        }
        match compare(self.template.as_deref()?, next).ok()? {
            None => Some(TemplateMatch::Unchanged),
            Some(id) => self.unique_branch(id).map(TemplateMatch::Branch),
        }
    }

    pub(super) fn unique_branch(&mut self, id: &str) -> Option<Vec<usize>> {
        let root = self.template.as_deref()?;
        if root.id == id || !self.retainer_id_map.is_empty() || self.bound.starts.is_empty() {
            return None;
        }
        if self.checked_ids_generation != Some(self.template_generation) {
            unique_ids(root, &mut HashSet::with_capacity(root.children.len() + 1)).ok()?;
            self.checked_ids_generation = Some(self.template_generation);
        }
        let mut path = Vec::new();
        find_branch(root, id, &mut path)?;
        Some(path)
    }

    fn try_style_patch(&mut self, patch: &UiTemplateNode, path: &mut Vec<usize>) -> bool {
        if !self.retainer_id_map.is_empty() || !self.world_bindings.can_reuse_program() {
            return false;
        }
        let Some(root) = self.template.as_mut().and_then(Arc::get_mut) else {
            return false;
        };
        // A first patch after a document load checks uniqueness once. Every
        // structural patch revalidates before commit, style edits preserve all IDs.
        if self.checked_ids_generation != Some(self.template_generation)
            && unique_ids(root, &mut HashSet::with_capacity(root.children.len() + 1)).is_err()
        {
            return false;
        }
        if find_branch(root, &patch.id, path).is_none() {
            return false;
        }
        let Some(live) = path
            .iter()
            .rev()
            .try_fold(root, |n, &i| n.children.get_mut(i))
        else {
            return false;
        };
        // World compilation strips source expressions but never changes child order.
        // Acquire both exclusive borrows and compare against the authored version
        // before touching either tree. Shared snapshots use the existing CoW path.
        if let Some(original) = &mut self.world_bindings.original {
            let Some(raw) = Arc::get_mut(original) else {
                return false;
            };
            let Some(old) = path
                .iter()
                .rev()
                .try_fold(raw, |n, &i| n.children.get_mut(i))
            else {
                return false;
            };
            if !only_style(old, patch) {
                return false;
            }
            copy_styles(old, patch);
        } else if !only_style(live, patch) {
            return false;
        }
        copy_styles(live, patch);
        true
    }

    fn apply_subtree_replacement(
        &mut self,
        target_id: &str,
        mut replacement: UiTemplateNode,
    ) -> Result<u64, String> {
        let t0_ns = crate::monotonic_now_ns();
        if self.world_bindings.active() && self.world_bindings.original.is_none() {
            return Err("replace the entire cooked RHUI asset, including its program".into());
        }
        replacement.compile_expressions();
        crate::style::prepared::PreparedStyles::prepare_source(&mut replacement)?;
        let sampled = self.world_bindings.sampled_revision();
        let mut path = Vec::new();
        let previous = if target_id == replacement.id
            && self.try_style_patch(&replacement, &mut path)
        {
            // The old topology is identical. rebuild_branch reads the old geometry,
            // computed styles and paint ranges from Taffy and the displayed packet.
            load_stage!("style_patch");
            self.template.as_ref().unwrap().clone()
        } else {
            path.clear();
            let previous = self
                .template
                .as_ref()
                .ok_or("no active template loaded to patch")?
                .clone();
            let mut root_arc = self
                .world_bindings
                .original
                .clone()
                .unwrap_or_else(|| previous.clone());
            let root = Arc::make_mut(&mut root_arc);
            let mut touched_ids = Vec::new();
            if !replace_template_subtree(root, target_id, &replacement, &mut touched_ids, &mut path)
            {
                return Err(format!("patch target '{target_id}' not found"));
            }
            unique_ids(root, &mut HashSet::with_capacity(root.children.len() + 1))?;
            root.compile_expressions();
            self.world_bindings.compile_tree(root)?;
            self.vm_slots = crate::vm_slots::VmSlotRegistry::build_from_template(root);
            self.template = Some(root_arc);
            for tid in &touched_ids {
                if let Some(rid) = self.retainer_id_map.get(tid) {
                    self.retainer_hashes.remove(rid);
                    self.retainer_synth_cache.remove(rid);
                    self.retainer_cpu_cache.remove(rid);
                }
            }
            previous
        };
        self.template_generation = self.template_generation.wrapping_add(1);
        self.checked_ids_generation = Some(self.template_generation);
        self.last_rhui_hash = 0;
        self.last_rhui_len = 0;
        self.sync_template_editors(&replacement);
        self.build_frame_inner(
            0.,
            None,
            Some(binding_updates::SourcePatch {
                previous: &previous,
                path: &path,
                sampled,
            }),
        );
        // Keep untouched sibling retainers cached; clear only touched path once after preview if needed
        let us = crate::monotonic_now_ns().saturating_sub(t0_ns) / 1_000;
        self.last_rhui_reload_us = us;
        self.last_packet.last_rhui_reload_us = us;
        Ok(us)
    }

    pub(super) fn sync_specialized_wave1_node(&mut self, node: &UiTemplateNode, tag_low: &str) {
        if tag_low == "curveeditor" {
            let key = node
                .attrs
                .get("source")
                .filter(|k| {
                    self.curve_editors.contains_key(*k) || self.view_model.strings.contains_key(*k)
                })
                .cloned()
                .unwrap_or_else(|| node.id.clone());
            if let Some(src_key) = node.attrs.get("source") {
                if let Some(json_str) = self.view_model.strings.get(src_key).cloned() {
                    if !json_str.trim().is_empty() {
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        json_str.hash(&mut h);
                        let sig = h.finish();
                        if self.curve_editor_source_hashes.get(&key).copied() != Some(sig) {
                            self.curve_editor_source_hashes.insert(key.clone(), sig);
                            if let Ok(c) = CurveEditorState::from_json_str(&key, &json_str) {
                                self.curve_editors.insert(key.clone(), c);
                            }
                        }
                    }
                }
            }
            self.curve_editors
                .entry(key.clone())
                .or_insert_with(|| CurveEditorState::with_default_channel(&key));
        } else if tag_low == "colorramp" {
            let key = node
                .attrs
                .get("source")
                .filter(|k| {
                    self.color_ramps.contains_key(*k) || self.view_model.strings.contains_key(*k)
                })
                .cloned()
                .unwrap_or_else(|| node.id.clone());
            if let Some(src_key) = node.attrs.get("source") {
                if let Some(json_str) = self.view_model.strings.get(src_key).cloned() {
                    if !json_str.trim().is_empty() {
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        json_str.hash(&mut h);
                        let sig = h.finish();
                        if self.color_ramp_source_hashes.get(&key).copied() != Some(sig) {
                            self.color_ramp_source_hashes.insert(key.clone(), sig);
                            if let Ok(r) = ColorRampState::from_json_str(&key, &json_str) {
                                self.color_ramps.insert(key.clone(), r);
                            }
                        }
                    }
                }
            }
            self.color_ramps
                .entry(key.clone())
                .or_insert_with(|| ColorRampState::new(&key));
        } else if tag_low == "codeeditor" {
            let lang = node
                .attrs
                .get("lang")
                .or_else(|| node.attrs.get("language"))
                .map(|s| CodeLanguage::from_attr(s))
                .unwrap_or(CodeLanguage::Slang);
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .or_else(|| node.attrs.get("vm-key"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Code_{}", node.id));
            if !self.view_model.strings.contains_key(&vm_key) {
                if let Some(ref raw) = node.text {
                    if !raw.is_empty() {
                        self.view_model.set_string(vm_key.clone(), raw.clone());
                    }
                }
            }
            let vm_val = self
                .view_model
                .strings
                .get(&vm_key)
                .cloned()
                .unwrap_or_default();
            let ce = self
                .code_editors
                .entry(node.id.clone())
                .or_insert_with(|| CodeEditorState::new(node.id.clone(), lang, &vm_val));
            ce.language = lang;
            if ce.editor.ime_composition().is_none() && ce.editor.text() != vm_val {
                ce.editor.set_text_silent(&vm_val);
            }
            let diag_raw = node
                .bindings
                .get("diagnostics")
                .or_else(|| node.attrs.get("diagnostics"))
                .and_then(|k| {
                    self.view_model
                        .strings
                        .get(k)
                        .cloned()
                        .or_else(|| Some(k.clone()))
                });
            if let Some(djson) = diag_raw {
                let trimmed = djson.trim();
                if trimmed.starts_with('[') {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    trimmed.hash(&mut h);
                    let sig = h.finish();
                    if self.code_editor_source_hashes.get(&node.id).copied() != Some(sig) {
                        self.code_editor_source_hashes.insert(node.id.clone(), sig);
                        let _ = ce.set_diagnostics_json(trimmed);
                    }
                }
            }
        }
    }

    pub(super) fn emit_radio_button_widget(
        &self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, rh] = rect;
        let selected = ctx.attrs.get("__radio_selected").is_some_and(|v| v == "1");
        let dark = Self::is_light_text_theme(&ctx.style);
        let is_hot = self.hovered_id.as_deref() == Some(ctx.node_id.as_str());
        let s = normalize_dpi_scale(self.dpi_scale);
        let d = snap_dp_to_physical_px(16.0f32.min(rh.max(12.0)).min(rw.max(12.0)), s);
        let bx = snap_dp_to_physical_px(rx, s);
        let by = snap_dp_to_physical_px(ry + (rh - d) * 0.5, s);
        let border_w = snap_stroke_dp(1.5, s);
        let border = if selected {
            [0.23, 0.51, 0.97, 1.0]
        } else if is_hot {
            [0.45, 0.65, 0.95, 0.85]
        } else if dark {
            [1.0, 1.0, 1.0, 0.30]
        } else {
            [0.08, 0.12, 0.22, 0.35]
        };
        let bg = if dark {
            [0.12, 0.15, 0.21, 1.0]
        } else {
            [0.97, 0.98, 1.0, 1.0]
        };
        let first = packet.sdf_instances.len() as u32;
        packet.sdf_instances.push(UiSdfInstance {
            rect: [bx, by, d, d],
            radii: [d * 0.5; 4],
            color0: bg,
            color1: bg,
            border_color: border,
            shadow_color: [0.0; 4],
            shape_params: [border_w, 0.0, 0.0, 0.0],
            shadow_grad: [0.0; 4],
            extra_fx: [0.0; 4],
            mat_ctrl: [0.0; 4],
            comp_ctrl: [0.0, ctx.style.opacity, 0.0, 0.0],
            clip_rect: parent_clip,
            transform: world_xf.cols,
            color2: [0.0; 4],
            border_color1: [0.0; 4],
            optical_fx: [0.0, 1.0, 0.0, 0.0],
        });
        packet.commands.push(UiPassCommand::DrawSdfRange {
            first,
            count: 1,
            blend_mode: UiBlendMode::Normal,
            stencil,
        });
        if selected {
            let dot = snap_dp_to_physical_px((d * 0.48).max(5.0), s);
            let dot_r =
                snap_size_rect_dp([bx + (d - dot) * 0.5, by + (d - dot) * 0.5, dot, dot], s);
            Self::push_solid_sdf_quad(
                packet,
                dot_r,
                [dot_r[2] * 0.5; 4],
                [0.23, 0.51, 0.97, 1.0],
                parent_clip,
                world_xf.cols,
                stencil,
            );
        }
    }

    pub(super) fn emit_split_button_widget(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, rh] = rect;
        let dark = Self::is_light_text_theme(&ctx.style);
        let s = normalize_dpi_scale(self.dpi_scale);
        let div_x = snap_dp_to_physical_px((rx + rw - 24.0).max(rx + rw * 0.65), s);
        let div_col = if dark {
            [1.0, 1.0, 1.0, 0.20]
        } else {
            [0.08, 0.12, 0.22, 0.22]
        };
        let div_rect = snap_size_rect_dp([div_x, ry + 4.0, 1.0, (rh - 8.0).max(4.0)], s);
        Self::push_solid_sdf_quad(
            packet,
            div_rect,
            [0.0; 4],
            div_col,
            parent_clip,
            world_xf.cols,
            stencil,
        );
        let clip = intersect_rects(parent_clip, [rx, ry, rx + rw, ry + rh]);
        self.emit_overlay_msdf_text(
            packet,
            "▾",
            div_x + 6.0,
            ry + (rh - 14.0).max(0.0) * 0.5,
            18.0,
            if dark {
                [0.90, 0.94, 1.0, 1.0]
            } else {
                [0.12, 0.16, 0.24, 1.0]
            },
            11.0,
            false,
            clip,
        );
    }

    pub(super) fn emit_segmented_control_widget(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, rh] = rect;
        let opts_csv = ctx.attrs.get("options").map(String::as_str).unwrap_or("");
        let opts: Vec<&str> = opts_csv
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if opts.is_empty() {
            return;
        }
        let dark = Self::is_light_text_theme(&ctx.style);
        let cur = ctx
            .attrs
            .get("__seg_val")
            .map(String::as_str)
            .unwrap_or(opts[0]);
        let track_col = if dark {
            [0.10, 0.12, 0.17, 0.95]
        } else {
            [0.85, 0.88, 0.93, 0.95]
        };
        Self::push_solid_sdf_quad(
            packet,
            rect,
            [6.0; 4],
            track_col,
            parent_clip,
            world_xf.cols,
            stencil,
        );

        let seg_w = rw / opts.len() as f32;
        let clip = intersect_rects(parent_clip, [rx, ry, rx + rw, ry + rh]);
        for (i, opt) in opts.iter().enumerate() {
            let sx = rx + i as f32 * seg_w;
            let active = *opt == cur;
            if active {
                Self::push_solid_sdf_quad(
                    packet,
                    [
                        sx + 2.0,
                        ry + 2.0,
                        (seg_w - 4.0).max(4.0),
                        (rh - 4.0).max(4.0),
                    ],
                    [4.5; 4],
                    [0.23, 0.51, 0.97, 0.95],
                    clip,
                    world_xf.cols,
                    stencil,
                );
            }
            let tcol = if active {
                [1.0, 1.0, 1.0, 1.0]
            } else if dark {
                [0.74, 0.80, 0.88, 0.92]
            } else {
                [0.22, 0.28, 0.36, 0.92]
            };
            self.emit_overlay_msdf_text(
                packet,
                opt,
                sx + 6.0,
                ry + (rh - 14.0).max(0.0) * 0.5,
                (seg_w - 10.0).max(12.0),
                tcol,
                ctx.style.font_size.clamp(10.0, 13.0),
                active,
                clip,
            );
        }
    }

    pub(super) fn emit_collapsible_section_widget(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, _rh] = rect;
        let hdr_h = 26.0f32;
        let expanded = ctx.attrs.get("__section_expanded").is_none_or(|v| v != "0");
        let dark = Self::is_light_text_theme(&ctx.style);
        let hdr_col = if dark {
            [0.14, 0.17, 0.23, 0.95]
        } else {
            [0.87, 0.90, 0.95, 0.95]
        };
        let clip = intersect_rects(parent_clip, [rx, ry, rx + rw, ry + hdr_h]);
        Self::push_solid_sdf_quad(
            packet,
            [rx, ry, rw, hdr_h],
            [4.0; 4],
            hdr_col,
            clip,
            world_xf.cols,
            stencil,
        );
        let title = ctx
            .attrs
            .get("title")
            .map(String::as_str)
            .unwrap_or("Section");
        let glyph = if expanded { "▾" } else { "▸" };
        let tcol = if dark {
            [0.90, 0.94, 1.0, 1.0]
        } else {
            [0.10, 0.14, 0.22, 1.0]
        };
        self.emit_overlay_msdf_text(
            packet,
            &format!("{glyph} {title}"),
            rx + 8.0,
            ry + 5.0,
            (rw - 16.0).max(20.0),
            tcol,
            ctx.style.font_size.clamp(10.5, 13.5),
            true,
            clip,
        );
    }

    pub(super) fn compute_tab_bar_spans(
        rw: f32,
        tabs: &[String],
        closable: bool,
    ) -> Vec<(f32, f32)> {
        if tabs.is_empty() {
            return Vec::new();
        }
        let mut widths: Vec<f32> = tabs
            .iter()
            .map(|lbl| {
                (lbl.chars().count() as f32 * 7.2 + if closable { 32.0 } else { 22.0 })
                    .clamp(54.0, 152.0)
            })
            .collect();
        let total_w: f32 = widths.iter().sum::<f32>() + (tabs.len().saturating_sub(1) as f32) * 2.0;
        if total_w > rw && total_w > 1.0 {
            let scale = (rw - (tabs.len().saturating_sub(1) as f32) * 2.0).max(24.0)
                / widths.iter().sum::<f32>().max(1.0);
            for w in &mut widths {
                *w = (*w * scale).max(24.0);
            }
        }
        let mut spans = Vec::with_capacity(tabs.len());
        let mut cur_x = 0.0f32;
        for w in widths {
            spans.push((cur_x, w));
            cur_x += w + 2.0;
        }
        spans
    }

    pub(super) fn emit_tab_bar_widget(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, rh] = rect;
        let tabs = self.resolve_tab_bar_items(ctx);
        if tabs.is_empty() {
            return;
        }
        let dark = Self::is_light_text_theme(&ctx.style);
        let active_tab = ctx
            .attrs
            .get("__active_tab")
            .cloned()
            .unwrap_or_else(|| tabs[0].clone());
        let closable = ctx.attrs.get("closable").is_some_and(|v| v == "true");
        let clip = intersect_rects(parent_clip, [rx, ry, rx + rw, ry + rh]);

        // Godot 4.6 Modern TabContainer tabbar_background (#141414 dark / #d6d6d6 light)
        let strip_bg = if dark {
            [0.078, 0.078, 0.078, 1.0]
        } else {
            [0.84, 0.84, 0.84, 1.0]
        };
        Self::push_solid_sdf_quad(
            packet,
            [rx, ry, rw, rh],
            [4.0, 4.0, 0.0, 0.0],
            strip_bg,
            clip,
            world_xf.cols,
            stencil,
        );

        let spans = Self::compute_tab_bar_spans(rw, &tabs, closable);
        for (idx, (label, (off_x, tab_w))) in tabs.iter().zip(spans).enumerate() {
            let tx = rx + off_x;
            if tx >= rx + rw {
                break;
            }
            let is_active = *label == active_tab;
            let tab_rect = [tx, ry + 2.0, tab_w.max(12.0), (rh - 2.0).max(12.0)];
            let active_bg = if dark {
                [0.161, 0.161, 0.161, 1.0]
            } else {
                [0.90, 0.90, 0.90, 1.0]
            };
            if is_active {
                // Active Godot 4.6 dock tab matches dock base_color (#292929) with 4px top corners and no accent bar
                Self::push_solid_sdf_quad(
                    packet,
                    tab_rect,
                    [4.0, 4.0, 0.0, 0.0],
                    active_bg,
                    clip,
                    world_xf.cols,
                    stencil,
                );
            }
            let tcol = if is_active {
                if dark {
                    [0.88, 0.88, 0.88, 1.0]
                } else {
                    [0.12, 0.12, 0.12, 1.0]
                }
            } else if dark {
                [0.55, 0.55, 0.55, 1.0]
            } else {
                [0.42, 0.42, 0.42, 1.0]
            };
            let lbl_max_w = if closable {
                (tab_w - 22.0).max(16.0)
            } else {
                (tab_w - 14.0).max(16.0)
            };
            self.emit_overlay_msdf_text(
                packet,
                label,
                tx + 9.0,
                ry + (rh - 13.0).max(0.0) * 0.5 + 1.0,
                lbl_max_w,
                tcol,
                ctx.style.font_size.clamp(11.0, 13.0),
                false,
                clip,
            );
            if closable && tab_w > 40.0 {
                self.emit_overlay_msdf_text(
                    packet,
                    "×",
                    tx + tab_w - 15.0,
                    ry + (rh - 13.0).max(0.0) * 0.5 + 1.0,
                    12.0,
                    tcol,
                    11.0,
                    false,
                    clip,
                );
            }
            let tid = format!("{}_tab_{}", ctx.node_id, idx);
            let tinfo = ComputedNodeInfo {
                id: tid.clone(),
                tag: "Tab".into(),
                rect: tab_rect,
                hot_rect: tab_rect,
                clip_rect: clip,
                world_transform: world_xf.cols,
                pointer_events: true,
                on_click: Some(format!("ui.tabbar.hit:{}:{}", ctx.node_id, idx)),
                hit_contour: Vec::new(),
                is_retainer: false,
                retainer_redrawn: false,
                color_rgba: if is_active { active_bg } else { strip_bg },
                text: Some(label.clone()),
                guide_id: format!("{}.tab.{}", ctx.node_id, label),
                guide_i18n_key: None,
                text_en: Some(label.clone()),
                reveal_chain: None,
                stable_ref: tid,
                is_popup_or_menu: false,
                resolved_asset: None,
                text_fit_applied: None,
                layout_rect: None,
            };
            self.push_synthesized_node(packet, tinfo);
        }
    }

    pub(super) fn resolve_tab_bar_node(&self, node_id: &str) -> Vec<String> {
        let Some(tpl) = self.template.as_ref() else {
            return Vec::new();
        };
        if let Some(tabs_expr) = find_template_attr(tpl, node_id, "tabs")
            .or_else(|| find_template_attr(tpl, node_id, "items"))
        {
            let trimmed = tabs_expr.trim();
            if let Some(inner) = trimmed.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                let k = inner.trim();
                if let Some(list) = self.view_model.lists.get(k) {
                    return list.clone();
                }
                if let Some(csv) = self.view_model.strings.get(k) {
                    return csv
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
            }
            return trimmed
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        Vec::new()
    }

    pub(super) fn resolve_tab_bar_items(&self, ctx: &LayoutNodeContext) -> Vec<String> {
        if let Some(tabs_key) = ctx.attrs.get("__tabs_vm_key") {
            if let Some(list) = self.view_model.lists.get(tabs_key) {
                return list.clone();
            }
            if let Some(csv) = self.view_model.strings.get(tabs_key) {
                return csv
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        }
        ctx.attrs
            .get("tabs")
            .map(|csv| {
                csv.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn emit_search_box_decorations(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, rh] = rect;
        let clip = intersect_rects(parent_clip, [rx, ry, rx + rw, ry + rh]);
        let dark = Self::is_light_text_theme(&ctx.style);
        let icon_col = if dark {
            [0.60, 0.68, 0.80, 0.90]
        } else {
            [0.38, 0.44, 0.54, 0.90]
        };
        self.emit_overlay_msdf_text(
            packet,
            "⌕",
            rx + 7.0,
            ry + (rh - 14.0).max(0.0) * 0.5,
            16.0,
            icon_col,
            13.0,
            false,
            clip,
        );
        let has_text = self
            .text_editors
            .get(&ctx.node_id)
            .is_some_and(|e| !e.text().is_empty());
        if has_text && rw > 44.0 {
            let clear_r = [rx + rw - 20.0, ry + (rh - 16.0).max(0.0) * 0.5, 16.0, 16.0];
            Self::push_solid_sdf_quad(
                packet,
                clear_r,
                [8.0; 4],
                if dark {
                    [0.24, 0.28, 0.36, 0.85]
                } else {
                    [0.76, 0.80, 0.87, 0.85]
                },
                clip,
                world_xf.cols,
                stencil,
            );
            self.emit_overlay_msdf_text(
                packet,
                "×",
                clear_r[0] + 4.0,
                clear_r[1] + 1.0,
                12.0,
                icon_col,
                11.0,
                true,
                clip,
            );
        }
    }

    pub(super) fn emit_scrollbars_for_node(
        &mut self,
        node_id: &str,
        rect: [f32; 4],
        content_w: f32,
        content_h: f32,
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, rh] = rect;
        if rw < 18.0 || rh < 18.0 {
            return;
        }
        let s = normalize_dpi_scale(self.dpi_scale);
        let clip = intersect_rects(parent_clip, [rx, ry, rx + rw, ry + rh]);
        // Vertical scrollbar
        if content_h > rh + 1.0 {
            let max_scroll = (content_h - rh).max(1.0);
            let scroll_y = self
                .scroll_offsets
                .get(node_id)
                .copied()
                .unwrap_or(0.0)
                .clamp(0.0, max_scroll);
            let track = snap_size_rect_dp([rx + rw - 9.5, ry + 2.0, 6.5, (rh - 4.0).max(14.0)], s);
            let ratio = (rh / content_h).clamp(0.08, 1.0);
            let thumb_h = (track[3] * ratio).max(18.0).min(track[3]);
            let thumb_y = track[1] + (scroll_y / max_scroll) * (track[3] - thumb_h);
            let thumb = snap_size_rect_dp([track[0], thumb_y, track[2], thumb_h], s);
            let active = matches!(
                self.pointer_capture,
                Some(ActivePointerCapture::ScrollBarThumb { node_id: ref cap_id, vertical: true, .. }) if cap_id == node_id
            );
            Self::push_solid_sdf_quad(
                packet,
                thumb,
                [3.25; 4],
                if active {
                    [0.48, 0.48, 0.48, 1.0]
                } else {
                    [0.349, 0.349, 0.349, 1.0]
                },
                clip,
                world_xf.cols,
                stencil,
            );
            self.scrollbar_hits.push(ScrollbarHitEntry {
                node_id: node_id.to_string(),
                vertical: true,
                max_scroll,
                track_rect: track,
                thumb_rect: thumb,
                clip,
            });
        }
        // Horizontal scrollbar
        if content_w > rw + 1.0 {
            let max_scroll = (content_w - rw).max(1.0);
            let scroll_x = self
                .scroll_offsets_x
                .get(node_id)
                .copied()
                .unwrap_or(0.0)
                .clamp(0.0, max_scroll);
            let track = snap_size_rect_dp([rx + 2.0, ry + rh - 9.0, (rw - 12.0).max(14.0), 7.0], s);
            let ratio = (rw / content_w).clamp(0.08, 1.0);
            let thumb_w = (track[2] * ratio).max(18.0).min(track[2]);
            let thumb_x = track[0] + (scroll_x / max_scroll) * (track[2] - thumb_w);
            let thumb = snap_size_rect_dp([thumb_x, track[1] + 1.0, thumb_w, 5.0], s);
            let active_h = matches!(
                self.pointer_capture,
                Some(ActivePointerCapture::ScrollBarThumb { node_id: ref cap_id, vertical: false, .. }) if cap_id == node_id
            );
            Self::push_solid_sdf_quad(
                packet,
                track,
                [3.5; 4],
                [0.08, 0.10, 0.14, 0.35],
                clip,
                world_xf.cols,
                stencil,
            );
            Self::push_solid_sdf_quad(
                packet,
                thumb,
                [2.5; 4],
                if active_h {
                    [0.76, 0.84, 0.96, 0.88]
                } else {
                    [0.58, 0.66, 0.78, 0.62]
                },
                clip,
                world_xf.cols,
                stencil,
            );
            self.scrollbar_hits.push(ScrollbarHitEntry {
                node_id: node_id.to_string(),
                vertical: false,
                max_scroll,
                track_rect: track,
                thumb_rect: thumb,
                clip,
            });
        }
    }

    pub(super) fn emit_curve_editor_canvas(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let ck = ctx
            .attrs
            .get("__curve_key")
            .or_else(|| ctx.attrs.get("source"))
            .filter(|k| self.curve_editors.contains_key(*k))
            .cloned()
            .unwrap_or_else(|| ctx.node_id.clone());
        let Some(curve) = self.curve_editors.get(&ck).cloned() else {
            return;
        };
        let dark = Self::is_light_text_theme(&ctx.style);
        let theme = CurveEditorTheme::from_style(&ctx.style, &self.stylesheet.variables, dark);
        let clip = intersect_rects(
            parent_clip,
            [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]],
        );
        let v_base = packet.vector_vertices.len() as u32;
        let labels = curve.build_vector_geometry_themed(rect, &theme, &mut packet.vector_vertices);
        let v_cnt = packet.vector_vertices.len() as u32 - v_base;
        if v_cnt > 0 {
            let bi = packet.vector_batches.len() as u32;
            packet.vector_batches.push(UiVectorBatch {
                first_vertex: v_base,
                vertex_count: v_cnt,
                clip_rect: clip,
                material_name: None,
                material_params: [0.0; 8],
                blend_additive: false,
                transform: world_xf.cols,
            });
            packet.commands.push(UiPassCommand::DrawVectorBatch {
                batch_index: bi,
                stencil,
            });
        }
        for (txt, lx, ly, mw, col, bold) in labels {
            self.emit_overlay_msdf_text(packet, &txt, lx, ly, mw, col, theme.font_size, bold, clip);
        }
    }

    pub(super) fn emit_color_ramp_canvas(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let rk = ctx
            .attrs
            .get("__ramp_key")
            .or_else(|| ctx.attrs.get("source"))
            .filter(|k| self.color_ramps.contains_key(*k))
            .cloned()
            .unwrap_or_else(|| ctx.node_id.clone());
        let Some(ramp) = self.color_ramps.get(&rk).cloned() else {
            return;
        };
        let dark = Self::is_light_text_theme(&ctx.style);
        let theme = ColorRampTheme::from_style(&ctx.style, &self.stylesheet.variables, dark);
        let clip = intersect_rects(
            parent_clip,
            [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]],
        );
        let v_base = packet.vector_vertices.len() as u32;
        ramp.build_vector_geometry_themed(rect, &theme, &mut packet.vector_vertices);
        let v_cnt = packet.vector_vertices.len() as u32 - v_base;
        if v_cnt > 0 {
            let bi = packet.vector_batches.len() as u32;
            packet.vector_batches.push(UiVectorBatch {
                first_vertex: v_base,
                vertex_count: v_cnt,
                clip_rect: clip,
                material_name: None,
                material_params: [0.0; 8],
                blend_additive: false,
                transform: world_xf.cols,
            });
            packet.commands.push(UiPassCommand::DrawVectorBatch {
                batch_index: bi,
                stencil,
            });
        }
    }

    pub(super) fn emit_code_editor_widget(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let Some(mut ce) = self.code_editors.get(&ctx.node_id).cloned() else {
            return;
        };
        let dark = Self::is_light_text_theme(&ctx.style);
        let theme = CodeEditorTheme::from_style(&ctx.style, &self.stylesheet.variables, dark);
        let scroll_y = *self.scroll_offsets.get(&ctx.node_id).unwrap_or(&0.0);
        ce.editor.scroll_y = scroll_y;
        ce.editor.font_size = ctx.style.font_size.clamp(10.0, 20.0);
        ce.editor.line_height = ctx.style.line_height.max(1.25);
        let [rx, ry, rw, rh] = rect;
        let gw = ce.gutter_width(rw);
        let code_rect = [
            rx + gw + 6.0,
            ry + 4.0,
            (rw - gw - 16.0).max(24.0),
            (rh - 8.0).max(16.0),
        ];
        let vis =
            ce.editor
                .compute_visual_layout(code_rect, ce.editor.font_size, ce.editor.line_height);
        if self.focused_id.as_deref() == Some(ctx.node_id.as_str()) {
            let sb = transform_rect_bounds(
                world_xf,
                [
                    vis.ime_input_area.x,
                    vis.ime_input_area.y,
                    vis.ime_input_area.w,
                    vis.ime_input_area.h,
                ],
            );
            self.active_ime_area = Some((
                TextInputAreaRect::new(sb[0], sb[1], sb[2], sb[3]),
                vis.ime_cursor_offset_dp,
            ));
        }

        let clip = intersect_rects(parent_clip, [rx, ry, rx + rw, ry + rh]);
        let v_base = packet.vector_vertices.len() as u32;
        ce.build_vector_geometry_themed(rect, &theme, &mut packet.vector_vertices);
        let v_cnt = packet.vector_vertices.len() as u32 - v_base;
        if v_cnt > 0 {
            let bi = packet.vector_batches.len() as u32;
            packet.vector_batches.push(UiVectorBatch {
                first_vertex: v_base,
                vertex_count: v_cnt,
                clip_rect: clip,
                material_name: None,
                material_params: [0.0; 8],
                blend_additive: false,
                transform: world_xf.cols,
            });
            packet.commands.push(UiPassCommand::DrawVectorBatch {
                batch_index: bi,
                stencil,
            });
        }

        // Selection highlight quads
        if self.focused_id.as_deref() == Some(ctx.node_id.as_str()) {
            for srect in &vis.selection_rects {
                Self::push_solid_sdf_quad(
                    packet,
                    *srect,
                    [2.0; 4],
                    theme.selection,
                    clip,
                    world_xf.cols,
                    stencil,
                );
            }
        }

        // Render line numbers, fold markers & tokenized syntax-highlighted lines
        let lh = (ce.editor.font_size * ce.editor.line_height).max(12.0);
        let all_tokens = ce.tokenize_all_lines();
        let fold_starts: HashSet<usize> = ce.fold_regions().into_iter().map(|(s, _)| s).collect();
        let vis_lines = ce.visible_line_indices();
        let raw_lines: Vec<&str> = ce.editor.text().split('\n').collect();
        let gutter_txt_col = theme.line_num;
        let plain_col = theme.plain;

        for (vis_row, &line_idx) in vis_lines.iter().enumerate() {
            let ly = ry + 4.0 + vis_row as f32 * lh - scroll_y;
            if ly + lh < ry || ly > ry + rh {
                continue;
            }
            let fold_mark = if fold_starts.contains(&line_idx) {
                if ce.folded_lines.contains(&line_idx) {
                    "▸"
                } else {
                    "▾"
                }
            } else {
                ""
            };
            let g_label = format!("{:>3} {fold_mark}", line_idx + 1);
            let laid_g = layout_rich_text_v2(
                &mut self.atlas,
                &mut self.coverage_atlas,
                Some(&mut self.sdf_r8_atlas),
                &g_label,
                Some(gw),
                gutter_txt_col,
                (ce.editor.font_size - 1.0).max(9.5),
                ce.editor.line_height,
                rh_text::FontFamilyKind::Mono,
                400,
                0.0,
                0.0,
                "left",
                false,
                self.dpi_scale,
                true,
                ctx.style.font_render,
                [0.0; 4],
                0.0,
                false,
                self.time_s,
                None,
            );
            Self::push_positioned_glyphs(
                packet,
                &laid_g.glyphs,
                rx + 4.0,
                ly,
                clip,
                world_xf.cols,
                self.dpi_scale,
                stencil,
            );

            let line_str = raw_lines.get(line_idx).copied().unwrap_or("");
            if !line_str.is_empty() {
                let toks = all_tokens.get(line_idx).map(Vec::as_slice).unwrap_or(&[]);
                let markup = CodeEditorState::format_line_markup_themed(line_str, toks, &theme);
                let laid_c = layout_rich_text_v2(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    Some(&mut self.sdf_r8_atlas),
                    &markup,
                    None,
                    plain_col,
                    ce.editor.font_size,
                    ce.editor.line_height,
                    rh_text::FontFamilyKind::Mono,
                    400,
                    0.0,
                    0.0,
                    "left",
                    false,
                    self.dpi_scale,
                    true,
                    ctx.style.font_render,
                    [0.0; 4],
                    0.0,
                    false,
                    self.time_s,
                    None,
                );
                Self::push_positioned_glyphs(
                    packet,
                    &laid_c.glyphs,
                    code_rect[0],
                    ly,
                    clip,
                    world_xf.cols,
                    self.dpi_scale,
                    stencil,
                );
            }
        }

        // Caret & Find/Replace overlay text
        if self.focused_id.as_deref() == Some(ctx.node_id.as_str()) {
            Self::push_solid_sdf_quad(
                packet,
                vis.caret_rect,
                [1.0; 4],
                [0.0, 0.94, 1.0, 0.96],
                clip,
                world_xf.cols,
                stencil,
            );
        }
        if ce.find_open {
            let ow = (rw * 0.42).clamp(180.0, 290.0);
            let ox = rx + rw - ow - 12.0;
            let oy = ry + 6.0;
            let mcount = ce.find_matches().len();
            self.emit_overlay_msdf_text(
                packet,
                &format!("Find: {} ({mcount})", ce.find_query),
                ox + 8.0,
                oy + 6.0,
                ow - 16.0,
                [0.92, 0.96, 1.0, 1.0],
                11.0,
                false,
                clip,
            );
            if ce.replace_open {
                self.emit_overlay_msdf_text(
                    packet,
                    &format!("Replace: {}", ce.replace_query),
                    ox + 8.0,
                    oy + 28.0,
                    ow - 16.0,
                    [0.82, 0.88, 0.98, 1.0],
                    11.0,
                    false,
                    clip,
                );
            }
        }

        let total_h = vis_lines.len() as f32 * lh + 8.0;
        self.emit_scrollbars_for_node(
            &ctx.node_id,
            rect,
            rw,
            total_h,
            parent_clip,
            world_xf,
            stencil,
            packet,
        );
    }

    pub(super) fn emit_focus_ring_overlay(&mut self, packet: &mut UiRenderPacket) {
        if !self.focus_ring_visible {
            return;
        }
        let Some(fid) = self.focused_id.as_deref() else {
            return;
        };
        let Some(node_rect) = packet.nodes.iter().find(|n| n.id == fid).map(|n| n.rect) else {
            return;
        };
        if node_rect[2] < 2.0 || node_rect[3] < 2.0 {
            return;
        }
        let full_clip = [0.0, 0.0, self.env.viewport_w, self.env.viewport_h];
        let first = packet.sdf_instances.len() as u32;
        packet.sdf_instances.push(UiSdfInstance {
            rect: [
                node_rect[0] - 1.5,
                node_rect[1] - 1.5,
                node_rect[2] + 3.0,
                node_rect[3] + 3.0,
            ],
            radii: [5.0; 4],
            color0: [0.0; 4],
            color1: [0.0; 4],
            border_color: [0.23, 0.58, 0.99, 0.88],
            shadow_color: [0.23, 0.58, 0.99, 0.22],
            shape_params: [1.6, 0.0, 0.0, 0.0],
            shadow_grad: [0.0, 0.0, 0.0, 4.0],
            extra_fx: [0.0; 4],
            mat_ctrl: [0.0; 4],
            comp_ctrl: [0.0, 1.0, 0.0, 0.0],
            clip_rect: full_clip,
            transform: Mat4::IDENTITY.cols,
            color2: [0.0; 4],
            border_color1: [0.0; 4],
            optical_fx: [0.0, 1.0, 0.0, 0.0],
        });
        packet.commands.push(UiPassCommand::DrawSdfRange {
            first,
            count: 1,
            blend_mode: UiBlendMode::Normal,
            stencil: UiStencilState::default(),
        });
    }

    pub(super) fn emit_combo_box_popover(&mut self, packet: &mut UiRenderPacket) {
        let Some(mut pop) = self.open_combo_box.clone() else {
            return;
        };
        let s = normalize_dpi_scale(self.dpi_scale);
        pop.compute_rects_scaled(self.env.viewport_w, self.env.viewport_h, s);
        self.open_combo_box = Some(pop.clone());

        let full_clip = [0.0, 0.0, self.env.viewport_w, self.env.viewport_h];
        let border_w = snap_stroke_dp(1.1, s);
        let first = packet.sdf_instances.len() as u32;
        packet.sdf_instances.push(UiSdfInstance {
            rect: pop.popover_rect,
            radii: [8.0; 4],
            color0: [0.11, 0.13, 0.18, 0.98],
            color1: [0.09, 0.11, 0.15, 0.98],
            border_color: [1.0, 1.0, 1.0, 0.18],
            shadow_color: [0.0, 0.0, 0.0, 0.52],
            shape_params: [border_w, 0.0, 0.0, 0.0],
            shadow_grad: [std::f32::consts::FRAC_PI_2, 0.0, 6.0, 18.0],
            extra_fx: [0.0; 4],
            mat_ctrl: [0.0; 4],
            comp_ctrl: [0.0, 1.0, 0.0, 0.0],
            clip_rect: full_clip,
            transform: Mat4::IDENTITY.cols,
            color2: [0.0; 4],
            border_color1: [0.0; 4],
            optical_fx: [0.0, 1.0, 0.0, 0.0],
        });
        packet.commands.push(UiPassCommand::DrawSdfRange {
            first,
            count: 1,
            blend_mode: UiBlendMode::Normal,
            stencil: UiStencilState::default(),
        });

        if pop.searchable {
            Self::push_solid_sdf_quad(
                packet,
                pop.search_rect,
                [4.0; 4],
                [0.16, 0.19, 0.25, 0.96],
                full_clip,
                Mat4::IDENTITY.cols,
                UiStencilState::default(),
            );
            let s_txt = if pop.search_query.is_empty() {
                "Search..."
            } else {
                pop.search_query.as_str()
            };
            let s_col = if pop.search_query.is_empty() {
                [0.54, 0.60, 0.70, 0.85]
            } else {
                [0.94, 0.97, 1.0, 1.0]
            };
            self.emit_overlay_msdf_text(
                packet,
                s_txt,
                pop.search_rect[0] + 6.0,
                pop.search_rect[1] + 4.0,
                pop.search_rect[2] - 12.0,
                s_col,
                11.0,
                false,
                full_clip,
            );
        }

        let filtered = pop.filtered_options();
        let cur_vm_val = self
            .view_model
            .strings
            .get(&pop.vm_key)
            .cloned()
            .unwrap_or_default();
        let list_clip = intersect_rects(
            full_clip,
            [
                pop.list_rect[0],
                pop.list_rect[1],
                pop.list_rect[0] + pop.list_rect[2],
                pop.list_rect[1] + pop.list_rect[3],
            ],
        );

        for (idx, opt) in filtered.iter().enumerate() {
            let oy = pop.list_rect[1] + idx as f32 * pop.row_height - pop.scroll_y;
            if oy + pop.row_height < pop.list_rect[1] || oy > pop.list_rect[1] + pop.list_rect[3] {
                continue;
            }
            let row_r = snap_size_rect_dp(
                [
                    pop.list_rect[0] + 2.0,
                    oy,
                    pop.list_rect[2] - 12.0,
                    pop.row_height - 2.0,
                ],
                s,
            );
            let is_sel = OpenComboBoxState::is_option_selected(opt, &cur_vm_val);
            let is_hl = pop.hovered_index == Some(idx) || pop.highlighted_index == idx;
            if is_hl || is_sel {
                Self::push_solid_sdf_quad(
                    packet,
                    row_r,
                    [4.0; 4],
                    if is_hl {
                        [0.23, 0.51, 0.97, 0.42]
                    } else {
                        [0.20, 0.36, 0.64, 0.28]
                    },
                    list_clip,
                    Mat4::IDENTITY.cols,
                    UiStencilState::default(),
                );
            }
            let prefix = if is_sel { "✓ " } else { "   " };
            self.emit_overlay_msdf_text(
                packet,
                &format!("{prefix}{opt}"),
                row_r[0] + 6.0,
                row_r[1] + 4.0,
                (row_r[2] - 10.0).max(16.0),
                if is_sel || is_hl {
                    [0.96, 0.98, 1.0, 1.0]
                } else {
                    [0.80, 0.85, 0.92, 0.95]
                },
                11.5,
                is_sel,
                list_clip,
            );
        }

        let content_h = filtered.len() as f32 * pop.row_height;
        if content_h > pop.list_rect[3] + 1.0 {
            let max_s = (content_h - pop.list_rect[3]).max(1.0);
            let track = snap_size_rect_dp(
                [
                    pop.list_rect[0] + pop.list_rect[2] - 7.0,
                    pop.list_rect[1] + 2.0,
                    6.0,
                    (pop.list_rect[3] - 4.0).max(12.0),
                ],
                s,
            );
            let th = (track[3] * (pop.list_rect[3] / content_h))
                .max(16.0)
                .min(track[3]);
            let ty = track[1] + (pop.scroll_y / max_s) * (track[3] - th);
            let thumb = snap_size_rect_dp([track[0] + 1.0, ty, 4.0, th], s);
            Self::push_solid_sdf_quad(
                packet,
                track,
                [3.0; 4],
                [0.06, 0.08, 0.12, 0.5],
                list_clip,
                Mat4::IDENTITY.cols,
                UiStencilState::default(),
            );
            Self::push_solid_sdf_quad(
                packet,
                thumb,
                [2.0; 4],
                [0.58, 0.66, 0.78, 0.7],
                list_clip,
                Mat4::IDENTITY.cols,
                UiStencilState::default(),
            );
        }
    }

    pub(super) fn emit_context_menu_popover(&mut self, packet: &mut UiRenderPacket) {
        let Some(menu) = self.open_context_menu.clone() else {
            return;
        };
        let m = ContextMenuMetrics::for_dpi(self.dpi_scale);
        let s = m.dpi_scale;
        let full_clip = [0.0, 0.0, self.env.viewport_w, self.env.viewport_h];
        for (level, lvl) in menu.levels.iter().enumerate() {
            let has_icon_gutter = lvl
                .items
                .iter()
                .any(|it| !it.is_rule() && it.icon.is_some());
            let has_check_gutter = lvl
                .items
                .iter()
                .any(|it| !it.separator && (it.checkable || it.checked));
            let gutter_compact = !lvl
                .items
                .iter()
                .any(|it| !it.separator && (it.checkable || it.checked) && it.icon.is_some());
            let gutter_slot_w = m.icon_size + m.h_sep;
            let check_gutter_w = if !gutter_compact && has_check_gutter {
                gutter_slot_w
            } else {
                0.0
            };
            let total_gutter_w = if gutter_compact {
                if has_icon_gutter || has_check_gutter {
                    gutter_slot_w
                } else {
                    0.0
                }
            } else {
                (if has_check_gutter { gutter_slot_w } else { 0.0 })
                    + (if has_icon_gutter { gutter_slot_w } else { 0.0 })
            };
            let panel_rect = snap_size_rect_dp(lvl.rect, s);
            // Godot 4.8 Modern PopupMenu panel: flat #121212, zero border, crisp corners
            Self::push_solid_sdf_quad(
                packet,
                panel_rect,
                [0.0; 4],
                [18.0 / 255.0, 18.0 / 255.0, 18.0 / 255.0, 1.0],
                full_clip,
                Mat4::IDENTITY.cols,
                UiStencilState::default(),
            );
            let (offset, extent) = lvl.scroll_extents(s);
            // Layout uses xywh. GPU clip coordinates are left, top, right, bottom.
            let [left, clip_y, clip_w, clip_h] = if extent > 0.0 { lvl.row_clip(s) } else { full_clip };
            let menu_clip = [left, clip_y, left + clip_w, clip_y + clip_h];
            for (ii, (it, ir)) in lvl.items.iter().zip(&lvl.item_rects).enumerate() {
                let top = ir[1].max(clip_y);
                let bottom = (ir[1] + ir[3]).min(clip_y + clip_h);
                if bottom <= top {
                    continue;
                }
                if it.is_rule() {
                    let sep_inset_x = snap_dp_to_physical_px(m.margin_x - 1.6, s);
                    let sep_y = snap_dp_to_physical_px(
                        ir[1] + ((ir[3] * s - m.sep_content_h * s) * 0.5).floor().max(0.0) / s,
                        s,
                    );
                    let sep_rect = snap_size_rect_dp(
                        [
                            ir[0] + sep_inset_x,
                            sep_y,
                            (ir[2] - sep_inset_x * 2.0).max(8.0),
                            m.sep_content_h,
                        ],
                        s,
                    );
                    Self::push_solid_sdf_quad(
                        packet,
                        sep_rect,
                        [0.0; 4],
                        [36.0 / 255.0, 36.0 / 255.0, 36.0 / 255.0, 1.0],
                        menu_clip,
                        Mat4::IDENTITY.cols,
                        UiStencilState::default(),
                    );
                    continue;
                }
                let actionable = !it.disabled && !it.separator;
                let hovered = lvl.hovered_index == Some(ii) && actionable;
                if hovered {
                    let hov_rect = snap_rect_dp(
                        [
                            ir[0] + 4.0,
                            ir[1] + 1.0,
                            (ir[2] - 8.0).max(8.0),
                            (ir[3] - 2.0).max(8.0),
                        ],
                        s,
                    );
                    Self::push_solid_sdf_quad(
                        packet,
                        hov_rect,
                        [3.0; 4],
                        [0.205, 0.205, 0.205, 1.0],
                        menu_clip,
                        Mat4::IDENTITY.cols,
                        UiStencilState::default(),
                    );
                }
                let tcol = if it.separator {
                    [0.63, 0.66, 0.72, 1.0]
                } else if it.disabled {
                    [101.0 / 255.0, 101.0 / 255.0, 101.0 / 255.0, 1.0]
                } else if hovered {
                    [0.96, 0.96, 0.96, 1.0]
                } else {
                    [196.0 / 255.0, 196.0 / 255.0, 196.0 / 255.0, 1.0]
                };
                let content_x = ir[0] + MenuIndent::offset(self.menu_indents.level(level), ii, s);
                let label_x = snap_dp_to_physical_px(
                    content_x
                        + if total_gutter_w > 0.0 {
                            m.margin_x + total_gutter_w
                        } else {
                            m.margin_x + m.h_sep
                        },
                    s,
                );
                let mut drew_gutter = false;

                if it.checkable {
                    let bsz = m.check_box_size;
                    let inset = (m.icon_size - bsz) * 0.5;
                    let bx = snap_dp_to_physical_px(content_x + m.margin_x, s) + inset;
                    let slot_top = (((ir[3] * s).round() - (m.icon_size * s).round()) * 0.5)
                        .floor()
                        .max(0.0)
                        / s;
                    let by = snap_dp_to_physical_px(ir[1] + slot_top, s) + inset;
                    let box_col = if it.checked {
                        [86.0 / 255.0, 158.0 / 255.0, 1.0, 1.0]
                    } else {
                        [59.0 / 255.0, 59.0 / 255.0, 59.0 / 255.0, 1.0]
                    };
                    if it.radio {
                        Self::push_solid_sdf_quad(
                            packet,
                            [bx, by, bsz, bsz],
                            [bsz * 0.5; 4],
                            box_col,
                            menu_clip,
                            Mat4::IDENTITY.cols,
                            UiStencilState::default(),
                        );
                        if it.checked {
                            let dot = snap_dp_to_physical_px(bsz * 0.56, s);
                            let dot_rect = snap_size_rect_dp(
                                [bx + (bsz - dot) * 0.5, by + (bsz - dot) * 0.5, dot, dot],
                                s,
                            );
                            Self::push_solid_sdf_quad(
                                packet,
                                dot_rect,
                                [dot_rect[2] * 0.5; 4],
                                [1.0, 1.0, 1.0, 1.0],
                                menu_clip,
                                Mat4::IDENTITY.cols,
                                UiStencilState::default(),
                            );
                        }
                    } else {
                        Self::push_solid_sdf_quad(
                            packet,
                            [bx, by, bsz, bsz],
                            [3.0; 4],
                            box_col,
                            menu_clip,
                            Mat4::IDENTITY.cols,
                            UiStencilState::default(),
                        );
                        if it.checked {
                            let v_base = packet.vector_vertices.len() as u32;
                            let white = [1.0, 1.0, 1.0, 1.0];
                            let p0 = [bx + bsz * 0.22, by + bsz * 0.52];
                            let p1 = [bx + bsz * 0.43, by + bsz * 0.73];
                            let p2 = [bx + bsz * 0.79, by + bsz * 0.30];
                            let aa_t = 1.0 / s;
                            crate::editor_widgets::push_aa_segment(
                                &mut packet.vector_vertices,
                                p0,
                                p1,
                                0.95,
                                aa_t,
                                white,
                                0.0,
                            );
                            crate::editor_widgets::push_aa_segment(
                                &mut packet.vector_vertices,
                                p1,
                                p2,
                                0.95,
                                aa_t,
                                white,
                                0.0,
                            );
                            let v_cnt = packet.vector_vertices.len() as u32 - v_base;
                            if v_cnt > 0 {
                                let bi = packet.vector_batches.len() as u32;
                                packet.vector_batches.push(UiVectorBatch {
                                    first_vertex: v_base,
                                    vertex_count: v_cnt,
                                    clip_rect: menu_clip,
                                    material_name: None,
                                    material_params: [0.0; 8],
                                    blend_additive: false,
                                    transform: Mat4::IDENTITY.cols,
                                });
                                packet.commands.push(UiPassCommand::DrawVectorBatch {
                                    batch_index: bi,
                                    stencil: UiStencilState::default(),
                                });
                            }
                        }
                    }
                    drew_gutter = true;
                }
                if let Some(ref ic) = it.icon {
                    if let Some(entry) = self.dynamic_atlas.get_and_touch(ic, self.frame_counter) {
                        let is_small_ic = matches!(
                            ic.as_str(),
                            "gd_ico_tree_arrow_down" | "gd_ico_tree_arrow_right"
                        );
                        let isz = if is_small_ic {
                            m.small_icon_size
                        } else {
                            m.icon_size
                        };
                        let ix = snap_dp_to_physical_px(
                            content_x
                                + m.margin_x
                                + check_gutter_w
                                + if is_small_ic { 2.0 } else { 0.0 },
                            s,
                        );
                        let iy = snap_dp_to_physical_px(ir[1] + m.icon_inset_y(ir[3], isz), s);
                        let tint = if ic.starts_with("gd_ico_col_") {
                            [1.0, 1.0, 1.0, if it.disabled { 0.55 } else { 1.0 }]
                        } else if it.disabled {
                            [140.0 / 255.0, 140.0 / 255.0, 140.0 / 255.0, 1.0]
                        } else {
                            [224.0 / 255.0, 224.0 / 255.0, 224.0 / 255.0, 1.0]
                        };
                        let fq = packet.atlas_quads.len() as u32;
                        packet.atlas_quads.push(UiAtlasQuadInstance {
                            rect: [ix, iy, isz, isz],
                            uv: entry.uv,
                            tint,
                            radii: [0.0; 4],
                            border_color: [0.0; 4],
                            params: [0.0, 1.0, 0.0, 0.0],
                            clip_rect: menu_clip,
                            transform: Mat4::IDENTITY.cols,
                        });
                        match packet.commands.last_mut() {
                            Some(UiPassCommand::DrawDynamicAtlasRange {
                                count,
                                blend_mode,
                                stencil: prev_st,
                                ..
                            }) if *blend_mode == UiBlendMode::Normal
                                && *prev_st == UiStencilState::default() =>
                            {
                                *count += 1;
                            }
                            _ => packet.commands.push(UiPassCommand::DrawDynamicAtlasRange {
                                first: fq,
                                count: 1,
                                blend_mode: UiBlendMode::Normal,
                                stencil: UiStencilState::default(),
                            }),
                        }
                        drew_gutter = true;
                    }
                }
                if !drew_gutter && it.checked {
                    self.emit_overlay_msdf_text(
                        packet,
                        "✓",
                        snap_dp_to_physical_px(content_x + m.margin_x + 0.4, s),
                        snap_dp_to_physical_px(ir[1] + 3.0, s),
                        m.icon_size,
                        tcol,
                        m.font_size,
                        true,
                        menu_clip,
                    );
                }
                let lbl_laid = layout_rich_text(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    &it.label,
                    Some(4096.0),
                    tcol,
                    m.font_size,
                    1.28,
                    rh_text::FontFamilyKind::Ui,
                    400,
                    0.0,
                    0.0,
                    "left",
                    false,
                    s,
                    true,
                    self.time_s,
                    None,
                );
                let text_y = snap_dp_to_physical_px(
                    ir[1] + ((ir[3] * s - lbl_laid.height * s) * 0.5).floor().max(0.0) / s,
                    s,
                );
                Self::push_positioned_glyphs(
                    packet,
                    &lbl_laid.glyphs,
                    label_x,
                    text_y,
                    menu_clip,
                    Mat4::IDENTITY.cols,
                    s,
                    UiStencilState::default(),
                );
                if !it.submenu.is_empty() {
                    if let Some(entry) = self
                        .dynamic_atlas
                        .get_and_touch("gd_ico_submenu_arrow", self.frame_counter)
                    {
                        let asz = m.icon_size;
                        let ax = snap_dp_to_physical_px(ir[0] + ir[2] - m.margin_x - asz, s);
                        let ay = snap_dp_to_physical_px(ir[1] + ((ir[3] - asz) * 0.5).max(0.0), s);
                        let fq = packet.atlas_quads.len() as u32;
                        packet.atlas_quads.push(UiAtlasQuadInstance {
                            rect: [ax, ay, asz, asz],
                            uv: entry.uv,
                            tint: [224.0 / 255.0, 224.0 / 255.0, 224.0 / 255.0, 1.0],
                            radii: [0.0; 4],
                            border_color: [0.0; 4],
                            params: [0.0, 1.0, 0.0, 0.0],
                            clip_rect: menu_clip,
                            transform: Mat4::IDENTITY.cols,
                        });
                        match packet.commands.last_mut() {
                            Some(UiPassCommand::DrawDynamicAtlasRange {
                                count,
                                blend_mode,
                                stencil: prev_st,
                                ..
                            }) if *blend_mode == UiBlendMode::Normal
                                && *prev_st == UiStencilState::default() =>
                            {
                                *count += 1;
                            }
                            _ => packet.commands.push(UiPassCommand::DrawDynamicAtlasRange {
                                first: fq,
                                count: 1,
                                blend_mode: UiBlendMode::Normal,
                                stencil: UiStencilState::default(),
                            }),
                        }
                    } else {
                        self.emit_overlay_msdf_text(
                            packet,
                            "→",
                            snap_dp_to_physical_px(ir[0] + ir[2] - m.margin_x - m.icon_size, s),
                            text_y,
                            m.icon_size,
                            [224.0 / 255.0, 224.0 / 255.0, 224.0 / 255.0, 1.0],
                            m.font_size,
                            false,
                            menu_clip,
                        );
                    }
                } else if let Some(ref sc) = it.shortcut {
                    if !sc.is_empty() {
                        let sc_laid = layout_rich_text(
                            &mut self.atlas,
                            &mut self.coverage_atlas,
                            sc,
                            Some(220.0),
                            [101.0 / 255.0, 101.0 / 255.0, 101.0 / 255.0, 1.0],
                            m.font_size,
                            1.28,
                            rh_text::FontFamilyKind::Ui,
                            400,
                            0.0,
                            0.0,
                            "left",
                            false,
                            s,
                            true,
                            self.time_s,
                            None,
                        );
                        let sc_x = snap_dp_to_physical_px(
                            (ir[0] + ir[2] - m.margin_x - sc_laid.width).max(label_x + 20.0),
                            s,
                        );
                        let sc_y = snap_dp_to_physical_px(
                            ir[1] + ((ir[3] * s - sc_laid.height * s) * 0.5).floor().max(0.0) / s,
                            s,
                        );
                        Self::push_positioned_glyphs(
                            packet,
                            &sc_laid.glyphs,
                            sc_x,
                            sc_y,
                            menu_clip,
                            Mat4::IDENTITY.cols,
                            s,
                            UiStencilState::default(),
                        );
                    }
                }
                let mid = if !it.id.is_empty() {
                    it.id.clone()
                } else {
                    format!("ctx_menu_item_{}", ii)
                };
                let minfo = ComputedNodeInfo {
                    id: mid.clone(),
                    tag: if it.separator { "MenuHeading" } else { "MenuItem" }.into(),
                    rect: *ir,
                    hot_rect: [ir[0], top, ir[2], bottom - top],
                    clip_rect: menu_clip,
                    world_transform: Mat4::IDENTITY.cols,
                    pointer_events: actionable,
                    on_click: if actionable {
                        it.command.clone()
                    } else {
                        None
                    },
                    hit_contour: Vec::new(),
                    is_retainer: false,
                    retainer_redrawn: false,
                    color_rgba: tcol,
                    text: Some(it.label.clone()),
                    guide_id: format!("menu.item.{}", mid),
                    guide_i18n_key: None,
                    text_en: Some(it.label.clone()),
                    reveal_chain: None,
                    stable_ref: mid,
                    is_popup_or_menu: true,
                    resolved_asset: None,
                    text_fit_applied: None,
                    layout_rect: None,
                };
                self.push_synthesized_node(packet, minfo);
            }
            if extent > 0.0 && clip_h > 0.0 {
                let size = (clip_h * clip_h / (clip_h + extent)).max(12.0).min(clip_h);
                let thumb = snap_size_rect_dp([
                    panel_rect[0] + panel_rect[2] - 6.0,
                    clip_y + (clip_h - size) * offset / extent,
                    3.0,
                    size,
                ], s);
                Self::push_solid_sdf_quad(
                    packet,
                    thumb,
                    [1.5; 4],
                    [0.55, 0.55, 0.55, 0.75],
                    menu_clip,
                    Mat4::IDENTITY.cols,
                    UiStencilState::default(),
                );
            }
        }
    }

    pub(super) fn emit_hover_tooltip_overlay(&mut self, packet: &mut UiRenderPacket) {
        if !self.active_tooltip.visible || self.guide_overlay.active {
            return;
        }
        let tip = self.active_tooltip.clone();
        if tip.popup_rect[2] < 4.0 || tip.popup_rect[3] < 4.0 {
            return;
        }
        let full_clip = [0.0, 0.0, self.env.viewport_w, self.env.viewport_h];
        let first = packet.sdf_instances.len() as u32;
        packet.sdf_instances.push(UiSdfInstance {
            rect: tip.popup_rect,
            radii: [7.0; 4],
            color0: [0.09, 0.11, 0.16, 0.97],
            color1: [0.07, 0.09, 0.13, 0.98],
            border_color: [0.35, 0.65, 1.0, 0.45],
            shadow_color: [0.0, 0.0, 0.0, 0.48],
            shape_params: [snap_stroke_dp(1.1, self.dpi_scale), 0.0, 0.0, 0.0],
            shadow_grad: [std::f32::consts::FRAC_PI_2, 0.0, 6.0, 14.0],
            extra_fx: [0.0; 4],
            mat_ctrl: [0.0; 4],
            comp_ctrl: [0.0, 1.0, 0.0, 0.0],
            clip_rect: full_clip,
            transform: Mat4::IDENTITY.cols,
            color2: [0.0; 4],
            border_color1: [0.0; 4],
            optical_fx: [0.0, 1.0, 0.0, 0.0],
        });
        packet.commands.push(UiPassCommand::DrawSdfRange {
            first,
            count: 1,
            blend_mode: UiBlendMode::Normal,
            stencil: UiStencilState::default(),
        });
        let [tx, ty, tw, _] = tip.popup_rect;
        let mut cy = ty + 6.0;
        if !tip.title.is_empty() {
            let title_w = if tip.shortcut.is_some() {
                let sc_w = tip
                    .shortcut
                    .as_deref()
                    .map(|sc| (sc.chars().count() as f32 * 6.8 + 10.0).clamp(24.0, 62.0) + 10.0)
                    .unwrap_or(0.0);
                (tw - 18.0 - sc_w).max(40.0)
            } else {
                (tw - 16.0).max(40.0)
            };
            self.emit_overlay_msdf_text(
                packet,
                &tip.title,
                tx + 8.0,
                cy,
                title_w,
                [0.95, 0.98, 1.0, 1.0],
                11.5,
                true,
                full_clip,
            );
            if let Some(ref sc) = tip.shortcut {
                let pill_w = (sc.chars().count() as f32 * 6.8 + 10.0).clamp(24.0, 62.0);
                let pill_r = [tx + tw - pill_w - 8.0, cy - 1.0, pill_w, 16.0];
                Self::push_solid_sdf_quad(
                    packet,
                    pill_r,
                    [4.0; 4],
                    [0.18, 0.22, 0.30, 0.95],
                    full_clip,
                    Mat4::IDENTITY.cols,
                    UiStencilState::default(),
                );
                self.emit_overlay_msdf_text(
                    packet,
                    sc,
                    pill_r[0] + 4.0,
                    pill_r[1] + 2.0,
                    pill_w - 6.0,
                    [0.72, 0.84, 1.0, 0.96],
                    9.5,
                    false,
                    full_clip,
                );
            }
            let title_approx_w: f32 = tip
                .title
                .chars()
                .map(|ch| if (ch as u32) > 0x7F { 12.0 } else { 6.9 })
                .sum();
            let title_lines = (title_approx_w / title_w).ceil().max(1.0);
            cy += title_lines * 16.5 + 2.0;
        }
        if !tip.body.is_empty() {
            self.emit_overlay_msdf_text(
                packet,
                &tip.body,
                tx + 8.0,
                cy,
                (tw - 16.0).max(40.0),
                [0.74, 0.80, 0.90, 0.95],
                10.5,
                false,
                full_clip,
            );
        }
    }

    pub(super) fn emit_enhanced_color_picker_extras(
        &mut self,
        pop: &crate::editor_widgets::OpenColorPickerState,
        packet: &mut UiRenderPacket,
        full_clip: [f32; 4],
    ) {
        // Eyedropper button
        Self::push_solid_sdf_quad(
            packet,
            pop.eyedropper_rect,
            [5.0; 4],
            [0.20, 0.24, 0.30, 0.92],
            full_clip,
            Mat4::IDENTITY.cols,
            UiStencilState::default(),
        );
        self.emit_overlay_msdf_text(
            packet,
            "⌖",
            pop.eyedropper_rect[0] + 5.0,
            pop.eyedropper_rect[1] + 2.0,
            16.0,
            [0.90, 0.94, 1.0, 1.0],
            12.0,
            false,
            full_clip,
        );

        // HDR Intensity bar (0.0..8.0) when hdr == true
        if pop.hdr && pop.hdr_rect[2] > 10.0 {
            let [hx, hy, hw, hh] = pop.hdr_rect;
            Self::push_solid_sdf_quad(
                packet,
                pop.hdr_rect,
                [4.0; 4],
                [0.14, 0.17, 0.23, 0.95],
                full_clip,
                Mat4::IDENTITY.cols,
                UiStencilState::default(),
            );
            let ratio = (pop.hdr_intensity / 8.0).clamp(0.0, 1.0);
            Self::push_solid_sdf_quad(
                packet,
                [hx, hy, (hw * ratio).max(4.0), hh],
                [4.0; 4],
                [0.95, 0.65, 0.20, 0.85],
                full_clip,
                Mat4::IDENTITY.cols,
                UiStencilState::default(),
            );
            self.emit_overlay_msdf_text(
                packet,
                &format!("HDR {:.2}x", pop.hdr_intensity),
                hx + 6.0,
                hy + 1.0,
                hw - 10.0,
                [0.98, 0.98, 1.0, 1.0],
                10.0,
                true,
                full_clip,
            );
        }

        // Swatches strip + '+' save swatch button
        for (sw_hex, sr) in pop.swatches.iter().zip(&pop.swatch_rects) {
            let col = crate::editor_widgets::parse_color_or_default(sw_hex, [0.8, 0.8, 0.8, 1.0]);
            Self::push_solid_sdf_quad(
                packet,
                *sr,
                [3.5; 4],
                col,
                full_clip,
                Mat4::IDENTITY.cols,
                UiStencilState::default(),
            );
        }
        Self::push_solid_sdf_quad(
            packet,
            pop.add_swatch_rect,
            [3.5; 4],
            [0.20, 0.24, 0.30, 0.95],
            full_clip,
            Mat4::IDENTITY.cols,
            UiStencilState::default(),
        );
        self.emit_overlay_msdf_text(
            packet,
            "+",
            pop.add_swatch_rect[0] + 5.0,
            pop.add_swatch_rect[1] + 1.0,
            14.0,
            [0.95, 0.98, 1.0, 1.0],
            12.0,
            true,
            full_clip,
        );
    }

    pub(super) fn collect_avoid_rects(&self) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        if let Some(ref cp) = self.open_color_picker {
            out.push(cp.popover_rect);
        }
        if let Some(ref cb) = self.open_combo_box {
            out.push(cb.popover_rect);
        }
        if let Some(ref cm) = self.open_context_menu {
            for lvl in &cm.levels {
                out.push(lvl.rect);
            }
        }
        out
    }

    pub(super) fn open_combo_box_for_node(&mut self, node_id: &str, vm_key: &str) {
        if self
            .open_combo_box
            .as_ref()
            .is_some_and(|c| c.node_id == node_id)
        {
            self.open_combo_box = None;
            self.invalidate_ui_state();
            return;
        }
        let anchor_rect = self
            .pointer_entries()
            .iter()
            .find(|(i, _)| i.id == node_id)
            .map(|(i, _)| i.rect)
            .unwrap_or([self.env.viewport_w * 0.5, 160.0, 160.0, 26.0]);
        let (opts_csv, multi, searchable, on_change) = self
            .template
            .as_ref()
            .map(|tpl| {
                let opts = find_template_attr(tpl, node_id, "options").unwrap_or_default();
                let multi = find_template_attr(tpl, node_id, "multi").is_some_and(|v| v == "true");
                let search =
                    find_template_attr(tpl, node_id, "searchable").is_some_and(|v| v == "true");
                let on_ch = find_template_attr(tpl, node_id, "on-change")
                    .or_else(|| find_template_attr(tpl, node_id, "@change"));
                (opts, multi, search, on_ch)
            })
            .unwrap_or_default();
        let options: Vec<String> = opts_csv
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let cur_val = self
            .view_model
            .strings
            .get(vm_key)
            .cloned()
            .unwrap_or_default();
        self.open_combo_box = Some(OpenComboBoxState::from_node_scaled(
            node_id.to_string(),
            vm_key.to_string(),
            on_change,
            anchor_rect,
            options,
            multi,
            searchable,
            &cur_val,
            self.env.viewport_w,
            self.env.viewport_h,
            self.dpi_scale,
        ));
        self.invalidate_ui_state();
    }

    pub(super) fn select_combo_box_option(
        &mut self,
        opt: &str,
        close_if_single: bool,
    ) -> Option<String> {
        let pop = self.open_combo_box.as_ref()?;
        let vm_key = pop.vm_key.clone();
        let on_change = pop.on_change.clone();
        let is_multi = pop.multi;
        let cur_val = self
            .view_model
            .strings
            .get(&vm_key)
            .cloned()
            .unwrap_or_default();
        let next_val = pop.toggle_or_select_value(opt, &cur_val);
        self.view_model.set_string(vm_key.clone(), next_val.clone());
        let evt = format!("ui.select.set:{vm_key}:{next_val}");
        self.push_widget_event(evt.clone());
        self.push_widget_event(format!("ui.select.changed:{vm_key}:{next_val}"));
        if let Some(ref cmd) = on_change {
            self.push_widget_event(cmd.clone());
        }
        if close_if_single && !is_multi {
            self.open_combo_box = None;
        }
        self.invalidate_ui_state();
        Some(on_change.unwrap_or(evt))
    }

    pub(super) fn update_tooltip_for_hover(&mut self, hit_id: Option<&str>) {
        let Some(hid) = hit_id else {
            self.active_tooltip.reset();
            return;
        };
        let Some(tpl) = self.template.as_ref() else {
            self.active_tooltip.reset();
            return;
        };
        let tip = find_template_attr(tpl, hid, "tooltip");
        let guide_txt = find_template_attr(tpl, hid, "guide-text")
            .or_else(|| find_template_attr(tpl, hid, "guide-text-en"))
            .or_else(|| find_template_attr(tpl, hid, "description"));
        let shortcut = find_template_attr(tpl, hid, "shortcut");
        let (title, body) = match (tip, guide_txt) {
            (Some(t), Some(b)) if t != b => (t, b),
            (Some(t), _) => (t, String::new()),
            (None, Some(b)) => (b, String::new()),
            (None, None) => {
                self.active_tooltip.reset();
                return;
            }
        };
        let anchor_rect = self
            .pointer_entries()
            .iter()
            .find(|(i, _)| i.id == hid)
            .map(|(i, _)| i.rect)
            .unwrap_or([0.0; 4]);
        self.active_tooltip
            .update_target(Some(hid), title, body, shortcut, anchor_rect);
    }

    pub(super) fn try_handle_special_text_token(
        &mut self,
        text: &str,
    ) -> Option<(bool, String, String)> {
        if text == "\t" {
            let combo = if self.input_shift_held {
                "Shift+Tab"
            } else {
                "Tab"
            };
            let rec = self.dispatch_key_with_origin(combo, InputOrigin::Human);
            return Some((
                rec.accepted,
                rec.focused_id.unwrap_or_default(),
                rec.matched_command.unwrap_or_default(),
            ));
        }
        let t = text.trim();
        if t == "\x1b" {
            let rec = self.dispatch_key_with_origin("Esc", InputOrigin::Human);
            return Some((
                rec.accepted,
                rec.focused_id.unwrap_or_default(),
                rec.matched_command.unwrap_or_default(),
            ));
        }
        if let Some(rest) = t.strip_prefix("__rh_key:") {
            let parts: Vec<&str> = rest.split(':').collect();
            let key = parts.first().copied().unwrap_or("");
            // A host can retain the last payload after a pointer dismissal.
            // A menu-only probe must fall through to the host without editing text.
            if let Some(action) = key.strip_prefix("Menu.") {
                let skip = || Some((false, String::new(), String::new()));
                if self.open_context_menu.is_none() {
                    return skip();
                }
                let action = action.to_ascii_lowercase();
                match action.as_str() {
                    "delete" | "active" => return Some((true, String::new(), String::new())),
                    "up" | "down" | "left" | "right" | "home" | "end"
                    | "enter" | "return" | "escape" | "esc" => {}
                    _ => return skip(),
                }
                let rec = self.dispatch_key_with_origin(&action, InputOrigin::Human);
                return Some((
                    rec.accepted,
                    String::new(),
                    rec.matched_command.unwrap_or_default(),
                ));
            }
            let ctrl = parts
                .get(1)
                .is_some_and(|v| *v != "0" && !v.eq_ignore_ascii_case("false"));
            let shift = parts
                .get(2)
                .is_some_and(|v| *v != "0" && !v.eq_ignore_ascii_case("false"));
            let alt = parts
                .get(3)
                .is_some_and(|v| *v != "0" && !v.eq_ignore_ascii_case("false"));
            let mut combo = String::new();
            if ctrl {
                combo.push_str("Ctrl+");
            }
            if shift {
                combo.push_str("Shift+");
            }
            if alt {
                combo.push_str("Alt+");
            }
            combo.push_str(key);
            if combo.eq_ignore_ascii_case("delete") {
                // An open search popup owns text input. Forward Delete must not reach the
                // underlying code selection, even if the control's focus id has not changed.
                if let Some(fid) = self.focused_id.as_ref() {
                    if self.code_editors.get(fid).is_some_and(|ce| ce.find_open)
                        || self.open_combo_box.is_some()
                        || self.open_context_menu.is_some()
                        || self.open_color_picker.is_some()
                    {
                        return Some((false, fid.clone(), String::new()));
                    }
                }
            }
            let prev_mods = (
                self.input_shift_held,
                self.input_ctrl_held,
                self.input_alt_held,
            );
            self.input_shift_held = shift;
            self.input_ctrl_held = ctrl;
            self.input_alt_held = alt;
            let rec = self.dispatch_key_with_origin(&combo, InputOrigin::Human);
            self.input_shift_held = prev_mods.0;
            self.input_ctrl_held = prev_mods.1;
            self.input_alt_held = prev_mods.2;
            let fid = rec.focused_id.unwrap_or_default();
            let cmd = rec.matched_command.unwrap_or_default();
            // A consumed forward delete returns the edited value, including a genuinely
            // empty one. At end of text there is no edit. Do not hand an empty command
            // or a code editor's key receipt to the host as replacement text.
            if combo.eq_ignore_ascii_case("delete") && self.is_text_input_focused() {
                if cmd.starts_with("code.key:") {
                    if let Some(ce) = self.code_editors.get(&fid) {
                        return Some((true, fid, ce.editor.text().to_string()));
                    }
                }
                if !cmd.starts_with("editor.text_key:") {
                    return Some((false, fid, String::new()));
                }
            }
            let val_out = if cmd.starts_with("editor.text_key:") {
                self.text_editors
                    .get(&fid)
                    .map(|ed| ed.text().to_string())
                    .unwrap_or_default()
            } else {
                cmd
            };
            return Some((rec.accepted, fid, val_out));
        }
        None
    }
}

// A changed binding, selector, action or identity must go through the compiler.
// Keep this pattern exhaustive so new authored fields require an explicit decision.
fn authored(n: &UiTemplateNode) -> impl PartialEq + '_ {
    let UiTemplateNode {
        tag,
        id: _,
        name,
        classes,
        text,
        on_click,
        condition_expr,
        bindings,
        attrs,
        space,
        world_mode,
        world_pos,
        world_size,
        guide_id,
        guide_i18n_key,
        text_en,
        hot_target_id,
        reveal_chain,
        loc_key,
        loc_args,
        loc_asset,
        variant_overrides,
        screen_marker: _,
        children: _,
        inline_style: _,
        style_plan: _,
        compiled_bindings: _,
        compiled_condition: _,
        world_slot: _,
    } = n;
    (
        (
            tag,
            name,
            classes,
            text,
            on_click,
            condition_expr,
            bindings,
            attrs,
            space,
        ),
        (
            world_mode,
            world_pos,
            world_size,
            guide_id,
            guide_i18n_key,
            text_en,
        ),
        (
            hot_target_id,
            reveal_chain,
            loc_key,
            loc_args,
            loc_asset,
            variant_overrides,
        ),
    )
}

fn only_style_node(old: &UiTemplateNode, new: &UiTemplateNode) -> bool {
    old.id == new.id && same_declaration_except_id(old, new)
}

fn same_declaration_except_id(old: &UiTemplateNode, new: &UiTemplateNode) -> bool {
    old.screen_marker.is_none() && new.screen_marker.is_none()
        && new.space == UiPanelSpace::ScreenHud2D
        // The compiler uses style presence to lower a bound Panel if to LocalIf.
        && !(old.condition_expr.is_some() && old.tag.eq_ignore_ascii_case("Panel")
            && old.inline_style.is_some() != new.inline_style.is_some())
        && authored(old) == authored(new)
        && old.children.len() == new.children.len()
}

fn only_style(old: &UiTemplateNode, new: &UiTemplateNode) -> bool {
    only_style_node(old, new)
        && old
            .children
            .iter()
            .zip(&new.children)
            .all(|(a, b)| only_style(a, b))
}

fn copy_styles(dest: &mut UiTemplateNode, src: &UiTemplateNode) {
    dest.inline_style.clone_from(&src.inline_style);
    dest.style_plan.clone_from(&src.style_plan);
    for (d, s) in dest.children.iter_mut().zip(&src.children) {
        copy_styles(d, s);
    }
}

fn unique_ids<'a>(n: &'a UiTemplateNode, ids: &mut HashSet<&'a str>) -> Result<(), String> {
    if !ids.insert(&n.id) {
        return Err(format!("duplicate node id '{}' in subtree patch", n.id));
    }
    for child in &n.children {
        unique_ids(child, ids)?;
    }
    Ok(())
}

fn find_branch<'a>(
    n: &'a UiTemplateNode,
    id: &str,
    path: &mut Vec<usize>,
) -> Option<&'a UiTemplateNode> {
    if n.id == id {
        return Some(n);
    }
    for (i, child) in n.children.iter().enumerate() {
        if let Some(found) = find_branch(child, id, path) {
            path.push(i);
            return Some(found);
        }
    }
    None
}

fn replace_template_subtree(
    node: &mut UiTemplateNode,
    target_id: &str,
    replacement: &UiTemplateNode,
    touched_ids: &mut Vec<String>,
    path: &mut Vec<usize>,
) -> bool {
    if node.id == target_id {
        collect_subtree_ids(node, touched_ids);
        *node = replacement.clone();
        collect_subtree_ids(node, touched_ids);
        return true;
    }
    for (index, ch) in node.children.iter_mut().enumerate() {
        if replace_template_subtree(ch, target_id, replacement, touched_ids, path) {
            path.push(index);
            touched_ids.push(node.id.clone());
            return true;
        }
    }
    false
}

fn collect_subtree_ids(node: &UiTemplateNode, out: &mut Vec<String>) {
    out.push(node.id.clone());
    for ch in &node.children {
        collect_subtree_ids(ch, out);
    }
}
