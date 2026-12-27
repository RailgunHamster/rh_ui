//! `VirtualTreeDataGrid` — `O(visible_rows)` Virtualized Hierarchical Tree-Table (`NG-07`).
//!
//! Supports 100,000+ hierarchical nodes with `< 0.5 ms` visible viewport window build,
//! expand/collapse disclosure arrows with per-depth indentation, multi-column proportional & pixel widths,
//! interactive column-header sorting (preserving parent-child hierarchy), and ancestor-preserving search filtering.

use crate::widget_theme::GamepadNavAction;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;

pub type TreeNodeId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TreeColumnWidth {
    FixedPx(f32),
    Proportional(f32),
}

impl Default for TreeColumnWidth {
    fn default() -> Self {
        Self::Proportional(1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDirection {
    Ascending,
    Descending,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TreeColumnSpec {
    pub id: String,
    pub title: String,
    pub width: TreeColumnWidth,
    pub min_px: f32,
    pub sortable: bool,
    pub align: String,
}

impl TreeColumnSpec {
    pub fn fixed(id: impl Into<String>, title: impl Into<String>, px: f32) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            width: TreeColumnWidth::FixedPx(px.max(24.0)),
            min_px: 24.0,
            sortable: true,
            align: "left".to_string(),
        }
    }

    pub fn proportional(id: impl Into<String>, title: impl Into<String>, weight: f32) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            width: TreeColumnWidth::Proportional(weight.max(0.1)),
            min_px: 48.0,
            sortable: true,
            align: "left".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TreeCellValue {
    Text(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

impl TreeCellValue {
    pub fn display_text(&self) -> String {
        match self {
            Self::Text(s) => s.clone(),
            Self::Int(i) => i.to_string(),
            Self::Float(f) => format!("{f:.2}"),
            Self::Bool(b) => {
                if *b {
                    "true".into()
                } else {
                    "false".into()
                }
            }
        }
    }

    pub fn cmp_cell(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a.cmp(b),
            (Self::Float(a), Self::Float(b)) => a.total_cmp(b),
            (Self::Int(a), Self::Float(b)) => (*a as f64).total_cmp(b),
            (Self::Float(a), Self::Int(b)) => a.total_cmp(&(*b as f64)),
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (a, b) => a.display_text().cmp(&b.display_text()),
        }
    }

    pub fn contains_case_insensitive(&self, needle_lower: &str) -> bool {
        match self {
            Self::Text(s) => {
                let clean = if let Some(rest) = s.strip_prefix("@ico:") {
                    rest.split_once(':')
                        .map(|(_, tail)| tail)
                        .unwrap_or(s.as_str())
                } else {
                    s.as_str()
                };
                contains_ascii_or_unicode_lower(clean, needle_lower)
            }
            Self::Int(i) => i.to_string().contains(needle_lower),
            Self::Float(f) => format!("{f:.2}").contains(needle_lower),
            Self::Bool(b) => {
                let lit = if *b { "true" } else { "false" };
                lit.contains(needle_lower)
            }
        }
    }
}

fn contains_ascii_or_unicode_lower(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let nb = needle_lower.as_bytes();
        let hb = haystack.as_bytes();
        if nb.len() > hb.len() {
            return false;
        }
        return hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb));
    }
    haystack.to_lowercase().contains(needle_lower)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TreeDataNode {
    pub node_id: TreeNodeId,
    pub semantic_id: String,
    pub parent: Option<TreeNodeId>,
    pub children: Vec<TreeNodeId>,
    pub depth: u16,
    pub expanded: bool,
    pub cells: Vec<TreeCellValue>,
    #[serde(default)]
    pub meta: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisibleTreeCell {
    pub col_index: usize,
    pub text: String,
    pub rect: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisibleTreeRow {
    pub visible_index: usize,
    pub node_id: TreeNodeId,
    pub semantic_id: String,
    pub depth: u16,
    pub has_children: bool,
    pub expanded: bool,
    pub selected: bool,
    pub row_rect: [f32; 4],
    pub arrow_rect: Option<[f32; 4]>,
    pub indent_px: f32,
    pub cells: Vec<VisibleTreeCell>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisibleTreeColumnHeader {
    pub col_index: usize,
    pub id: String,
    pub title: String,
    pub rect: [f32; 4],
    pub sort_direction: Option<SortDirection>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TreeDropMode {
    Above,
    Inside,
    Below,
}

impl TreeDropMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::Inside => "inside",
            Self::Below => "below",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VirtualTreeWindow {
    pub total_nodes: usize,
    pub total_visible_rows: usize,
    pub first_visible_index: usize,
    pub instantiated_rows: usize,
    pub scroll_y: f32,
    pub total_content_height: f32,
    pub headers: Vec<VisibleTreeColumnHeader>,
    pub rows: Vec<VisibleTreeRow>,
    pub build_time_us: u64,
}

/// High-performance virtualized hierarchical tree-table (`100,000+` nodes, `O(visible_rows)` frame build).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VirtualTreeDataGrid {
    pub id: String,
    pub columns: Vec<TreeColumnSpec>,
    pub row_height: f32,
    pub header_height: f32,
    pub indent_per_depth_px: f32,
    nodes: Vec<TreeDataNode>,
    roots: Vec<TreeNodeId>,
    visible_rows: Vec<TreeNodeId>,
    dirty_projection: bool,
    active_sort: Option<(usize, SortDirection)>,
    search_filter: String,
    selected_node: Option<TreeNodeId>,
    #[serde(default)]
    selected_nodes: Vec<TreeNodeId>,
    #[serde(default)]
    selection_anchor: Option<TreeNodeId>,
    /// Bound hosts opting into full semantic selection receipts.
    #[serde(skip)]
    pub(crate) multi_select: bool,
    /// The document owner commits semantic row-center drops.
    #[serde(skip)]
    pub(crate) drop_on_row: bool,
    #[serde(default)]
    pub active_drop_target: Option<(TreeNodeId, TreeDropMode)>,
    /// Tracks rightmost open DFS spine during incremental bulk insertion so pre-order population stays O(1) clean.
    insertion_spine: Vec<TreeNodeId>,
}

impl VirtualTreeDataGrid {
    pub fn new(id: impl Into<String>, columns: Vec<TreeColumnSpec>) -> Self {
        Self {
            id: id.into(),
            columns,
            row_height: 26.0,
            header_height: 28.0,
            indent_per_depth_px: 12.0,
            nodes: Vec::new(),
            roots: Vec::new(),
            visible_rows: Vec::new(),
            dirty_projection: false,
            active_sort: None,
            search_filter: String::new(),
            selected_node: None,
            selected_nodes: Vec::new(),
            selection_anchor: None,
            multi_select: false,
            drop_on_row: false,
            active_drop_target: None,
            insertion_spine: Vec::new(),
        }
    }

    pub fn reserve_nodes(&mut self, additional: usize) {
        self.nodes.reserve(additional);
        self.visible_rows.reserve(additional);
    }

    pub fn total_node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn node(&self, id: TreeNodeId) -> Option<&TreeDataNode> {
        self.nodes.get(id as usize)
    }

    pub fn set_node_meta(
        &mut self,
        id: TreeNodeId,
        key: impl Into<String>,
        value: impl Into<String>,
    ) {
        if let Some(n) = self.nodes.get_mut(id as usize) {
            n.meta.insert(key.into(), value.into());
        }
    }

    pub fn node_meta(&self, id: TreeNodeId) -> Option<&std::collections::BTreeMap<String, String>> {
        self.nodes.get(id as usize).map(|n| &n.meta)
    }

    pub fn selected_node(&self) -> Option<TreeNodeId> {
        self.selected_node
    }

    pub fn selected_nodes(&self) -> &[TreeNodeId] {
        &self.selected_nodes
    }

    pub fn is_selected(&self, node_id: TreeNodeId) -> bool {
        self.selected_node == Some(node_id) || self.selected_nodes.contains(&node_id)
    }

    pub fn select_node(&mut self, node_id: Option<TreeNodeId>) {
        let valid = node_id.filter(|&id| (id as usize) < self.nodes.len());
        self.selected_node = valid;
        self.selected_nodes.clear();
        if let Some(id) = valid {
            self.selected_nodes.push(id);
            self.selection_anchor = Some(id);
        } else {
            self.selection_anchor = None;
        }
    }

    pub(crate) fn selection_anchor(&self) -> Option<TreeNodeId> {
        self.selection_anchor
    }

    // VM entries are reconstructed when a selection flag changes. Preserve the
    // range origin and primary by object identity, not by previous row index.
    pub(crate) fn restore_selection(
        &mut self,
        ids: Vec<TreeNodeId>,
        anchor: Option<&str>,
        primary: Option<&str>,
    ) {
        let find = |key: Option<&str>| {
            key.and_then(|key| {
                ids.iter()
                    .copied()
                    .find(|&id| self.node(id).is_some_and(|n| n.semantic_id == key))
            })
        };
        let last = find(primary).or_else(|| ids.last().copied());
        let origin = find(anchor).or(last);
        self.selected_node = last;
        self.selection_anchor = origin;
        self.selected_nodes = ids;
    }

    pub fn select_with_modifiers(&mut self, node_id: TreeNodeId, ctrl: bool, shift: bool) {
        if (node_id as usize) >= self.nodes.len() {
            return;
        }
        self.ensure_projection();
        if shift {
            let anchor = self
                .selection_anchor
                .or(self.selected_node)
                .unwrap_or(node_id);
            let pos_a = self.visible_rows.iter().position(|&id| id == anchor);
            let pos_b = self.visible_rows.iter().position(|&id| id == node_id);
            if let (Some(ia), Some(ib)) = (pos_a, pos_b) {
                let (lo, hi) = if ia <= ib { (ia, ib) } else { (ib, ia) };
                if !ctrl {
                    self.selected_nodes.clear();
                }
                for &id in &self.visible_rows[lo..=hi] {
                    if !self.selected_nodes.contains(&id) {
                        self.selected_nodes.push(id);
                    }
                }
                self.selected_node = Some(node_id);
                return;
            }
        }
        if ctrl {
            if let Some(pos) = self.selected_nodes.iter().position(|&id| id == node_id) {
                self.selected_nodes.remove(pos);
                self.selected_node = self.selected_nodes.last().copied();
                if self.selection_anchor == Some(node_id) {
                    self.selection_anchor = self.selected_node;
                }
            } else {
                self.selected_nodes.push(node_id);
                self.selected_node = Some(node_id);
                self.selection_anchor = Some(node_id);
            }
        } else {
            self.select_node(Some(node_id));
        }
    }

    pub fn navigate_selection(&mut self, key: &str, shift: bool) -> Option<TreeNodeId> {
        self.ensure_projection();
        if self.visible_rows.is_empty() {
            return None;
        }
        let cur_idx = self
            .selected_node
            .and_then(|id| self.visible_rows.iter().position(|&r| r == id));
        let next_idx = match key.to_ascii_lowercase().as_str() {
            "up" | "arrowup" => cur_idx.map(|i| i.saturating_sub(1)).unwrap_or(0),
            "down" | "arrowdown" => cur_idx
                .map(|i| (i + 1).min(self.visible_rows.len() - 1))
                .unwrap_or(0),
            "home" => 0,
            "end" => self.visible_rows.len() - 1,
            _ => return self.selected_node,
        };
        let nid = self.visible_rows[next_idx];
        self.select_with_modifiers(nid, false, shift);
        Some(nid)
    }

    /// Gamepad D-pad / face-button navigation for `<VirtualTreeDataGrid>`.
    ///
    /// - `Up` / `Down`: moves selection along visible rows (`ui.treegrid.select:{id}:{nid}`)
    /// - `Left`: collapses expanded node (`ui.treegrid.toggle:{id}:{nid}`) or jumps to parent
    /// - `Right`: expands collapsed node (`ui.treegrid.toggle:{id}:{nid}`) or enters first child
    /// - `Confirm`: activates selected node (`ui.tree.activate:{id}:{nid}`)
    pub fn handle_gamepad_nav(&mut self, action: GamepadNavAction) -> Vec<String> {
        self.ensure_projection();
        if self.visible_rows.is_empty() {
            return Vec::new();
        }
        let mut events = Vec::new();
        match action {
            GamepadNavAction::Up => {
                if let Some(nid) = self.navigate_selection("up", false) {
                    events.push(format!("ui.treegrid.select:{}:{}", self.id, nid));
                }
            }
            GamepadNavAction::Down => {
                if let Some(nid) = self.navigate_selection("down", false) {
                    events.push(format!("ui.treegrid.select:{}:{}", self.id, nid));
                }
            }
            GamepadNavAction::Left => {
                let Some(nid) = self.selected_node else {
                    let first = self.visible_rows[0];
                    self.select_node(Some(first));
                    events.push(format!("ui.treegrid.select:{}:{}", self.id, first));
                    return events;
                };
                let (has_children, expanded, parent) = match self.nodes.get(nid as usize) {
                    Some(n) => (!n.children.is_empty(), n.expanded, n.parent),
                    None => return events,
                };
                if has_children && expanded {
                    self.set_expanded(nid, false);
                    self.ensure_projection();
                    events.push(format!("ui.treegrid.toggle:{}:{}", self.id, nid));
                } else if let Some(pid) = parent {
                    self.select_node(Some(pid));
                    events.push(format!("ui.treegrid.select:{}:{}", self.id, pid));
                }
            }
            GamepadNavAction::Right => {
                let Some(nid) = self.selected_node else {
                    let first = self.visible_rows[0];
                    self.select_node(Some(first));
                    events.push(format!("ui.treegrid.select:{}:{}", self.id, first));
                    return events;
                };
                let (has_children, expanded, first_raw_child) = match self.nodes.get(nid as usize) {
                    Some(n) => (
                        !n.children.is_empty(),
                        n.expanded,
                        n.children.first().copied(),
                    ),
                    None => return events,
                };
                if has_children {
                    if !expanded {
                        self.set_expanded(nid, true);
                        self.ensure_projection();
                        events.push(format!("ui.treegrid.toggle:{}:{}", self.id, nid));
                    } else {
                        let first_vis_child = self
                            .visible_rows
                            .iter()
                            .position(|&r| r == nid)
                            .and_then(|pos| self.visible_rows.get(pos + 1).copied())
                            .filter(|&cid| {
                                self.nodes.get(cid as usize).and_then(|c| c.parent) == Some(nid)
                            })
                            .or(first_raw_child);
                        if let Some(cid) = first_vis_child {
                            self.select_node(Some(cid));
                            events.push(format!("ui.treegrid.select:{}:{}", self.id, cid));
                        }
                    }
                }
            }
            GamepadNavAction::Confirm => {
                let target = self.selected_node.or_else(|| {
                    let first = self.visible_rows[0];
                    self.select_node(Some(first));
                    Some(first)
                });
                if let Some(nid) = target {
                    events.push(format!("ui.tree.activate:{}:{}", self.id, nid));
                }
            }
            GamepadNavAction::PrevPage => {
                let cur_idx = self
                    .selected_node
                    .and_then(|id| self.visible_rows.iter().position(|&r| r == id))
                    .unwrap_or(0);
                let next_idx = cur_idx.saturating_sub(10);
                let nid = self.visible_rows[next_idx];
                self.select_node(Some(nid));
                events.push(format!("ui.treegrid.select:{}:{}", self.id, nid));
            }
            GamepadNavAction::NextPage => {
                let cur_idx = self
                    .selected_node
                    .and_then(|id| self.visible_rows.iter().position(|&r| r == id))
                    .unwrap_or(0);
                let next_idx = (cur_idx + 10).min(self.visible_rows.len() - 1);
                let nid = self.visible_rows[next_idx];
                self.select_node(Some(nid));
                events.push(format!("ui.treegrid.select:{}:{}", self.id, nid));
            }
            GamepadNavAction::Cancel => {
                self.select_node(None);
            }
            GamepadNavAction::ZoomIn | GamepadNavAction::ZoomOut => {}
        }
        events
    }

    /// Parses either native serialized `VirtualTreeDataGrid` JSON or game-SDK `TreeGridJsonDto` JSON.
    pub fn from_json_str(id: impl Into<String>, json_str: &str) -> Result<Self, String> {
        let fallback_id = id.into();
        if let Ok(mut native) = serde_json::from_str::<Self>(json_str) {
            if native.id.is_empty() {
                native.id = fallback_id;
            }
            native.ensure_projection();
            return Ok(native);
        }

        let dto: TreeGridJsonDto = serde_json::from_str(json_str).map_err(|e| e.to_string())?;
        let grid_id = dto.id.filter(|s| !s.is_empty()).unwrap_or(fallback_id);

        let columns: Vec<TreeColumnSpec> = dto
            .columns
            .into_iter()
            .map(|c| {
                let width = c
                    .width
                    .map(TreeColumnWidthDto::into_width)
                    .unwrap_or(TreeColumnWidth::Proportional(1.0));
                let default_min = match width {
                    TreeColumnWidth::FixedPx(_) => 24.0,
                    TreeColumnWidth::Proportional(_) => 48.0,
                };
                TreeColumnSpec {
                    id: c.id,
                    title: c.title,
                    width,
                    min_px: c.min_px.unwrap_or(default_min),
                    sortable: c.sortable.unwrap_or(true),
                    align: c.align.unwrap_or_else(|| "left".to_string()),
                }
            })
            .collect();

        let mut grid = Self::new(grid_id, columns);
        if let Some(rh) = dto.row_height {
            grid.row_height = rh.max(14.0);
        }
        if let Some(hh) = dto.header_height {
            grid.header_height = hh.max(0.0);
        }
        if let Some(ind) = dto.indent_per_depth_px {
            grid.indent_per_depth_px = ind.max(0.0);
        }
        grid.reserve_nodes(dto.nodes.len());

        let mut id_by_u64: HashMap<u64, TreeNodeId> = HashMap::with_capacity(dto.nodes.len());
        let mut id_by_str: HashMap<String, TreeNodeId> = HashMap::with_capacity(dto.nodes.len());
        let mut selected_list: Vec<TreeNodeId> = Vec::new();

        for (idx, ndto) in dto.nodes.into_iter().enumerate() {
            let parent_nid = match ndto.parent {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::Number(ref n)) => n.as_u64().and_then(|u| {
                    id_by_u64.get(&u).copied().or_else(|| {
                        u32::try_from(u)
                            .ok()
                            .filter(|&raw| (raw as usize) < grid.nodes.len())
                    })
                }),
                Some(serde_json::Value::String(ref s)) => id_by_str.get(s).copied().or_else(|| {
                    s.parse::<u64>()
                        .ok()
                        .and_then(|u| id_by_u64.get(&u).copied())
                }),
                _ => None,
            };

            let semantic_id = ndto
                .semantic_id
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| match &ndto.id {
                    Some(serde_json::Value::String(s)) if !s.is_empty() => s.clone(),
                    Some(serde_json::Value::Number(n)) => n.to_string(),
                    _ => format!("node_{idx}"),
                });

            let cells: Vec<TreeCellValue> = ndto
                .cells
                .into_iter()
                .map(json_value_to_tree_cell)
                .collect();

            let nid = grid.add_node(
                parent_nid,
                semantic_id.clone(),
                ndto.expanded.unwrap_or(false),
                cells,
            );

            if let Some(meta) = ndto.meta {
                if let Some(node) = grid.nodes.get_mut(nid as usize) {
                    node.meta = meta;
                }
            }

            id_by_str.insert(semantic_id, nid);
            match &ndto.id {
                Some(serde_json::Value::Number(n)) => {
                    if let Some(u) = n.as_u64() {
                        id_by_u64.insert(u, nid);
                    }
                }
                Some(serde_json::Value::String(s)) if !s.is_empty() => {
                    id_by_str.insert(s.clone(), nid);
                }
                _ => {
                    id_by_u64.entry(idx as u64).or_insert(nid);
                }
            }

            if ndto.selected.unwrap_or(false) {
                selected_list.push(nid);
            }
        }

        if !selected_list.is_empty() {
            grid.selected_node = selected_list.last().copied();
            grid.selection_anchor = grid.selected_node;
            grid.selected_nodes = selected_list;
        }
        grid.ensure_projection();
        Ok(grid)
    }

    pub fn resize_column(&mut self, col_index: usize, new_width_px: f32) -> bool {
        let Some(col) = self.columns.get_mut(col_index) else {
            return false;
        };
        let clamped = new_width_px.max(col.min_px);
        col.width = TreeColumnWidth::FixedPx(clamped);
        true
    }

    pub fn snapshot_column_widths(&self) -> Vec<(String, TreeColumnWidth)> {
        self.columns
            .iter()
            .map(|c| (c.id.clone(), c.width))
            .collect()
    }

    pub fn restore_column_widths(&mut self, saved: &[(String, TreeColumnWidth)]) {
        for (id, w) in saved {
            if let Some(c) = self.columns.iter_mut().find(|c| c.id == *id) {
                c.width = *w;
            }
        }
    }

    pub fn compute_drop_target(
        &mut self,
        viewport_rect: [f32; 4],
        scroll_y: f32,
        py: f32,
    ) -> Option<(TreeNodeId, TreeDropMode)> {
        self.ensure_projection();
        let body_top = viewport_rect[1] + self.header_height.max(0.0);
        let rh = self.row_height.max(14.0);
        if py < body_top || self.visible_rows.is_empty() {
            return None;
        }
        let rel = py - body_top + scroll_y.max(0.0);
        let vis_idx = ((rel / rh).floor() as usize).min(self.visible_rows.len() - 1);
        let frac = (rel - vis_idx as f32 * rh) / rh;
        let mode = if frac < 0.25 {
            TreeDropMode::Above
        } else if frac > 0.75 {
            TreeDropMode::Below
        } else {
            TreeDropMode::Inside
        };
        Some((self.visible_rows[vis_idx], mode))
    }

    pub(crate) fn can_reparent(&self, src_id: TreeNodeId, dst_id: TreeNodeId) -> bool {
        if src_id == dst_id
            || (src_id as usize) >= self.nodes.len()
            || (dst_id as usize) >= self.nodes.len()
        {
            return false;
        }
        // Reject dropping into own descendant
        let mut cur = Some(dst_id);
        while let Some(cid) = cur {
            if cid == src_id {
                return false;
            }
            cur = self.nodes.get(cid as usize).and_then(|n| n.parent);
        }
        true
    }

    pub fn reparent_node(
        &mut self,
        src_id: TreeNodeId,
        dst_id: TreeNodeId,
        mode: TreeDropMode,
    ) -> bool {
        if !self.can_reparent(src_id, dst_id) {
            return false;
        }
        // Detach from old parent/roots
        let old_parent = self.nodes[src_id as usize].parent;
        if let Some(op) = old_parent {
            if let Some(pnode) = self.nodes.get_mut(op as usize) {
                pnode.children.retain(|&c| c != src_id);
            }
        } else {
            self.roots.retain(|&r| r != src_id);
        }

        let new_parent = match mode {
            TreeDropMode::Inside => Some(dst_id),
            TreeDropMode::Above | TreeDropMode::Below => self.nodes[dst_id as usize].parent,
        };
        self.nodes[src_id as usize].parent = new_parent;
        match new_parent {
            Some(np) => {
                if mode == TreeDropMode::Inside {
                    self.nodes[np as usize].expanded = true;
                    self.nodes[np as usize].children.push(src_id);
                } else {
                    let ch = &mut self.nodes[np as usize].children;
                    let idx = ch.iter().position(|&c| c == dst_id).unwrap_or(ch.len());
                    let ins = if mode == TreeDropMode::Below {
                        idx + 1
                    } else {
                        idx
                    };
                    ch.insert(ins.min(ch.len()), src_id);
                }
            }
            None => {
                let idx = self
                    .roots
                    .iter()
                    .position(|&r| r == dst_id)
                    .unwrap_or(self.roots.len());
                let ins = if mode == TreeDropMode::Below {
                    idx + 1
                } else {
                    idx
                };
                self.roots.insert(ins.min(self.roots.len()), src_id);
            }
        }
        self.recompute_depths_rec(
            src_id,
            new_parent
                .map(|p| self.nodes[p as usize].depth + 1)
                .unwrap_or(0),
        );
        self.dirty_projection = true;
        true
    }

    fn recompute_depths_rec(&mut self, nid: TreeNodeId, depth: u16) {
        if let Some(n) = self.nodes.get_mut(nid as usize) {
            n.depth = depth;
            let children = n.children.clone();
            for cid in children {
                self.recompute_depths_rec(cid, depth.saturating_add(1));
            }
        }
    }

    pub fn select_by_semantic_id(&mut self, semantic_id: &str) {
        let found = self
            .nodes
            .iter()
            .find(|n| n.semantic_id == semantic_id)
            .map(|n| n.node_id);
        self.select_node(found);
    }

    /// Expands all collapsed ancestor nodes of `semantic_id` so the row becomes visible in the projection.
    /// Returns the matching `TreeNodeId` if found.
    pub fn expand_ancestors_of_semantic(&mut self, semantic_id: &str) -> Option<TreeNodeId> {
        let nid = self
            .nodes
            .iter()
            .find(|n| n.semantic_id == semantic_id)
            .map(|n| n.node_id)?;
        let mut cur = self.nodes.get(nid as usize).and_then(|n| n.parent);
        let mut changed = false;
        while let Some(pid) = cur {
            if let Some(pnode) = self.nodes.get_mut(pid as usize) {
                if !pnode.expanded {
                    pnode.expanded = true;
                    changed = true;
                }
                cur = pnode.parent;
            } else {
                break;
            }
        }
        if changed {
            self.dirty_projection = true;
        }
        Some(nid)
    }

    /// Ensures the visible projection is up to date and returns `(visible_row_index, node_id)` for `semantic_id`.
    pub fn visible_row_index_by_semantic(
        &mut self,
        semantic_id: &str,
    ) -> Option<(usize, TreeNodeId)> {
        self.ensure_projection();
        let nid = self
            .nodes
            .iter()
            .find(|n| n.semantic_id == semantic_id)
            .map(|n| n.node_id)?;
        let vis_idx = self.visible_rows.iter().position(|&id| id == nid)?;
        Some((vis_idx, nid))
    }

    pub fn snapshot_expanded_map(&self) -> std::collections::HashMap<String, bool> {
        let mut map = std::collections::HashMap::new();
        for n in &self.nodes {
            if !n.children.is_empty() {
                map.insert(n.semantic_id.clone(), n.expanded);
            }
        }
        map
    }

    pub fn clear_nodes(&mut self) {
        self.nodes.clear();
        self.roots.clear();
        self.visible_rows.clear();
        self.insertion_spine.clear();
        self.selected_node = None;
        self.selected_nodes.clear();
        self.selection_anchor = None;
        self.active_drop_target = None;
        self.dirty_projection = false;
    }

    pub fn active_sort(&self) -> Option<(usize, SortDirection)> {
        self.active_sort
    }

    pub fn search_filter(&self) -> &str {
        &self.search_filter
    }

    /// Appends a hierarchical node into the contiguous arena.
    /// Maintains incremental `visible_rows` directly in `O(1)` when inserted in pre-order without active sort/filter!
    pub fn add_node(
        &mut self,
        parent: Option<TreeNodeId>,
        semantic_id: impl Into<String>,
        expanded: bool,
        cells: Vec<TreeCellValue>,
    ) -> TreeNodeId {
        let nid = self.nodes.len() as TreeNodeId;
        let depth = match parent {
            Some(pid) => self
                .nodes
                .get(pid as usize)
                .map(|p| p.depth.saturating_add(1))
                .unwrap_or(0),
            None => 0,
        };
        self.nodes.push(TreeDataNode {
            node_id: nid,
            semantic_id: semantic_id.into(),
            parent,
            children: Vec::new(),
            depth,
            expanded,
            cells,
            meta: std::collections::BTreeMap::new(),
        });

        let can_fast_project =
            !self.dirty_projection && self.active_sort.is_none() && self.search_filter.is_empty();

        match parent {
            None => {
                self.roots.push(nid);
                if can_fast_project {
                    self.insertion_spine.clear();
                    self.insertion_spine.push(nid);
                    self.visible_rows.push(nid);
                } else {
                    self.dirty_projection = true;
                }
            }
            Some(pid) => {
                if let Some(pnode) = self.nodes.get_mut(pid as usize) {
                    pnode.children.push(nid);
                }
                if can_fast_project {
                    if let Some(pos) = self.insertion_spine.iter().position(|&s| s == pid) {
                        self.insertion_spine.truncate(pos + 1);
                        let all_ancestors_expanded = self
                            .insertion_spine
                            .iter()
                            .all(|&anc| self.nodes[anc as usize].expanded);
                        self.insertion_spine.push(nid);
                        if all_ancestors_expanded {
                            self.visible_rows.push(nid);
                        }
                    } else {
                        // Inserted under an earlier non-spine branch; if all ancestors are collapsed it doesn't change visible_rows!
                        if self.ancestors_all_expanded(pid) {
                            self.dirty_projection = true;
                        }
                    }
                } else {
                    self.dirty_projection = true;
                }
            }
        }
        nid
    }

    fn ancestors_all_expanded(&self, mut id: TreeNodeId) -> bool {
        loop {
            let Some(n) = self.nodes.get(id as usize) else {
                return false;
            };
            if !n.expanded {
                return false;
            }
            match n.parent {
                Some(pid) => id = pid,
                None => return true,
            }
        }
    }

    pub fn set_expanded(&mut self, node_id: TreeNodeId, expanded: bool) -> bool {
        let Some(n) = self.nodes.get_mut(node_id as usize) else {
            return false;
        };
        if n.expanded != expanded {
            n.expanded = expanded;
            self.dirty_projection = true;
            return true;
        }
        false
    }

    pub fn toggle_expand(&mut self, node_id: TreeNodeId) -> Option<bool> {
        let n = self.nodes.get_mut(node_id as usize)?;
        if n.children.is_empty() {
            return Some(n.expanded);
        }
        n.expanded = !n.expanded;
        let next = n.expanded;
        self.dirty_projection = true;
        Some(next)
    }

    pub fn sort_by_column(&mut self, col_index: usize, dir: SortDirection) {
        if col_index >= self.columns.len() || !self.columns[col_index].sortable {
            return;
        }
        self.active_sort = Some((col_index, dir));
        self.dirty_projection = true;
    }

    pub fn clear_sort(&mut self) {
        if self.active_sort.is_some() {
            self.active_sort = None;
            self.dirty_projection = true;
        }
    }

    pub fn cycle_sort_column(&mut self, col_index: usize) -> Option<SortDirection> {
        if col_index >= self.columns.len() || !self.columns[col_index].sortable {
            return None;
        }
        let next = match self.active_sort {
            Some((c, SortDirection::Ascending)) if c == col_index => {
                Some(SortDirection::Descending)
            }
            Some((c, SortDirection::Descending)) if c == col_index => None,
            _ => Some(SortDirection::Ascending),
        };
        self.active_sort = next.map(|d| (col_index, d));
        self.dirty_projection = true;
        next
    }

    pub fn set_search_filter(&mut self, query: &str) {
        let trimmed = query.trim().to_string();
        if self.search_filter != trimmed {
            self.search_filter = trimmed;
            self.dirty_projection = true;
        }
    }

    pub fn visible_row_count(&mut self) -> usize {
        self.ensure_projection();
        self.visible_rows.len()
    }

    /// Resolves exact `[x_offset, width]` for each column across `total_width` honoring `FixedPx` & `Proportional`.
    pub fn resolve_column_widths(&self, total_width: f32) -> Vec<(f32, f32)> {
        if self.columns.is_empty() {
            return Vec::new();
        }
        let avail = total_width.max(64.0);
        let mut fixed_sum = 0.0f32;
        let mut prop_sum = 0.0f32;
        for col in &self.columns {
            match col.width {
                TreeColumnWidth::FixedPx(px) => fixed_sum += px.max(col.min_px),
                TreeColumnWidth::Proportional(w) => prop_sum += w.max(0.05),
            }
        }
        let remaining = (avail - fixed_sum).max(0.0);
        let mut out = Vec::with_capacity(self.columns.len());
        let mut x = 0.0f32;
        for col in &self.columns {
            let w = match col.width {
                TreeColumnWidth::FixedPx(px) => px.max(col.min_px),
                TreeColumnWidth::Proportional(weight) => {
                    if prop_sum > 1e-5 {
                        (remaining * (weight.max(0.05) / prop_sum)).max(col.min_px)
                    } else {
                        col.min_px
                    }
                }
            };
            out.push((x, w));
            x += w;
        }
        out
    }

    fn ensure_projection(&mut self) {
        if !self.dirty_projection {
            return;
        }
        self.dirty_projection = false;
        self.visible_rows.clear();
        if self.nodes.is_empty() {
            return;
        }

        // Optional search filter mask: bottom-up propagation so matching descendants keep ancestors visible!
        let filter_keep: Option<Vec<bool>> = if !self.search_filter.is_empty() {
            let needle = self.search_filter.to_lowercase();
            let mut keep = vec![false; self.nodes.len()];
            for i in (0..self.nodes.len()).rev() {
                let node = &self.nodes[i];
                let direct_match = contains_ascii_or_unicode_lower(&node.semantic_id, &needle)
                    || node
                        .cells
                        .iter()
                        .any(|c| c.contains_case_insensitive(&needle));
                if direct_match || keep[i] {
                    keep[i] = true;
                    if let Some(pid) = node.parent {
                        if (pid as usize) < keep.len() {
                            keep[pid as usize] = true;
                        }
                    }
                }
            }
            Some(keep)
        } else {
            None
        };

        // Explicit stack iterative DFS (zero call-stack recursion limit!)
        let mut stack: Vec<TreeNodeId> = Vec::with_capacity(128);
        let mut root_buf = self.roots.clone();
        self.sort_sibling_slice(&mut root_buf);
        for &rid in root_buf.iter().rev() {
            if filter_keep
                .as_ref()
                .map(|k| k[rid as usize])
                .unwrap_or(true)
            {
                stack.push(rid);
            }
        }

        let force_expand_for_filter = filter_keep.is_some();
        let mut child_buf: Vec<TreeNodeId> = Vec::new();

        while let Some(nid) = stack.pop() {
            self.visible_rows.push(nid);
            let node = &self.nodes[nid as usize];
            if !node.children.is_empty() && (node.expanded || force_expand_for_filter) {
                child_buf.clear();
                for &cid in &node.children {
                    if filter_keep
                        .as_ref()
                        .map(|k| k[cid as usize])
                        .unwrap_or(true)
                    {
                        child_buf.push(cid);
                    }
                }
                if self.active_sort.is_some() {
                    self.sort_sibling_slice(&mut child_buf);
                }
                for &cid in child_buf.iter().rev() {
                    stack.push(cid);
                }
            }
        }
    }

    fn sort_sibling_slice(&self, ids: &mut [TreeNodeId]) {
        let Some((col_idx, dir)) = self.active_sort else {
            return;
        };
        ids.sort_by(|&a, &b| {
            let ca = self.nodes[a as usize].cells.get(col_idx);
            let cb = self.nodes[b as usize].cells.get(col_idx);
            let ord = match (ca, cb) {
                (Some(va), Some(vb)) => va.cmp_cell(vb),
                (Some(_), None) => Ordering::Greater,
                (None, Some(_)) => Ordering::Less,
                (None, None) => a.cmp(&b),
            };
            match dir {
                SortDirection::Ascending => ord,
                SortDirection::Descending => ord.reverse(),
            }
        });
    }

    /// Builds ONLY the `O(visible_rows)` viewport slice (`< 0.05 ms` even for 100,000+ nodes!).
    pub fn build_visible_window(
        &mut self,
        viewport_rect: [f32; 4],
        scroll_y: f32,
    ) -> VirtualTreeWindow {
        self.ensure_projection();
        let t0_ns = crate::monotonic_now_ns();

        let [vx, vy, vw, vh] = viewport_rect;
        let hh = self.header_height.max(0.0);
        let rh = self.row_height.max(14.0);
        let body_y = vy + hh;
        let body_h = (vh - hh).max(rh);

        let total_vis = self.visible_rows.len();
        let total_content_h = total_vis as f32 * rh;
        let has_vscroll = total_content_h > body_h + 1.0;
        // Reserve explicit right gutter whenever the vertical scrollbar is active so trailing
        // action columns (e.g. Outliner visibility eye icon) never collide visually or in hit-test.
        let content_w = if has_vscroll {
            (vw - 14.0).max(64.0)
        } else {
            vw
        };

        let col_spans = self.resolve_column_widths(content_w);
        let headers: Vec<VisibleTreeColumnHeader> = self
            .columns
            .iter()
            .enumerate()
            .map(|(ci, c)| {
                let (cx, cw) = col_spans[ci];
                let sort_dir = self
                    .active_sort
                    .and_then(|(sc, sd)| if sc == ci { Some(sd) } else { None });
                VisibleTreeColumnHeader {
                    col_index: ci,
                    id: c.id.clone(),
                    title: c.title.clone(),
                    rect: [vx + cx, vy, cw, hh],
                    sort_direction: sort_dir,
                }
            })
            .collect();

        let max_scroll = (total_content_h - body_h).max(0.0);
        let clamped_scroll = scroll_y.clamp(0.0, max_scroll);
        let sub_offset_y = -(clamped_scroll % rh);

        let first_idx = ((clamped_scroll / rh).floor() as usize).min(total_vis);
        let window_cap = ((body_h / rh).ceil() as usize + 2).min(96);
        let end_idx = (first_idx + window_cap).min(total_vis);

        let mut rows = Vec::with_capacity(end_idx.saturating_sub(first_idx));
        for (slot_i, vis_i) in (first_idx..end_idx).enumerate() {
            let nid = self.visible_rows[vis_i];
            let node = &self.nodes[nid as usize];
            let ry = body_y + sub_offset_y + slot_i as f32 * rh;
            let indent = node.depth as f32 * self.indent_per_depth_px;
            let has_children = !node.children.is_empty();
            let arrow_rect = if has_children {
                Some([vx + indent + 2.0, ry + 3.0, 16.0, rh - 6.0])
            } else {
                None
            };

            let mut cells = Vec::with_capacity(self.columns.len());
            for (ci, &(cx, cw)) in col_spans.iter().enumerate() {
                let raw_txt = node
                    .cells
                    .get(ci)
                    .map(TreeCellValue::display_text)
                    .unwrap_or_default();
                let is_vis_col = self
                    .columns
                    .get(ci)
                    .is_some_and(|c| c.id.eq_ignore_ascii_case("vis"))
                    || raw_txt.starts_with("@vis:");
                let (cell_x, cell_w, txt) = if ci == 0 {
                    let glyph = if has_children {
                        if node.expanded { "▾ " } else { "▸ " }
                    } else {
                        "  "
                    };
                    let ix = (cx + indent).min(cx + cw - 8.0);
                    let iw = (cw - indent).max(8.0);
                    (vx + ix, iw, format!("{glyph}{raw_txt}"))
                } else if is_vis_col {
                    (vx + cx, cw.max(16.0), raw_txt)
                } else {
                    (vx + cx + 6.0, (cw - 8.0).max(8.0), raw_txt)
                };
                cells.push(VisibleTreeCell {
                    col_index: ci,
                    text: txt,
                    rect: [cell_x, ry, cell_w, rh],
                });
            }

            rows.push(VisibleTreeRow {
                visible_index: vis_i,
                node_id: nid,
                semantic_id: node.semantic_id.clone(),
                depth: node.depth,
                has_children,
                expanded: node.expanded,
                selected: self.is_selected(nid),
                row_rect: [vx, ry, content_w, rh],
                arrow_rect,
                indent_px: indent,
                cells,
            });
        }

        VirtualTreeWindow {
            total_nodes: self.nodes.len(),
            total_visible_rows: total_vis,
            first_visible_index: first_idx,
            instantiated_rows: rows.len(),
            scroll_y: clamped_scroll,
            total_content_height: total_content_h,
            headers,
            rows,
            build_time_us: crate::monotonic_now_ns().saturating_sub(t0_ns) / 1_000,
        }
    }
}

#[derive(Deserialize)]
struct TreeGridJsonDto {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    columns: Vec<TreeColumnDto>,
    #[serde(default)]
    row_height: Option<f32>,
    #[serde(default)]
    header_height: Option<f32>,
    #[serde(default)]
    indent_per_depth_px: Option<f32>,
    #[serde(default)]
    nodes: Vec<TreeNodeDto>,
}

#[derive(Deserialize)]
struct TreeColumnDto {
    id: String,
    title: String,
    #[serde(default)]
    width: Option<TreeColumnWidthDto>,
    #[serde(default)]
    min_px: Option<f32>,
    #[serde(default)]
    sortable: Option<bool>,
    #[serde(default)]
    align: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TreeColumnWidthDto {
    Native(TreeColumnWidth),
    Fields {
        #[serde(rename = "FixedPx", alias = "fixed_px")]
        fixed_px: Option<f32>,
        #[serde(rename = "Proportional", alias = "proportional")]
        proportional: Option<f32>,
    },
    TaggedKind {
        kind: String,
        value: f32,
    },
    Number(f32),
    Text(String),
}

impl TreeColumnWidthDto {
    fn into_width(self) -> TreeColumnWidth {
        match self {
            Self::Native(w) => w,
            Self::Fields {
                fixed_px,
                proportional,
            } => {
                if let Some(px) = fixed_px {
                    TreeColumnWidth::FixedPx(px.max(24.0))
                } else if let Some(w) = proportional {
                    TreeColumnWidth::Proportional(w.max(0.1))
                } else {
                    TreeColumnWidth::Proportional(1.0)
                }
            }
            Self::TaggedKind { kind, value } => {
                if kind.eq_ignore_ascii_case("fixedpx") || kind.eq_ignore_ascii_case("fixed") {
                    TreeColumnWidth::FixedPx(value.max(24.0))
                } else {
                    TreeColumnWidth::Proportional(value.max(0.1))
                }
            }
            Self::Number(px) => TreeColumnWidth::FixedPx(px.max(24.0)),
            Self::Text(raw) => {
                let s = raw.trim();
                let low = s.to_ascii_lowercase();
                if let Some(inner) = low
                    .strip_prefix("fixedpx(")
                    .and_then(|x| x.strip_suffix(')'))
                {
                    let px = inner.trim().parse::<f32>().unwrap_or(100.0);
                    TreeColumnWidth::FixedPx(px.max(24.0))
                } else if let Some(inner) = low
                    .strip_prefix("proportional(")
                    .and_then(|x| x.strip_suffix(')'))
                {
                    let w = inner.trim().parse::<f32>().unwrap_or(1.0);
                    TreeColumnWidth::Proportional(w.max(0.1))
                } else if let Some(px_s) = low.strip_suffix("px") {
                    let px = px_s.trim().parse::<f32>().unwrap_or(100.0);
                    TreeColumnWidth::FixedPx(px.max(24.0))
                } else if let Some(fr_s) = low.strip_suffix("fr") {
                    let w = fr_s.trim().parse::<f32>().unwrap_or(1.0);
                    TreeColumnWidth::Proportional(w.max(0.1))
                } else {
                    let w = low.parse::<f32>().unwrap_or(1.0);
                    TreeColumnWidth::Proportional(w.max(0.1))
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct TreeNodeDto {
    #[serde(default)]
    id: Option<serde_json::Value>,
    #[serde(default)]
    parent: Option<serde_json::Value>,
    #[serde(default)]
    semantic_id: Option<String>,
    #[serde(default)]
    expanded: Option<bool>,
    #[serde(default)]
    selected: Option<bool>,
    #[serde(default)]
    cells: Vec<serde_json::Value>,
    #[serde(default)]
    meta: Option<std::collections::BTreeMap<String, String>>,
}

fn json_value_to_tree_cell(v: serde_json::Value) -> TreeCellValue {
    if let Ok(native) = serde_json::from_value::<TreeCellValue>(v.clone()) {
        return native;
    }
    match v {
        serde_json::Value::String(s) => TreeCellValue::Text(s),
        serde_json::Value::Bool(b) => TreeCellValue::Bool(b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                TreeCellValue::Int(i)
            } else {
                TreeCellValue::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::Null => TreeCellValue::Text(String::new()),
        other => TreeCellValue::Text(other.to_string()),
    }
}
