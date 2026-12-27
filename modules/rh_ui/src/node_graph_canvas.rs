//! `<NodeGraphCanvas>` — Universal Interactive Node-Graph Canvas (`Track U1`).
//!
//! Shared foundation for Shader Graph (`LookDev`), `AnimGraph`, and `DialogueGraph`:
//! - Pan (`Alt`/Middle/Right/empty drag) & Zoom (`0.25x..2.5x`) with grid/dot background
//! - Draggable node cards with typed input/output pin circles
//! - Smooth cubic Bézier wires rendered via procedural AA `UiVectorVertex` geometry
//! - Interactive pin-to-pin wire creation and wire click-to-delete, emitting `ui.graph.*` events.

use crate::editor_widgets::{push_aa_disc, push_aa_ring, push_aa_segment, push_solid_vector_quad};
use crate::rhmotion::UiVectorVertex;
use crate::widget_theme::{GamepadNavAction, NodeGraphTheme};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphPin {
    pub id: String,
    pub name: String,
    #[serde(default = "default_pin_kind")]
    pub kind: String,
    #[serde(default = "default_pin_color")]
    pub color: [f32; 4],
}

fn default_pin_kind() -> String {
    "float".into()
}

fn default_pin_color() -> [f32; 4] {
    [0.38, 0.72, 0.98, 1.0]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    #[serde(default = "default_node_pos")]
    pub pos: [f32; 2],
    #[serde(default = "default_node_size")]
    pub size: [f32; 2],
    #[serde(default = "default_header_color")]
    pub header_color: [f32; 4],
    #[serde(default)]
    pub inputs: Vec<GraphPin>,
    #[serde(default)]
    pub outputs: Vec<GraphPin>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub badge: Option<String>,
    #[serde(default)]
    pub meta: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub custom_content: bool,
}

impl Default for GraphNode {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            pos: default_node_pos(),
            size: default_node_size(),
            header_color: default_header_color(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            icon: None,
            subtitle: None,
            badge: None,
            meta: std::collections::BTreeMap::new(),
            custom_content: false,
        }
    }
}

fn default_node_pos() -> [f32; 2] {
    [80.0, 80.0]
}

fn default_node_size() -> [f32; 2] {
    [176.0, 96.0]
}

