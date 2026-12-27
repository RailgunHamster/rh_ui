//! `<ColorRamp>` — Multi-Stop Gradient Color Ramp Widget (`M11.02`).
//!
//! Features:
//! - Multi-stop gradient bar with alpha checkerboard + `Linear | Constant` interpolation
//! - Clickable & draggable stop diamonds (`pos` 0.0..1.0)
//! - Click track to add stop, right-click or `Delete` to remove stop
//! - Emits `ui.ramp.changed:<id>:<json>` & `ui.ramp.commit:<id>:<json>`.

use crate::editor_widgets::{push_aa_segment, push_solid_vector_quad};
use crate::rhmotion::UiVectorVertex;
use crate::widget_theme::{ColorRampTheme, GamepadNavAction};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RampInterpolation {
    #[default]
    Linear,
    Constant,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorRampStop {
    pub id: String,
    pub pos: f32,
    pub color: [f32; 4],
    #[serde(default)]
    pub selected: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ColorRampState {
    pub id: String,
    #[serde(default)]
    pub interpolation: RampInterpolation,
    #[serde(default)]
    pub stops: Vec<ColorRampStop>,
    #[serde(skip)]
    pub dragging_stop_id: Option<String>,
    #[serde(skip)]
    dirty_drag: bool,
    #[serde(skip)]
    next_stop_seq: u64,
}

impl ColorRampState {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            interpolation: RampInterpolation::Linear,
            stops: vec![
                ColorRampStop {
                    id: "s0".into(),
                    pos: 0.0,
                    color: [0.05, 0.08, 0.14, 1.0],
                    selected: true,
                },
                ColorRampStop {
                    id: "s1".into(),
                    pos: 1.0,
                    color: [0.0, 0.94, 1.0, 1.0],
                    selected: false,
                },
            ],
            dragging_stop_id: None,
            dirty_drag: false,
            next_stop_seq: 2,
        }
    }

    pub fn from_json_str(id: impl Into<String>, json_str: &str) -> Result<Self, String> {
        let mut st: Self = serde_json::from_str(json_str).map_err(|e| e.to_string())?;
        if st.id.is_empty() {
            st.id = id.into();
        }
        st.sort_stops();
        st.next_stop_seq = st.stops.len() as u64 + 1;
        Ok(st)
    }

    pub fn to_json_string(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }

    pub fn sort_stops(&mut self) {
        for s in &mut self.stops {
            s.pos = s.pos.clamp(0.0, 1.0);
        }
        self.stops.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    }

    pub fn eval_color(&self, pos: f32) -> [f32; 4] {
        if self.stops.is_empty() {
            return [1.0, 1.0, 1.0, 1.0];
        }
        let p = pos.clamp(0.0, 1.0);
        if p <= self.stops[0].pos {
            return self.stops[0].color;
        }
        let last = self.stops.len() - 1;
        if p >= self.stops[last].pos {
            return self.stops[last].color;
        }
        for i in 0..last {
            let a = &self.stops[i];
            let b = &self.stops[i + 1];
            if p >= a.pos && p <= b.pos {
                if self.interpolation == RampInterpolation::Constant {
                    return a.color;
                }
                let span = (b.pos - a.pos).max(1e-6);
                let t = ((p - a.pos) / span).clamp(0.0, 1.0);
                return [
                    a.color[0] + (b.color[0] - a.color[0]) * t,
                    a.color[1] + (b.color[1] - a.color[1]) * t,
                    a.color[2] + (b.color[2] - a.color[2]) * t,
                    a.color[3] + (b.color[3] - a.color[3]) * t,
                ];
            }
        }
        self.stops[last].color
    }

    pub fn bar_rect(&self, rect: [f32; 4]) -> [f32; 4] {
        let pad_x = 8.0f32;
        let bar_h = (rect[3] - 16.0).clamp(10.0, 28.0);
        [
            rect[0] + pad_x,
            rect[1] + 4.0,
            (rect[2] - pad_x * 2.0).max(16.0),
            bar_h,
        ]
    }

    pub fn add_stop(&mut self, pos: f32, color: Option<[f32; 4]>) -> String {
        let p = pos.clamp(0.0, 1.0);
        let c = color.unwrap_or_else(|| self.eval_color(p));
        for s in &mut self.stops {
            s.selected = false;
        }
        let sid = format!("stop_{}", self.next_stop_seq);
        self.next_stop_seq += 1;
        self.stops.push(ColorRampStop {
            id: sid.clone(),
            pos: p,
            color: c,
            selected: true,
        });
        self.sort_stops();
        sid
    }

    pub fn remove_stop(&mut self, stop_id: &str) -> bool {
        if self.stops.len() <= 1 {
            return false;
        }
        let before = self.stops.len();
        self.stops.retain(|s| s.id != stop_id);
        let removed = self.stops.len() < before;
        if removed && !self.stops.iter().any(|s| s.selected) {
            if let Some(first) = self.stops.first_mut() {
                first.selected = true;
            }
        }
        removed
    }

    pub fn delete_selected_stop(&mut self) -> Vec<String> {
        let Some(sel_id) = self.stops.iter().find(|s| s.selected).map(|s| s.id.clone()) else {
            return Vec::new();
        };
        if self.remove_stop(&sel_id) {
            vec![format!(
                "ui.ramp.changed:{}:{}",
                self.id,
                self.to_json_string()
            )]
        } else {
            Vec::new()
        }
    }

    pub fn set_selected_color(&mut self, color: [f32; 4]) -> Vec<String> {
        if let Some(s) = self.stops.iter_mut().find(|s| s.selected) {
            s.color = color;
            vec![format!(
                "ui.ramp.changed:{}:{}",
                self.id,
                self.to_json_string()
            )]
        } else {
            Vec::new()
        }
    }

    pub fn set_interpolation(&mut self, mode: RampInterpolation) -> Vec<String> {
        if self.interpolation != mode {
            self.interpolation = mode;
            vec![format!(
                "ui.ramp.changed:{}:{}",
                self.id,
                self.to_json_string()
            )]
        } else {
            Vec::new()
        }
    }

    pub fn pointer_down(
        &mut self,
        rect: [f32; 4],
        px: f32,
        py: f32,
        right_click: bool,
    ) -> Vec<String> {
        let mut events = Vec::new();
        self.dirty_drag = false;
        let bar = self.bar_rect(rect);
        let marker_y = bar[1] + bar[3] + 6.0;

        // 1. Hit-test stop diamonds
        let mut hit_id: Option<String> = None;
        for s in self.stops.iter().rev() {
            let sx = bar[0] + s.pos * bar[2];
            if (px - sx).abs() <= 8.0 && (py - marker_y).abs() <= 10.0 {
                hit_id = Some(s.id.clone());
                break;
            }
        }
        if let Some(sid) = hit_id {
            if right_click {
                if self.remove_stop(&sid) {
                    events.push(format!(
                        "ui.ramp.changed:{}:{}",
                        self.id,
                        self.to_json_string()
                    ));
                }
                return events;
            }
            for s in &mut self.stops {
                s.selected = s.id == sid;
            }
            self.dragging_stop_id = Some(sid.clone());
            events.push(format!("ui.ramp.select:{}:{}", self.id, sid));
            return events;
        }

        // 2. Click inside gradient bar or stop rail -> add stop at pos
        if !right_click
            && px >= bar[0]
            && px <= bar[0] + bar[2]
            && py >= bar[1] - 2.0
            && py <= marker_y + 10.0
        {
            let pos = ((px - bar[0]) / bar[2].max(1.0)).clamp(0.0, 1.0);
            let sid = self.add_stop(pos, None);
            self.dragging_stop_id = Some(sid.clone());
            self.dirty_drag = true;
            events.push(format!("ui.ramp.add_stop:{}:{}:{pos:.4}", self.id, sid));
            events.push(format!(
                "ui.ramp.changed:{}:{}",
                self.id,
                self.to_json_string()
            ));
        }
        events
    }

    pub fn pointer_move(&mut self, rect: [f32; 4], px: f32) -> Vec<String> {
        let Some(ref drag_id) = self.dragging_stop_id.clone() else {
            return Vec::new();
        };
        let bar = self.bar_rect(rect);
        let new_pos = ((px - bar[0]) / bar[2].max(1.0)).clamp(0.0, 1.0);
        if let Some(s) = self.stops.iter_mut().find(|s| s.id == *drag_id) {
            if (s.pos - new_pos).abs() > 1e-4 {
                s.pos = new_pos;
                self.sort_stops();
                self.dirty_drag = true;
                return vec![format!(
                    "ui.ramp.changed:{}:{}",
                    self.id,
                    self.to_json_string()
                )];
            }
        }
        Vec::new()
    }

    pub fn pointer_up(&mut self) -> Vec<String> {
        self.dragging_stop_id = None;
        if self.dirty_drag {
            self.dirty_drag = false;
            vec![format!(
                "ui.ramp.commit:{}:{}",
                self.id,
                self.to_json_string()
            )]
        } else {
            Vec::new()
        }
    }

    /// Gamepad navigation & stop-position nudging for `<ColorRamp>`.
    pub fn handle_gamepad_nav(&mut self, action: GamepadNavAction) -> Vec<String> {
        if self.stops.is_empty() {
            return Vec::new();
        }
        let mut events = Vec::new();
        match action {
            GamepadNavAction::PrevPage
            | GamepadNavAction::NextPage
            | GamepadNavAction::Up
            | GamepadNavAction::Down => {
                let cur_idx = self.stops.iter().position(|s| s.selected);
                let next_idx = match (cur_idx, action) {
                    (Some(i), GamepadNavAction::PrevPage | GamepadNavAction::Up) => {
                        if i == 0 {
                            self.stops.len() - 1
                        } else {
                            i - 1
                        }
                    }
                    (Some(i), GamepadNavAction::NextPage | GamepadNavAction::Down) => {
                        (i + 1) % self.stops.len()
                    }
                    _ => 0,
                };
                for (i, s) in self.stops.iter_mut().enumerate() {
                    s.selected = i == next_idx;
                }
                let sid = self.stops[next_idx].id.clone();
                events.push(format!("ui.ramp.select:{}:{}", self.id, sid));
            }
            GamepadNavAction::Left | GamepadNavAction::Right => {
                let sel_idx = match self.stops.iter().position(|s| s.selected) {
                    Some(i) => i,
                    None => {
                        self.stops[0].selected = true;
                        let sid = self.stops[0].id.clone();
                        events.push(format!("ui.ramp.select:{}:{}", self.id, sid));
                        return events;
                    }
                };
                let delta = if action == GamepadNavAction::Left {
                    -0.02
                } else {
                    0.02
                };
                let sel_id = self.stops[sel_idx].id.clone();
                let next_pos = (self.stops[sel_idx].pos + delta).clamp(0.0, 1.0);
                if (self.stops[sel_idx].pos - next_pos).abs() > 1e-5 {
                    self.stops[sel_idx].pos = next_pos;
                    self.sort_stops();
                    for s in &mut self.stops {
                        s.selected = s.id == sel_id;
                    }
                    events.push(format!(
                        "ui.ramp.changed:{}:{}",
                        self.id,
                        self.to_json_string()
                    ));
                }
            }
            GamepadNavAction::Confirm => {
                events.push(format!(
                    "ui.ramp.commit:{}:{}",
                    self.id,
                    self.to_json_string()
                ));
            }
            GamepadNavAction::Cancel | GamepadNavAction::ZoomIn | GamepadNavAction::ZoomOut => {}
        }
        events
    }

    pub fn build_vector_geometry(
        &self,
        rect: [f32; 4],
        dark_theme: bool,
        verts: &mut Vec<UiVectorVertex>,
    ) {
        self.build_vector_geometry_themed(rect, &ColorRampTheme::from_dark(dark_theme), verts);
    }

    pub fn build_vector_geometry_themed(
        &self,
        rect: [f32; 4],
        theme: &ColorRampTheme,
        verts: &mut Vec<UiVectorVertex>,
    ) {
        let bar = self.bar_rect(rect);
        let [bx, by, bw, bh] = bar;
        push_solid_vector_quad(verts, rect, theme.bg, 0.0);

        // 1. Alpha checkerboard behind gradient bar
        let cols = ((bw / 7.0).ceil() as usize).clamp(4, 64);
        let cw = bw / cols as f32;
        let ch = bh * 0.5;
        for r in 0..2 {
            for c in 0..cols {
                let col = if (r + c) % 2 == 0 {
                    [0.44, 0.47, 0.53, 1.0]
                } else {
                    [0.24, 0.26, 0.30, 1.0]
                };
                push_solid_vector_quad(
                    verts,
                    [bx + c as f32 * cw, by + r as f32 * ch, cw, ch],
                    col,
                    0.0,
                );
            }
        }

        // 2. Gradient bar segments
        let mk = |pos: [f32; 2], color: [f32; 4]| UiVectorVertex {
            pos,
            uv: [0.5, 0.5],
            color,
            edge_alpha: 1.0,
            emissive: 0.0,
            material_id: 0.0,
            _pad: 0.0,
        };
        if !self.stops.is_empty() {
            let first = &self.stops[0];
            if first.pos > 0.0 {
                push_solid_vector_quad(verts, [bx, by, first.pos * bw, bh], first.color, 0.0);
            }
            for i in 0..self.stops.len().saturating_sub(1) {
                let a = &self.stops[i];
                let b = &self.stops[i + 1];
                let x0 = bx + a.pos * bw;
                let x1 = bx + b.pos * bw;
                if x1 > x0 {
                    let c1 = if self.interpolation == RampInterpolation::Constant {
                        a.color
                    } else {
                        b.color
                    };
                    let tl = mk([x0, by], a.color);
                    let tr = mk([x1, by], c1);
                    let br = mk([x1, by + bh], c1);
                    let bl = mk([x0, by + bh], a.color);
                    verts.extend_from_slice(&[tl, tr, br, tl, br, bl]);
                }
            }
            let last = &self.stops[self.stops.len() - 1];
            if last.pos < 1.0 {
                let x0 = bx + last.pos * bw;
                push_solid_vector_quad(
                    verts,
                    [x0, by, (bx + bw - x0).max(0.0), bh],
                    last.color,
                    0.0,
                );
            }
        }

        // Bar border
        let border = theme.border;
        push_aa_segment(verts, [bx, by], [bx + bw, by], 0.5, 0.5, border, 0.0);
        push_aa_segment(
            verts,
            [bx + bw, by],
            [bx + bw, by + bh],
            0.5,
            0.5,
            border,
            0.0,
        );
        push_aa_segment(
            verts,
            [bx + bw, by + bh],
            [bx, by + bh],
            0.5,
            0.5,
            border,
            0.0,
        );
        push_aa_segment(verts, [bx, by + bh], [bx, by], 0.5, 0.5, border, 0.0);

        // 3. Stop diamond handles
        let my = by + bh + 6.0;
        for s in &self.stops {
            let sx = bx + s.pos * bw;
            let r = if s.selected { 6.0 } else { 4.8 };
            let fill = [s.color[0], s.color[1], s.color[2], 1.0];
            let top = mk([sx, my - r], fill);
            let right = mk([sx + r, my], fill);
            let bot = mk([sx, my + r], fill);
            let left = mk([sx - r, my], fill);
            verts.extend_from_slice(&[top, right, bot, top, bot, left]);

            let ring = if s.selected {
                theme.selected_stop
            } else {
                theme.stop_border
            };
            let rt = if s.selected { 1.0 } else { 0.6 };
            push_aa_segment(verts, [sx, my - r], [sx + r, my], rt, 0.6, ring, 0.0);
            push_aa_segment(verts, [sx + r, my], [sx, my + r], rt, 0.6, ring, 0.0);
            push_aa_segment(verts, [sx, my + r], [sx - r, my], rt, 0.6, ring, 0.0);
            push_aa_segment(verts, [sx - r, my], [sx, my - r], rt, 0.6, ring, 0.0);
        }
    }
}