fn default_header_color() -> [f32; 4] {
    [0.20, 0.44, 0.80, 1.0]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphWire {
    pub id: String,
    pub from_node: String,
    pub from_pin: String,
    pub to_node: String,
    pub to_pin: String,
    #[serde(default = "default_pin_color")]
    pub color: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingGraphWire {
    pub from_node: String,
    pub from_pin: String,
    pub from_is_output: bool,
    pub anchor_screen: [f32; 2],
    pub cursor_screen: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommentBox {
    pub id: String,
    pub title: String,
    #[serde(default = "default_node_pos")]
    pub pos: [f32; 2],
    #[serde(default = "default_comment_size")]
    pub size: [f32; 2],
    #[serde(default = "default_comment_color")]
    pub color: [f32; 4],
}

fn default_comment_size() -> [f32; 2] {
    [320.0, 200.0]
}

fn default_comment_color() -> [f32; 4] {
    [0.24, 0.52, 0.88, 0.22]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphAlignKind {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
}

#[derive(Clone, Debug)]
pub enum GraphDragMode {
    None,
    PanCanvas,
    MoveNode {
        node_id: String,
    },
    ConnectPin(PendingGraphWire),
    MarqueeSelect {
        start_screen: [f32; 2],
        cur_screen: [f32; 2],
    },
    MoveComment {
        comment_id: String,
    },
    ResizeComment {
        comment_id: String,
    },
    DragMinimap,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NodeGraphState {
    pub id: String,
    #[serde(default)]
    pub pan: [f32; 2],
    #[serde(default = "default_zoom")]
    pub zoom: f32,
    #[serde(default)]
    pub nodes: Vec<GraphNode>,
    #[serde(default)]
    pub wires: Vec<GraphWire>,
    #[serde(default)]
    pub comments: Vec<CommentBox>,
    #[serde(default)]
    pub selected_node: Option<String>,
    #[serde(default)]
    pub selected_nodes: Vec<String>,
    #[serde(skip)]
    pub drag_mode: GraphDragMode,
    #[serde(skip)]
    next_wire_seq: u64,
}

impl Default for GraphDragMode {
    fn default() -> Self {
        Self::None
    }
}

fn default_zoom() -> f32 {
    1.0
}

impl NodeGraphState {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            pan: [0.0, 0.0],
            zoom: 1.0,
            nodes: Vec::new(),
            wires: Vec::new(),
            comments: Vec::new(),
            selected_node: None,
            selected_nodes: Vec::new(),
            drag_mode: GraphDragMode::None,
            next_wire_seq: 1,
        }
    }

    pub fn is_node_selected(&self, node_id: &str) -> bool {
        self.selected_node.as_deref() == Some(node_id)
            || self.selected_nodes.iter().any(|id| id == node_id)
    }

    pub fn align_selected_nodes(&mut self, kind: GraphAlignKind) -> Vec<String> {
        let sel_ids: Vec<String> = if !self.selected_nodes.is_empty() {
            self.selected_nodes.clone()
        } else if let Some(ref s) = self.selected_node {
            vec![s.clone()]
        } else {
            return Vec::new();
        };
        if sel_ids.len() < 2 {
            return Vec::new();
        }
        let targets: Vec<&GraphNode> = self
            .nodes
            .iter()
            .filter(|n| sel_ids.iter().any(|id| id == &n.id))
            .collect();
        if targets.len() < 2 {
            return Vec::new();
        }
        let anchor = match kind {
            GraphAlignKind::Left => targets
                .iter()
                .map(|n| n.pos[0])
                .fold(f32::INFINITY, f32::min),
            GraphAlignKind::Right => targets
                .iter()
                .map(|n| n.pos[0] + n.size[0].max(140.0))
                .fold(f32::NEG_INFINITY, f32::max),
            GraphAlignKind::CenterX => {
                let sum: f32 = targets
                    .iter()
                    .map(|n| n.pos[0] + n.size[0].max(140.0) * 0.5)
                    .sum();
                sum / targets.len() as f32
            }
            GraphAlignKind::Top => targets
                .iter()
                .map(|n| n.pos[1])
                .fold(f32::INFINITY, f32::min),
            GraphAlignKind::Bottom => targets
                .iter()
                .map(|n| n.pos[1] + n.size[1].max(96.0))
                .fold(f32::NEG_INFINITY, f32::max),
            GraphAlignKind::CenterY => {
                let sum: f32 = targets
                    .iter()
                    .map(|n| n.pos[1] + n.size[1].max(96.0) * 0.5)
                    .sum();
                sum / targets.len() as f32
            }
        };
        for n in &mut self.nodes {
            if !sel_ids.iter().any(|id| id == &n.id) {
                continue;
            }
            let w = n.size[0].max(140.0);
            let h = n.size[1].max(96.0);
            match kind {
                GraphAlignKind::Left => n.pos[0] = anchor,
                GraphAlignKind::Right => n.pos[0] = anchor - w,
                GraphAlignKind::CenterX => n.pos[0] = anchor - w * 0.5,
                GraphAlignKind::Top => n.pos[1] = anchor,
                GraphAlignKind::Bottom => n.pos[1] = anchor - h,
                GraphAlignKind::CenterY => n.pos[1] = anchor - h * 0.5,
            }
        }
        vec![format!("ui.graph.align:{}:{kind:?}", self.id)]
    }

    pub fn distribute_selected_nodes(&mut self, horizontal: bool) -> Vec<String> {
        let sel_ids: Vec<String> = if !self.selected_nodes.is_empty() {
            self.selected_nodes.clone()
        } else {
            return Vec::new();
        };
        let mut idxs: Vec<usize> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| sel_ids.iter().any(|id| id == &n.id))
            .map(|(i, _)| i)
            .collect();
        if idxs.len() < 3 {
            return Vec::new();
        }
        let axis = if horizontal { 0 } else { 1 };
        idxs.sort_by(|&a, &b| self.nodes[a].pos[axis].total_cmp(&self.nodes[b].pos[axis]));
        let first = self.nodes[idxs[0]].pos[axis];
        let last = self.nodes[*idxs.last().unwrap()].pos[axis];
        let step = (last - first) / (idxs.len() - 1) as f32;
        for (k, &ni) in idxs.iter().enumerate() {
            self.nodes[ni].pos[axis] = first + step * k as f32;
        }
        vec![format!(
            "ui.graph.distribute:{}:{}",
            self.id,
            if horizontal { "x" } else { "y" }
        )]
    }

    pub fn minimap_rect(&self, rect: [f32; 4]) -> [f32; 4] {
        let mw = 140.0f32.min((rect[2] * 0.28).max(64.0));
        let mh = 90.0f32.min((rect[3] * 0.28).max(48.0));
        [
            rect[0] + rect[2] - mw - 10.0,
            rect[1] + rect[3] - mh - 10.0,
            mw,
            mh,
        ]
    }

    fn world_bounds(&self) -> [f32; 4] {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for n in &self.nodes {
            min_x = min_x.min(n.pos[0]);
            min_y = min_y.min(n.pos[1]);
            max_x = max_x.max(n.pos[0] + n.size[0].max(140.0));
            max_y = max_y.max(n.pos[1] + n.size[1].max(96.0));
        }
        for c in &self.comments {
            min_x = min_x.min(c.pos[0]);
            min_y = min_y.min(c.pos[1]);
            max_x = max_x.max(c.pos[0] + c.size[0]);
            max_y = max_y.max(c.pos[1] + c.size[1]);
        }
        if !min_x.is_finite() {
            return [-200.0, -200.0, 800.0, 600.0];
        }
        let pad = 120.0;
        [
            min_x - pad,
            min_y - pad,
            (max_x - min_x + pad * 2.0).max(400.0),
            (max_y - min_y + pad * 2.0).max(300.0),
        ]
    }

    pub fn comment_screen_rect(&self, rect: [f32; 4], c: &CommentBox) -> [f32; 4] {
        let tl = self.world_to_screen(rect, c.pos);
        [
            tl[0],
            tl[1],
            c.size[0].max(120.0) * self.zoom,
            c.size[1].max(80.0) * self.zoom,
        ]
    }

    pub fn from_json_str(id: impl Into<String>, json_str: &str) -> Result<Self, String> {
        let mut g: Self = serde_json::from_str(json_str).map_err(|e| e.to_string())?;
        if g.id.is_empty() {
            g.id = id.into();
        }
        g.zoom = g.zoom.clamp(0.25, 2.5);
        g.next_wire_seq = g.wires.len() as u64 + 1;
        Ok(g)
    }

    pub fn add_node(&mut self, node: GraphNode) {
        self.nodes.push(node);
    }

    pub fn add_wire(
        &mut self,
        from_node: impl Into<String>,
        from_pin: impl Into<String>,
        to_node: impl Into<String>,
        to_pin: impl Into<String>,
        color: [f32; 4],
    ) -> String {
        let wid = format!("wire_{}", self.next_wire_seq);
        self.next_wire_seq += 1;
        self.wires.push(GraphWire {
            id: wid.clone(),
            from_node: from_node.into(),
            from_pin: from_pin.into(),
            to_node: to_node.into(),
            to_pin: to_pin.into(),
            color,
        });
        wid
    }

    pub fn world_to_screen(&self, rect: [f32; 4], world: [f32; 2]) -> [f32; 2] {
        [
            rect[0] + self.pan[0] + world[0] * self.zoom,
            rect[1] + self.pan[1] + world[1] * self.zoom,
        ]
    }

    pub fn screen_to_world(&self, rect: [f32; 4], screen: [f32; 2]) -> [f32; 2] {
        let z = self.zoom.max(0.25);
        [
            (screen[0] - rect[0] - self.pan[0]) / z,
            (screen[1] - rect[1] - self.pan[1]) / z,
        ]
    }

    pub fn node_screen_rect(&self, rect: [f32; 4], node: &GraphNode) -> [f32; 4] {
        let tl = self.world_to_screen(rect, node.pos);
        let row_cnt = node.inputs.len().max(node.outputs.len()).max(1);
        let min_h = 34.0 + row_cnt as f32 * 22.0 + 10.0;
        let w = node.size[0].max(140.0) * self.zoom;
        let h = node.size[1].max(min_h) * self.zoom;
        [tl[0], tl[1], w, h]
    }

    pub fn pin_screen_pos(
        &self,
        rect: [f32; 4],
        node: &GraphNode,
        pin_id: &str,
        is_output: bool,
    ) -> Option<([f32; 2], [f32; 4])> {
        let nr = self.node_screen_rect(rect, node);
        let pins = if is_output {
            &node.outputs
        } else {
            &node.inputs
        };
        let idx = pins.iter().position(|p| p.id == pin_id)?;
        let header_h = 26.0 * self.zoom;
        let row_h = 22.0 * self.zoom;
        let px = if is_output { nr[0] + nr[2] } else { nr[0] };
        let py = nr[1] + header_h + 12.0 * self.zoom + idx as f32 * row_h;
        Some(([px, py], pins[idx].color))
    }

    pub(crate) fn hit_pin(
        &self,
        rect: [f32; 4],
        screen: [f32; 2],
    ) -> Option<(String, String, bool, [f32; 2], [f32; 4])> {
        let hit_r = (11.0 * self.zoom).max(8.5);
        for node in self.nodes.iter().rev() {
            for pin in &node.outputs {
                if let Some((pos, col)) = self.pin_screen_pos(rect, node, &pin.id, true) {
                    let dx = screen[0] - pos[0];
                    let dy = screen[1] - pos[1];
                    if dx * dx + dy * dy <= hit_r * hit_r {
                        return Some((node.id.clone(), pin.id.clone(), true, pos, col));
                    }
                }
            }
            for pin in &node.inputs {
                if let Some((pos, col)) = self.pin_screen_pos(rect, node, &pin.id, false) {
                    let dx = screen[0] - pos[0];
                    let dy = screen[1] - pos[1];
                    if dx * dx + dy * dy <= hit_r * hit_r {
                        return Some((node.id.clone(), pin.id.clone(), false, pos, col));
                    }
                }
            }
        }
        None
    }

    pub(crate) fn hit_node(&self, rect: [f32; 4], screen: [f32; 2]) -> Option<String> {
        for node in self.nodes.iter().rev() {
            let nr = self.node_screen_rect(rect, node);
            if screen[0] >= nr[0]
                && screen[1] >= nr[1]
                && screen[0] <= nr[0] + nr[2]
                && screen[1] <= nr[1] + nr[3]
            {
                return Some(node.id.clone());
            }
        }
        None
    }

    pub(crate) fn hit_wire(&self, rect: [f32; 4], screen: [f32; 2]) -> Option<String> {
        let thresh_sq = 64.0f32; // 8px distance
        for wire in self.wires.iter().rev() {
            let Some(fn_node) = self.nodes.iter().find(|n| n.id == wire.from_node) else {
                continue;
            };
            let Some(tn_node) = self.nodes.iter().find(|n| n.id == wire.to_node) else {
                continue;
            };
            let Some((p0, _)) = self.pin_screen_pos(rect, fn_node, &wire.from_pin, true) else {
                continue;
            };
            let Some((p3, _)) = self.pin_screen_pos(rect, tn_node, &wire.to_pin, false) else {
                continue;
            };
            let (p1, p2) = cubic_wire_handles(p0, p3);
            let mut prev = p0;
            for i in 1..=20 {
                let t = i as f32 / 20.0;
                let cur = eval_cubic_bezier(p0, p1, p2, p3, t);
                if point_seg_dist_sq(screen, prev, cur) <= thresh_sq {
                    return Some(wire.id.clone());
                }
                prev = cur;
            }
        }
        None
    }

    /// Handles pointer press at screen `(px, py)`. Returns emitted `ui.graph.*` events.
    pub fn pointer_down(
        &mut self,
        rect: [f32; 4],
        px: f32,
        py: f32,
        alt_or_mid: bool,
    ) -> Vec<String> {
        self.pointer_down_ex(rect, px, py, alt_or_mid, false, false)
    }

    pub fn pointer_down_ex(
        &mut self,
        rect: [f32; 4],
        px: f32,
        py: f32,
        alt_or_mid: bool,
        right_click: bool,
        shift: bool,
    ) -> Vec<String> {
        let mut events = Vec::new();
        if alt_or_mid {
            self.drag_mode = GraphDragMode::PanCanvas;
            return events;
        }
        // Minimap click/drag
        let mm = self.minimap_rect(rect);
        if !right_click && px >= mm[0] && py >= mm[1] && px <= mm[0] + mm[2] && py <= mm[1] + mm[3]
        {
            self.drag_mode = GraphDragMode::DragMinimap;
            self.pan_to_minimap_point(rect, mm, px, py);
            events.push(format!(
                "ui.graph.pan:{}:{:.1}:{:.1}",
                self.id, self.pan[0], self.pan[1]
            ));
            return events;
        }
        if let Some((nid, pid, is_out, pos, col)) = self.hit_pin(rect, [px, py]) {
            self.drag_mode = GraphDragMode::ConnectPin(PendingGraphWire {
                from_node: nid,
                from_pin: pid,
                from_is_output: is_out,
                anchor_screen: pos,
                cursor_screen: [px, py],
                color: col,
            });
            return events;
        }
        if let Some(nid) = self.hit_node(rect, [px, py]) {
            if shift {
                if let Some(pos) = self.selected_nodes.iter().position(|id| id == &nid) {
                    self.selected_nodes.remove(pos);
                    self.selected_node = self.selected_nodes.last().cloned();
                } else {
                    self.selected_nodes.push(nid.clone());
                    self.selected_node = Some(nid.clone());
                }
            } else if !self.is_node_selected(&nid) {
                self.selected_node = Some(nid.clone());
                self.selected_nodes = vec![nid.clone()];
            } else {
                self.selected_node = Some(nid.clone());
            }
            self.drag_mode = GraphDragMode::MoveNode {
                node_id: nid.clone(),
            };
            events.push(format!("ui.graph.select:{}:{}", self.id, nid));
            return events;
        }
        if let Some(wid) = self.hit_wire(rect, [px, py]) {
            self.wires.retain(|w| w.id != wid);
            self.drag_mode = GraphDragMode::None;
            events.push(format!("ui.graph.disconnect:{}:{}", self.id, wid));
            return events;
        }
        // Comment box resize corner or header drag
        for c in self.comments.iter().rev() {
            let cr = self.comment_screen_rect(rect, c);
            if px >= cr[0] + cr[2] - 14.0
                && py >= cr[1] + cr[3] - 14.0
                && px <= cr[0] + cr[2]
                && py <= cr[1] + cr[3]
            {
                self.drag_mode = GraphDragMode::ResizeComment {
                    comment_id: c.id.clone(),
                };
                return events;
            }
            let hdr_h = (26.0 * self.zoom).max(18.0);
            if px >= cr[0] && py >= cr[1] && px <= cr[0] + cr[2] && py <= cr[1] + hdr_h {
                self.drag_mode = GraphDragMode::MoveComment {
                    comment_id: c.id.clone(),
                };
                return events;
            }
        }

        if right_click {
            let wpos = self.screen_to_world(rect, [px, py]);
            self.drag_mode = GraphDragMode::None;
            events.push(format!(
                "ui.graph.open_create_menu:{}:{:.1}:{:.1}:",
                self.id, wpos[0], wpos[1]
            ));
            return events;
        }

        if !shift {
            self.selected_node = None;
            self.selected_nodes.clear();
        }
        self.drag_mode = GraphDragMode::MarqueeSelect {
            start_screen: [px, py],
            cur_screen: [px, py],
        };
        events
    }

    fn pan_to_minimap_point(&mut self, rect: [f32; 4], mm: [f32; 4], px: f32, py: f32) {
        let wb = self.world_bounds();
        let fx = ((px - mm[0]) / mm[2].max(1.0)).clamp(0.0, 1.0);
        let fy = ((py - mm[1]) / mm[3].max(1.0)).clamp(0.0, 1.0);
        let target_wx = wb[0] + fx * wb[2];
        let target_wy = wb[1] + fy * wb[3];
        self.pan[0] = rect[2] * 0.5 - target_wx * self.zoom;
        self.pan[1] = rect[3] * 0.5 - target_wy * self.zoom;
    }

    /// Handles pointer drag delta `(dx, dy)` in screen DP. Returns emitted `ui.graph.*` events.
    pub fn pointer_move(
        &mut self,
        rect: [f32; 4],
        px: f32,
        py: f32,
        dx: f32,
        dy: f32,
    ) -> Vec<String> {
        let mut events = Vec::new();
        let z = self.zoom.max(0.25);
        match self.drag_mode.clone() {
            GraphDragMode::PanCanvas => {
                self.pan[0] += dx;
                self.pan[1] += dy;
                events.push(format!(
                    "ui.graph.pan:{}:{:.1}:{:.1}",
                    self.id, self.pan[0], self.pan[1]
                ));
            }
            GraphDragMode::DragMinimap => {
                let mm = self.minimap_rect(rect);
                self.pan_to_minimap_point(rect, mm, px, py);
                events.push(format!(
                    "ui.graph.pan:{}:{:.1}:{:.1}",
                    self.id, self.pan[0], self.pan[1]
                ));
            }
            GraphDragMode::MoveNode { node_id } => {
                let move_ids: Vec<String> = if self.selected_nodes.len() > 1
                    && self.selected_nodes.iter().any(|id| id == &node_id)
                {
                    self.selected_nodes.clone()
                } else {
                    vec![node_id]
                };
                for node in &mut self.nodes {
                    if move_ids.iter().any(|id| id == &node.id) {
                        node.pos[0] += dx / z;
                        node.pos[1] += dy / z;
                        events.push(format!(
                            "ui.graph.node_move:{}:{}:{:.1}:{:.1}",
                            self.id, node.id, node.pos[0], node.pos[1]
                        ));
                    }
                }
            }
            GraphDragMode::MoveComment { comment_id } => {
                if let Some(c) = self.comments.iter_mut().find(|c| c.id == comment_id) {
                    c.pos[0] += dx / z;
                    c.pos[1] += dy / z;
                    events.push(format!(
                        "ui.graph.comment_move:{}:{}:{:.1}:{:.1}",
                        self.id, c.id, c.pos[0], c.pos[1]
                    ));
                }
            }
            GraphDragMode::ResizeComment { comment_id } => {
                if let Some(c) = self.comments.iter_mut().find(|c| c.id == comment_id) {
                    c.size[0] = (c.size[0] + dx / z).max(120.0);
                    c.size[1] = (c.size[1] + dy / z).max(80.0);
                }
            }
            GraphDragMode::MarqueeSelect { start_screen, .. } => {
                self.drag_mode = GraphDragMode::MarqueeSelect {
                    start_screen,
                    cur_screen: [px, py],
                };
                let x0 = start_screen[0].min(px);
                let x1 = start_screen[0].max(px);
                let y0 = start_screen[1].min(py);
                let y1 = start_screen[1].max(py);
                let mut picked = Vec::new();
                for node in &self.nodes {
                    let nr = self.node_screen_rect(rect, node);
                    if nr[0] + nr[2] >= x0 && nr[0] <= x1 && nr[1] + nr[3] >= y0 && nr[1] <= y1 {
                        picked.push(node.id.clone());
                    }
                }
                self.selected_nodes = picked;
                self.selected_node = self.selected_nodes.last().cloned();
            }
            GraphDragMode::ConnectPin(mut pending) => {
                pending.cursor_screen = [px, py];
                self.drag_mode = GraphDragMode::ConnectPin(pending);
            }
            GraphDragMode::None => {}
        }
        events
    }

    /// Finalizes active drag/connection at `(px, py)`. Returns emitted `ui.graph.*` events.
    pub fn pointer_up(&mut self, rect: [f32; 4], px: f32, py: f32) -> Vec<String> {
        let mut events = Vec::new();
        let mode = std::mem::replace(&mut self.drag_mode, GraphDragMode::None);
        if let GraphDragMode::ConnectPin(pending) = mode {
            if let Some((target_node, target_pin, target_is_out, _, target_col)) =
                self.hit_pin(rect, [px, py])
            {
                if target_node != pending.from_node && target_is_out != pending.from_is_output {
                    let (fn_id, fp_id, tn_id, tp_id, col) = if pending.from_is_output {
                        (
                            pending.from_node,
                            pending.from_pin,
                            target_node,
                            target_pin,
                            pending.color,
                        )
                    } else {
                        (
                            target_node,
                            target_pin,
                            pending.from_node,
                            pending.from_pin,
                            target_col,
                        )
                    };
                    let already = self.wires.iter().any(|w| {
                        w.from_node == fn_id
                            && w.from_pin == fp_id
                            && w.to_node == tn_id
                            && w.to_pin == tp_id
                    });
                    if !already {
                        // One wire per input pin (replace existing input connection cleanly)
                        self.wires
                            .retain(|w| !(w.to_node == tn_id && w.to_pin == tp_id));
                        self.add_wire(
                            fn_id.clone(),
                            fp_id.clone(),
                            tn_id.clone(),
                            tp_id.clone(),
                            col,
                        );
                        events.push(format!(
                            "ui.graph.connect:{}:{}:{}:{}:{}",
                            self.id, fn_id, fp_id, tn_id, tp_id
                        ));
                    }
                }
            } else if self.hit_node(rect, [px, py]).is_none() {
                // Wire-drop on empty canvas -> open node creation menu with source port!
                let wpos = self.screen_to_world(rect, [px, py]);
                events.push(format!(
                    "ui.graph.open_create_menu:{}:{:.1}:{:.1}:{}.{}",
                    self.id, wpos[0], wpos[1], pending.from_node, pending.from_pin
                ));
            }
        }
        events
    }

    /// Zooms smoothly around cursor `(px, py)` and emits `ui.graph.zoom`.
    pub fn wheel_zoom(&mut self, rect: [f32; 4], px: f32, py: f32, wheel_y: f32) -> String {
        let before = self.screen_to_world(rect, [px, py]);
        let factor = if wheel_y > 0.0 { 1.12 } else { 1.0 / 1.12 };
        self.zoom = (self.zoom * factor).clamp(0.25, 2.5);
        self.pan[0] = px - rect[0] - before[0] * self.zoom;
        self.pan[1] = py - rect[1] - before[1] * self.zoom;
        format!("ui.graph.zoom:{}:{:.3}", self.id, self.zoom)
    }

    /// Pinch-to-zoom around `(cx, cy)` by `scale_factor`, emitting `ui.graph.zoom`.
    pub fn handle_pinch_zoom(
        &mut self,
        rect: [f32; 4],
        cx: f32,
        cy: f32,
        scale_factor: f32,
    ) -> String {
        let before = self.screen_to_world(rect, [cx, cy]);
        let factor = if scale_factor.is_finite() && scale_factor > 0.01 {
            scale_factor
        } else {
            1.0
        };
        self.zoom = (self.zoom * factor).clamp(0.25, 2.5);
        self.pan[0] = cx - rect[0] - before[0] * self.zoom;
        self.pan[1] = cy - rect[1] - before[1] * self.zoom;
        format!("ui.graph.zoom:{}:{:.3}", self.id, self.zoom)
    }

    /// Touch/inertia pan delta `(dx, dy)` in DP, emitting `ui.graph.pan`.
    pub fn handle_touch_pan(&mut self, dx: f32, dy: f32) -> String {
        self.pan[0] += dx;
        self.pan[1] += dy;
        format!(
            "ui.graph.pan:{}:{:.1}:{:.1}",
            self.id, self.pan[0], self.pan[1]
        )
    }

    /// Gamepad D-pad / face-button / shoulder navigation for the node graph.
    pub fn handle_gamepad_nav(&mut self, rect: [f32; 4], action: GamepadNavAction) -> Vec<String> {
        let mut events = Vec::new();
        match action {
            GamepadNavAction::Up
            | GamepadNavAction::Down
            | GamepadNavAction::Left
            | GamepadNavAction::Right => {
                if self.nodes.is_empty() {
                    let step = 48.0;
                    match action {
                        GamepadNavAction::Up => self.pan[1] += step,
                        GamepadNavAction::Down => self.pan[1] -= step,
                        GamepadNavAction::Left => self.pan[0] += step,
                        GamepadNavAction::Right => self.pan[0] -= step,
                        _ => {}
                    }
                    events.push(format!(
                        "ui.graph.pan:{}:{:.1}:{:.1}",
                        self.id, self.pan[0], self.pan[1]
                    ));
                    return events;
                }
                let next_id = if let Some(cur_id) = self.selected_node.as_deref() {
                    if let Some(cur) = self.nodes.iter().find(|n| n.id == cur_id) {
                        let cx = cur.pos[0] + cur.size[0].max(140.0) * 0.5;
                        let cy = cur.pos[1] + cur.size[1].max(96.0) * 0.5;
                        let (dir_x, dir_y) = match action {
                            GamepadNavAction::Up => (0.0f32, -1.0f32),
                            GamepadNavAction::Down => (0.0, 1.0),
                            GamepadNavAction::Left => (-1.0, 0.0),
                            GamepadNavAction::Right => (1.0, 0.0),
                            _ => (0.0, 0.0),
                        };
                        let mut best: Option<(f32, &str)> = None;
                        for cand in &self.nodes {
                            if cand.id == cur_id {
                                continue;
                            }
                            let nx = cand.pos[0] + cand.size[0].max(140.0) * 0.5;
                            let ny = cand.pos[1] + cand.size[1].max(96.0) * 0.5;
                            let vx = nx - cx;
                            let vy = ny - cy;
                            let along = vx * dir_x + vy * dir_y;
                            if along <= 4.0 {
                                continue;
                            }
                            let perp = (vx * dir_y - vy * dir_x).abs();
                            let score = along + perp * 2.25;
                            if best.map(|(bs, _)| score < bs).unwrap_or(true) {
                                best = Some((score, cand.id.as_str()));
                            }
                        }
                        best.map(|(_, id)| id.to_string())
                    } else {
                        self.nodes.first().map(|n| n.id.clone())
                    }
                } else {
                    self.nodes.first().map(|n| n.id.clone())
                };
                if let Some(nid) = next_id {
                    self.selected_node = Some(nid.clone());
                    self.selected_nodes = vec![nid.clone()];
                    events.push(format!("ui.graph.select:{}:{}", self.id, nid));
                }
            }
            GamepadNavAction::PrevPage | GamepadNavAction::NextPage => {
                if !self.nodes.is_empty() {
                    let cur_idx = self
                        .selected_node
                        .as_deref()
                        .and_then(|id| self.nodes.iter().position(|n| n.id == id));
                    let next_idx = match (cur_idx, action) {
                        (Some(i), GamepadNavAction::NextPage) => (i + 1) % self.nodes.len(),
                        (Some(i), GamepadNavAction::PrevPage) => {
                            if i == 0 {
                                self.nodes.len() - 1
                            } else {
                                i - 1
                            }
                        }
                        _ => 0,
                    };
                    let nid = self.nodes[next_idx].id.clone();
                    self.selected_node = Some(nid.clone());
                    self.selected_nodes = vec![nid.clone()];
                    events.push(format!("ui.graph.select:{}:{}", self.id, nid));
                }
            }
            GamepadNavAction::Confirm => {
                if let Some(ref nid) = self.selected_node {
                    events.push(format!("ui.graph.activate:{}:{}", self.id, nid));
                } else if let Some(first) = self.nodes.first() {
                    let nid = first.id.clone();
                    self.selected_node = Some(nid.clone());
                    self.selected_nodes = vec![nid.clone()];
                    events.push(format!("ui.graph.activate:{}:{}", self.id, nid));
                }
            }
            GamepadNavAction::Cancel => {
                if self.selected_node.is_some() || !self.selected_nodes.is_empty() {
                    self.selected_node = None;
                    self.selected_nodes.clear();
                    events.push(format!("ui.graph.select:{}:", self.id));
                }
            }
            GamepadNavAction::ZoomIn => {
                let cx = rect[0] + rect[2] * 0.5;
                let cy = rect[1] + rect[3] * 0.5;
                events.push(self.handle_pinch_zoom(rect, cx, cy, 1.15));
            }
            GamepadNavAction::ZoomOut => {
                let cx = rect[0] + rect[2] * 0.5;
                let cy = rect[1] + rect[3] * 0.5;
                events.push(self.handle_pinch_zoom(rect, cx, cy, 1.0 / 1.15));
            }
        }
        events
    }

    /// Emits procedural grid lines, comment boxes, cubic Bézier wires, node card geometry, marquee & minimap into `verts`.
    /// Returns text labels `(text, x, y, max_w, color, bold)` to render via MSDF text!
    pub fn build_vector_geometry(
        &self,
        rect: [f32; 4],
        dark_theme: bool,
        verts: &mut Vec<UiVectorVertex>,
    ) -> Vec<(String, f32, f32, f32, [f32; 4], bool)> {
        self.build_vector_geometry_themed(rect, &NodeGraphTheme::from_dark(dark_theme), verts)
    }

    pub fn build_vector_geometry_themed(
        &self,
        rect: [f32; 4],
        theme: &NodeGraphTheme,
        verts: &mut Vec<UiVectorVertex>,
    ) -> Vec<(String, f32, f32, f32, [f32; 4], bool)> {
        self.build_vector_geometry_themed_with_options(rect, theme, false, verts)
    }

    pub fn build_vector_geometry_themed_with_options(
        &self,
        rect: [f32; 4],
        theme: &NodeGraphTheme,
        has_node_template: bool,
        verts: &mut Vec<UiVectorVertex>,
    ) -> Vec<(String, f32, f32, f32, [f32; 4], bool)> {
        let mut labels = Vec::new();
        let [rx, ry, rw, rh] = rect;

        // 1. Background canvas fill + dot/grid pattern
        push_solid_vector_quad(verts, rect, theme.bg, 0.0);

        let grid_step = (28.0 * self.zoom).max(12.0);
        let minor_col = theme.grid_minor;
        let off_x = self.pan[0].rem_euclid(grid_step);
        let off_y = self.pan[1].rem_euclid(grid_step);
        let mut gx = rx + off_x;
        while gx < rx + rw {
            push_aa_segment(verts, [gx, ry], [gx, ry + rh], 0.4, 0.4, minor_col, 0.0);
            gx += grid_step;
        }
        let mut gy = ry + off_y;
        while gy < ry + rh {
            push_aa_segment(verts, [rx, gy], [rx + rw, gy], 0.4, 0.4, minor_col, 0.0);
            gy += grid_step;
        }

        // 1b. Comment boxes behind wires & nodes
        for c in &self.comments {
            let cr = self.comment_screen_rect(rect, c);
            let fill = [
                c.color[0],
                c.color[1],
                c.color[2],
                c.color[3].clamp(0.08, 0.35),
            ];
            let hdr_col = [
                c.color[0],
                c.color[1],
                c.color[2],
                (c.color[3] + 0.35).clamp(0.4, 0.85),
            ];
            let hdr_h = (26.0 * self.zoom).max(18.0);
            push_solid_vector_quad(verts, cr, fill, 0.0);
            push_solid_vector_quad(verts, [cr[0], cr[1], cr[2], hdr_h], hdr_col, 0.0);
            // Resize handle corner
            push_solid_vector_quad(
                verts,
                [cr[0] + cr[2] - 10.0, cr[1] + cr[3] - 10.0, 8.0, 8.0],
                [1.0, 1.0, 1.0, 0.45],
                0.0,
            );
            labels.push((
                c.title.clone(),
                cr[0] + 8.0 * self.zoom,
                cr[1] + 4.0 * self.zoom,
                (cr[2] - 16.0).max(24.0),
                [0.95, 0.97, 1.0, 1.0],
                true,
            ));
        }

        // 2. Cubic Bézier wires
        for wire in &self.wires {
            let Some(fn_node) = self.nodes.iter().find(|n| n.id == wire.from_node) else {
                continue;
            };
            let Some(tn_node) = self.nodes.iter().find(|n| n.id == wire.to_node) else {
                continue;
            };
            let Some((p0, _)) = self.pin_screen_pos(rect, fn_node, &wire.from_pin, true) else {
                continue;
            };
            let Some((p3, _)) = self.pin_screen_pos(rect, tn_node, &wire.to_pin, false) else {
                continue;
            };
            push_cubic_bezier_wire(verts, p0, p3, 1.4 * self.zoom.sqrt(), wire.color, 0.35);
        }

        if let GraphDragMode::ConnectPin(ref pending) = self.drag_mode {
            let (p0, p3) = if pending.from_is_output {
                (pending.anchor_screen, pending.cursor_screen)
            } else {
                (pending.cursor_screen, pending.anchor_screen)
            };
            push_cubic_bezier_wire(verts, p0, p3, 1.6, [1.0, 0.92, 0.45, 0.96], 0.8);
        }

        // 3. Node cards & pins
        let card_bg = theme.card_bg;
        let border_col = theme.card_border;
        let sel_border = theme.selected_border;
        let txt_hi = theme.text_primary;
        let txt_dim = theme.text_dim;

        for node in &self.nodes {
            let nr = self.node_screen_rect(rect, node);
            let is_sel = self.is_node_selected(&node.id);
            let hdr_h = 26.0 * self.zoom;
            let use_custom = node.custom_content || has_node_template;

            // Shadow + card body (+ colored header bar unless `<NodeTemplate>` / `custom_content` owns interior)
            push_solid_vector_quad(
                verts,
                [nr[0] + 2.0, nr[1] + 4.0, nr[2], nr[3]],
                [0.0, 0.0, 0.0, 0.28],
                0.0,
            );
            push_solid_vector_quad(verts, nr, card_bg, 0.0);
            if !use_custom {
                push_solid_vector_quad(verts, [nr[0], nr[1], nr[2], hdr_h], node.header_color, 0.0);
            }

            let bcol = if is_sel { sel_border } else { border_col };
            let bt = if is_sel { 1.25 } else { 0.6 };
            let pts = [
                [nr[0], nr[1]],
                [nr[0] + nr[2], nr[1]],
                [nr[0] + nr[2], nr[1] + nr[3]],
                [nr[0], nr[1] + nr[3]],
            ];
            for i in 0..4 {
                push_aa_segment(verts, pts[i], pts[(i + 1) % 4], bt, 0.7, bcol, 0.0);
            }

            if !use_custom {
                labels.push((
                    node.title.clone(),
                    nr[0] + 8.0 * self.zoom,
                    nr[1] + 5.0 * self.zoom,
                    (nr[2] - 16.0 * self.zoom).max(24.0),
                    [1.0, 1.0, 1.0, 1.0],
                    true,
                ));
            }

            let pin_r = (4.6 * self.zoom).max(3.2);
            for pin in &node.inputs {
                if let Some((pos, col)) = self.pin_screen_pos(rect, node, &pin.id, false) {
                    push_aa_disc(verts, pos, pin_r, col, 0.25);
                    push_aa_ring(verts, pos, pin_r + 0.8, 0.9, txt_hi, 0.0);
                    labels.push((
                        pin.name.clone(),
                        pos[0] + pin_r + 5.0,
                        pos[1] - 7.0 * self.zoom,
                        (nr[2] * 0.45).max(20.0),
                        txt_dim,
                        false,
                    ));
                }
            }
            for pin in &node.outputs {
                if let Some((pos, col)) = self.pin_screen_pos(rect, node, &pin.id, true) {
                    push_aa_disc(verts, pos, pin_r, col, 0.25);
                    push_aa_ring(verts, pos, pin_r + 0.8, 0.9, txt_hi, 0.0);
                    let lbl_w = (nr[2] * 0.45).max(20.0);
                    labels.push((
                        pin.name.clone(),
                        pos[0] - pin_r - lbl_w * 0.65,
                        pos[1] - 7.0 * self.zoom,
                        lbl_w,
                        txt_dim,
                        false,
                    ));
                }
            }
        }

        // 4. Marquee multi-select rectangle
        if let GraphDragMode::MarqueeSelect {
            start_screen,
            cur_screen,
        } = self.drag_mode
        {
            let bx = start_screen[0].min(cur_screen[0]);
            let by = start_screen[1].min(cur_screen[1]);
            let bw = (start_screen[0] - cur_screen[0]).abs();
            let bh = (start_screen[1] - cur_screen[1]).abs();
            if bw > 2.0 && bh > 2.0 {
                push_solid_vector_quad(verts, [bx, by, bw, bh], [0.23, 0.51, 0.97, 0.15], 0.0);
                let mb = [0.32, 0.64, 1.0, 0.92];
                push_aa_segment(verts, [bx, by], [bx + bw, by], 0.8, 0.6, mb, 0.2);
                push_aa_segment(verts, [bx + bw, by], [bx + bw, by + bh], 0.8, 0.6, mb, 0.2);
                push_aa_segment(verts, [bx + bw, by + bh], [bx, by + bh], 0.8, 0.6, mb, 0.2);
                push_aa_segment(verts, [bx, by + bh], [bx, by], 0.8, 0.6, mb, 0.2);
            }
        }

        // 5. Bottom-right interactive minimap
        if rw >= 200.0 && rh >= 140.0 {
            let mm = self.minimap_rect(rect);
            let wb = self.world_bounds();
            push_solid_vector_quad(verts, mm, theme.minimap_bg, 0.0);
            let mb = theme.minimap_border;
            push_aa_segment(
                verts,
                [mm[0], mm[1]],
                [mm[0] + mm[2], mm[1]],
                0.6,
                0.4,
                mb,
                0.0,
            );
            push_aa_segment(
                verts,
                [mm[0] + mm[2], mm[1]],
                [mm[0] + mm[2], mm[1] + mm[3]],
                0.6,
                0.4,
                mb,
                0.0,
            );
            push_aa_segment(
                verts,
                [mm[0] + mm[2], mm[1] + mm[3]],
                [mm[0], mm[1] + mm[3]],
                0.6,
                0.4,
                mb,
                0.0,
            );
            push_aa_segment(
                verts,
                [mm[0], mm[1] + mm[3]],
                [mm[0], mm[1]],
                0.6,
                0.4,
                mb,
                0.0,
            );

            for n in &self.nodes {
                let nx = mm[0] + ((n.pos[0] - wb[0]) / wb[2]) * mm[2];
                let ny = mm[1] + ((n.pos[1] - wb[1]) / wb[3]) * mm[3];
                let nw = ((n.size[0].max(140.0) / wb[2]) * mm[2]).max(3.0);
                let nh = ((n.size[1].max(96.0) / wb[3]) * mm[3]).max(2.5);
                let col = if self.is_node_selected(&n.id) {
                    sel_border
                } else {
                    n.header_color
                };
                push_solid_vector_quad(verts, [nx, ny, nw, nh], col, 0.0);
            }
            // Viewport indicator box
            let v_tl = self.screen_to_world(rect, [rx, ry]);
            let v_br = self.screen_to_world(rect, [rx + rw, ry + rh]);
            let vx0 = (mm[0] + ((v_tl[0] - wb[0]) / wb[2]) * mm[2]).clamp(mm[0], mm[0] + mm[2]);
            let vy0 = (mm[1] + ((v_tl[1] - wb[1]) / wb[3]) * mm[3]).clamp(mm[1], mm[1] + mm[3]);
            let vx1 = (mm[0] + ((v_br[0] - wb[0]) / wb[2]) * mm[2]).clamp(mm[0], mm[0] + mm[2]);
            let vy1 = (mm[1] + ((v_br[1] - wb[1]) / wb[3]) * mm[3]).clamp(mm[1], mm[1] + mm[3]);
            if vx1 > vx0 + 2.0 && vy1 > vy0 + 2.0 {
                let vc = [0.95, 0.98, 1.0, 0.65];
                push_aa_segment(verts, [vx0, vy0], [vx1, vy0], 0.6, 0.4, vc, 0.0);
                push_aa_segment(verts, [vx1, vy0], [vx1, vy1], 0.6, 0.4, vc, 0.0);
                push_aa_segment(verts, [vx1, vy1], [vx0, vy1], 0.6, 0.4, vc, 0.0);
                push_aa_segment(verts, [vx0, vy1], [vx0, vy0], 0.6, 0.4, vc, 0.0);
            }
        }

        labels
    }
}

fn cubic_wire_handles(p0: [f32; 2], p3: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let dx = (p3[0] - p0[0]).abs().max(48.0) * 0.55;
    ([p0[0] + dx, p0[1]], [p3[0] - dx, p3[1]])
}

fn eval_cubic_bezier(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let u2 = u * u;
    let t2 = t * t;
    let b0 = u2 * u;
    let b1 = 3.0 * u2 * t;
    let b2 = 3.0 * u * t2;
    let b3 = t2 * t;
    [
        b0 * p0[0] + b1 * p1[0] + b2 * p2[0] + b3 * p3[0],
        b0 * p0[1] + b1 * p1[1] + b2 * p2[1] + b3 * p3[1],
    ]
}

fn push_cubic_bezier_wire(
    verts: &mut Vec<UiVectorVertex>,
    p0: [f32; 2],
    p3: [f32; 2],
    half_t: f32,
    col: [f32; 4],
    emissive: f32,
) {
    let (p1, p2) = cubic_wire_handles(p0, p3);
    let steps = 22usize;
    let mut prev = p0;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let cur = eval_cubic_bezier(p0, p1, p2, p3, t);
        push_aa_segment(verts, prev, cur, half_t, 1.05, col, emissive);
        prev = cur;
    }
}

fn point_seg_dist_sq(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let vx = b[0] - a[0];
    let vy = b[1] - a[1];
    let len_sq = vx * vx + vy * vy;
    if len_sq < 1e-6 {
        let dx = p[0] - a[0];
        let dy = p[1] - a[1];
        return dx * dx + dy * dy;
    }
    let t = (((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / len_sq).clamp(0.0, 1.0);
    let qx = a[0] + t * vx;
    let qy = a[1] + t * vy;
    let dx = p[0] - qx;
    let dy = p[1] - qy;
    dx * dx + dy * dy
}
