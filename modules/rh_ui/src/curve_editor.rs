//! `<CurveEditor>` — Full Cubic Bézier Animation & VFX Curve Editor (`M09.02`).
//!
//! Features:
//! - Multi-channel animation curves with `Auto | User | Linear | Constant | Broken` tangent modes
//! - Cubic Bézier evaluation (`eval_curve_at`) with clamped monotonic X control points
//! - Pan (`MMB` / `Alt+drag`), independent X/Y zoom (`zoom_x`, `zoom_y`), click-to-add keyframe, `Delete` keyframe
//! - Drag single/multi-selected keyframes, interactive left/right tangent handles, box marquee selection
//! - Grid lines + time/value axis labels + JSON commit event `ui.curve.changed:<id>:<json>`.

use crate::editor_widgets::{push_aa_disc, push_aa_ring, push_aa_segment, push_solid_vector_quad};
use crate::rhmotion::UiVectorVertex;
use crate::widget_theme::{CurveEditorTheme, GamepadNavAction};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TangentMode {
    #[default]
    Auto,
    User,
    Linear,
    Constant,
    Broken,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurveKeyframe {
    pub id: String,
    pub time_s: f32,
    pub value: f32,
    #[serde(default = "default_in_tangent")]
    pub in_tangent: [f32; 2],
    #[serde(default = "default_out_tangent")]
    pub out_tangent: [f32; 2],
    #[serde(default)]
    pub tangent_mode: TangentMode,
    #[serde(default)]
    pub selected: bool,
}

fn default_in_tangent() -> [f32; 2] {
    [-0.1, 0.0]
}

fn default_out_tangent() -> [f32; 2] {
    [0.1, 0.0]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimationCurveChannel {
    pub id: String,
    pub name: String,
    #[serde(default = "default_channel_color")]
    pub color: [f32; 4],
    #[serde(default)]
    pub keys: Vec<CurveKeyframe>,
    #[serde(default = "default_true")]
    pub visible: bool,
}

fn default_channel_color() -> [f32; 4] {
    [0.24, 0.72, 0.98, 1.0]
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum CurveDragMode {
    #[default]
    None,
    Pan,
    BoxSelect {
        start_screen: [f32; 2],
        cur_screen: [f32; 2],
    },
    MoveSelected,
    MoveInTangent {
        channel_id: String,
        key_id: String,
    },
    MoveOutTangent {
        channel_id: String,
        key_id: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CurveEditorState {
    pub id: String,
    #[serde(default = "default_view_start_t")]
    pub view_start_t: f32,
    #[serde(default = "default_view_min_v")]
    pub view_min_v: f32,
    #[serde(default = "default_zoom_x")]
    pub zoom_x: f32,
    #[serde(default = "default_zoom_y")]
    pub zoom_y: f32,
    #[serde(default)]
    pub channels: Vec<AnimationCurveChannel>,
    #[serde(skip)]
    pub drag_mode: CurveDragMode,
    #[serde(skip)]
    dirty_since_down: bool,
    #[serde(skip)]
    next_key_seq: u64,
}

fn default_view_start_t() -> f32 {
    -0.05
}

fn default_view_min_v() -> f32 {
    -0.15
}

fn default_zoom_x() -> f32 {
    180.0
}

fn default_zoom_y() -> f32 {
    140.0
}

impl CurveEditorState {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            view_start_t: -0.05,
            view_min_v: -0.15,
            zoom_x: 180.0,
            zoom_y: 140.0,
            channels: Vec::new(),
            drag_mode: CurveDragMode::None,
            dirty_since_down: false,
            next_key_seq: 1,
        }
    }

    pub fn with_default_channel(id: impl Into<String>) -> Self {
        let mut st = Self::new(id);
        st.channels.push(AnimationCurveChannel {
            id: "value".into(),
            name: "Value".into(),
            color: default_channel_color(),
            visible: true,
            keys: vec![
                CurveKeyframe {
                    id: "k0".into(),
                    time_s: 0.0,
                    value: 0.0,
                    in_tangent: [-0.15, 0.0],
                    out_tangent: [0.25, 0.15],
                    tangent_mode: TangentMode::Auto,
                    selected: false,
                },
                CurveKeyframe {
                    id: "k1".into(),
                    time_s: 1.0,
                    value: 1.0,
                    in_tangent: [-0.25, -0.15],
                    out_tangent: [0.15, 0.0],
                    tangent_mode: TangentMode::Auto,
                    selected: false,
                },
            ],
        });
        st.compute_auto_tangents();
        st
    }

    pub fn from_json_str(id: impl Into<String>, json_str: &str) -> Result<Self, String> {
        let mut st: Self = serde_json::from_str(json_str).map_err(|e| e.to_string())?;
        if st.id.is_empty() {
            st.id = id.into();
        }
        st.zoom_x = st.zoom_x.clamp(20.0, 2000.0);
        st.zoom_y = st.zoom_y.clamp(20.0, 2000.0);
        let key_cnt: usize = st.channels.iter().map(|c| c.keys.len()).sum();
        st.next_key_seq = key_cnt as u64 + 1;
        st.compute_auto_tangents();
        Ok(st)
    }

    pub fn to_json_string(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }

    pub fn time_to_x(&self, rect: [f32; 4], t: f32) -> f32 {
        rect[0] + 36.0 + (t - self.view_start_t) * self.zoom_x
    }

    pub fn val_to_y(&self, rect: [f32; 4], v: f32) -> f32 {
        rect[1] + rect[3] - 24.0 - (v - self.view_min_v) * self.zoom_y
    }

    pub fn x_to_time(&self, rect: [f32; 4], x: f32) -> f32 {
        self.view_start_t + (x - (rect[0] + 36.0)) / self.zoom_x.max(10.0)
    }

    pub fn y_to_val(&self, rect: [f32; 4], y: f32) -> f32 {
        self.view_min_v + (rect[1] + rect[3] - 24.0 - y) / self.zoom_y.max(10.0)
    }

    /// Recomputes `Auto` and `Linear` tangents cleanly across all channels.
    pub fn compute_auto_tangents(&mut self) {
        for ch in &mut self.channels {
            ch.keys.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
            let n = ch.keys.len();
            if n == 0 {
                continue;
            }
            for i in 0..n {
                let mode = ch.keys[i].tangent_mode;
                match mode {
                    TangentMode::Auto => {
                        let prev = if i > 0 {
                            Some((ch.keys[i - 1].time_s, ch.keys[i - 1].value))
                        } else {
                            None
                        };
                        let cur = (ch.keys[i].time_s, ch.keys[i].value);
                        let next = if i + 1 < n {
                            Some((ch.keys[i + 1].time_s, ch.keys[i + 1].value))
                        } else {
                            None
                        };
                        let slope = match (prev, next) {
                            (Some((t0, v0)), Some((t2, v2))) => {
                                // Flat at local extrema to avoid overshoot
                                if (cur.1 >= v0 && cur.1 >= v2) || (cur.1 <= v0 && cur.1 <= v2) {
                                    0.0
                                } else {
                                    let dt = (t2 - t0).max(1e-4);
                                    (v2 - v0) / dt
                                }
                            }
                            (Some((t0, v0)), None) => (cur.1 - v0) / (cur.0 - t0).max(1e-4) * 0.5,
                            (None, Some((t2, v2))) => (v2 - cur.1) / (t2 - cur.0).max(1e-4) * 0.5,
                            (None, None) => 0.0,
                        };
                        let dt_in = prev
                            .map(|(t0, _)| (cur.0 - t0).max(1e-4) / 3.0)
                            .unwrap_or(0.15);
                        let dt_out = next
                            .map(|(t2, _)| (t2 - cur.0).max(1e-4) / 3.0)
                            .unwrap_or(0.15);
                        ch.keys[i].in_tangent = [-dt_in, -slope * dt_in];
                        ch.keys[i].out_tangent = [dt_out, slope * dt_out];
                    }
                    TangentMode::Linear => {
                        if i > 0 {
                            let dt = (ch.keys[i].time_s - ch.keys[i - 1].time_s).max(1e-4) / 3.0;
                            let dv = (ch.keys[i].value - ch.keys[i - 1].value) / 3.0;
                            ch.keys[i].in_tangent = [-dt, -dv];
                        }
                        if i + 1 < n {
                            let dt = (ch.keys[i + 1].time_s - ch.keys[i].time_s).max(1e-4) / 3.0;
                            let dv = (ch.keys[i + 1].value - ch.keys[i].value) / 3.0;
                            ch.keys[i].out_tangent = [dt, dv];
                        }
                    }
                    TangentMode::User | TangentMode::Constant | TangentMode::Broken => {}
                }
            }
        }
    }

    pub fn eval_channel_at(&self, channel_idx: usize, time_s: f32) -> f32 {
        let Some(ch) = self.channels.get(channel_idx) else {
            return 0.0;
        };
        eval_curve_keys_at(&ch.keys, time_s)
    }

    pub fn add_keyframe(&mut self, channel_idx: usize, time_s: f32, value: f32) -> Option<String> {
        let ch = self.channels.get_mut(channel_idx)?;
        let kid = format!("k_{}", self.next_key_seq);
        self.next_key_seq += 1;
        for k in &mut ch.keys {
            k.selected = false;
        }
        ch.keys.push(CurveKeyframe {
            id: kid.clone(),
            time_s,
            value,
            in_tangent: [-0.1, 0.0],
            out_tangent: [0.1, 0.0],
            tangent_mode: TangentMode::Auto,
            selected: true,
        });
        self.compute_auto_tangents();
        Some(kid)
    }

    pub fn delete_selected_keyframes(&mut self) -> Vec<String> {
        let mut removed = 0usize;
        for ch in &mut self.channels {
            if ch.keys.len() <= 1 {
                continue;
            }
            let before = ch.keys.len();
            ch.keys.retain(|k| !k.selected);
            if ch.keys.is_empty() {
                // Keep at least one keyframe? No, if all selected, retain nothing or let caller handle;
                // actually before > 1 check above allows deletion; ensure >=1 only if user wants.
            }
            removed += before.saturating_sub(ch.keys.len());
        }
        if removed > 0 {
            self.compute_auto_tangents();
            vec![format!(
                "ui.curve.changed:{}:{}",
                self.id,
                self.to_json_string()
            )]
        } else {
            Vec::new()
        }
    }

    pub fn set_selected_tangent_mode(&mut self, mode: TangentMode) -> Vec<String> {
        let mut changed = false;
        for ch in &mut self.channels {
            for k in &mut ch.keys {
                if k.selected && k.tangent_mode != mode {
                    k.tangent_mode = mode;
                    changed = true;
                }
            }
        }
        if changed {
            self.compute_auto_tangents();
            vec![format!(
                "ui.curve.changed:{}:{}",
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
        alt_or_mid: bool,
        shift: bool,
    ) -> Vec<String> {
        let mut events = Vec::new();
        self.dirty_since_down = false;
        if alt_or_mid {
            self.drag_mode = CurveDragMode::Pan;
            return events;
        }

        // 1. Hit-test tangent handles of selected keyframes
        for ch in &self.channels {
            if !ch.visible {
                continue;
            }
            for k in &ch.keys {
                if !k.selected
                    || matches!(k.tangent_mode, TangentMode::Constant | TangentMode::Linear)
                {
                    continue;
                }
                let kx = self.time_to_x(rect, k.time_s);
                let ky = self.val_to_y(rect, k.value);
                let ix = self.time_to_x(rect, k.time_s + k.in_tangent[0]);
                let iy = self.val_to_y(rect, k.value + k.in_tangent[1]);
                if (px - ix).powi(2) + (py - iy).powi(2) <= 81.0 {
                    self.drag_mode = CurveDragMode::MoveInTangent {
                        channel_id: ch.id.clone(),
                        key_id: k.id.clone(),
                    };
                    return events;
                }
                let ox = self.time_to_x(rect, k.time_s + k.out_tangent[0]);
                let oy = self.val_to_y(rect, k.value + k.out_tangent[1]);
                let _ = (kx, ky);
                if (px - ox).powi(2) + (py - oy).powi(2) <= 81.0 {
                    self.drag_mode = CurveDragMode::MoveOutTangent {
                        channel_id: ch.id.clone(),
                        key_id: k.id.clone(),
                    };
                    return events;
                }
            }
        }

        // 2. Hit-test keyframe markers
        let mut hit_key: Option<(usize, usize)> = None;
        for (ci, ch) in self.channels.iter().enumerate() {
            if !ch.visible {
                continue;
            }
            for (ki, k) in ch.keys.iter().enumerate() {
                let kx = self.time_to_x(rect, k.time_s);
                let ky = self.val_to_y(rect, k.value);
                if (px - kx).abs() <= 7.5 && (py - ky).abs() <= 7.5 {
                    hit_key = Some((ci, ki));
                    break;
                }
            }
            if hit_key.is_some() {
                break;
            }
        }
        if let Some((ci, ki)) = hit_key {
            let already_sel = self.channels[ci].keys[ki].selected;
            if !shift && !already_sel {
                for ch in &mut self.channels {
                    for k in &mut ch.keys {
                        k.selected = false;
                    }
                }
            }
            if shift && already_sel {
                self.channels[ci].keys[ki].selected = false;
            } else {
                self.channels[ci].keys[ki].selected = true;
            }
            let kid = self.channels[ci].keys[ki].id.clone();
            events.push(format!("ui.curve.select:{}:{}", self.id, kid));
            self.drag_mode = CurveDragMode::MoveSelected;
            return events;
        }

        // 3. Click near a visible curve segment -> add keyframe directly!
        let click_t = self.x_to_time(rect, px);
        let click_v = self.y_to_val(rect, py);
        if !shift {
            let mut hit_ci: Option<usize> = None;
            for (ci, ch) in self.channels.iter().enumerate() {
                if !ch.visible || ch.keys.is_empty() {
                    continue;
                }
                let eval_v = eval_curve_keys_at(&ch.keys, click_t);
                let eval_y = self.val_to_y(rect, eval_v);
                if (py - eval_y).abs() <= 6.5 {
                    hit_ci = Some(ci);
                    break;
                }
            }
            if let Some(ci) = hit_ci {
                if let Some(kid) = self.add_keyframe(ci, click_t, click_v) {
                    self.dirty_since_down = true;
                    self.drag_mode = CurveDragMode::MoveSelected;
                    events.push(format!("ui.curve.add_key:{}:{}", self.id, kid));
                    events.push(format!(
                        "ui.curve.changed:{}:{}",
                        self.id,
                        self.to_json_string()
                    ));
                    return events;
                }
            }
        }

        // 4. Empty space LMB -> Box marquee selection
        if !shift {
            for ch in &mut self.channels {
                for k in &mut ch.keys {
                    k.selected = false;
                }
            }
        }
        self.drag_mode = CurveDragMode::BoxSelect {
            start_screen: [px, py],
            cur_screen: [px, py],
        };
        events
    }

    pub fn pointer_move(
        &mut self,
        rect: [f32; 4],
        px: f32,
        py: f32,
        dx: f32,
        dy: f32,
    ) -> Vec<String> {
        let mut events = Vec::new();
        match self.drag_mode.clone() {
            CurveDragMode::Pan => {
                self.view_start_t -= dx / self.zoom_x.max(10.0);
                self.view_min_v += dy / self.zoom_y.max(10.0);
            }
            CurveDragMode::BoxSelect { start_screen, .. } => {
                self.drag_mode = CurveDragMode::BoxSelect {
                    start_screen,
                    cur_screen: [px, py],
                };
                let x0 = start_screen[0].min(px);
                let x1 = start_screen[0].max(px);
                let y0 = start_screen[1].min(py);
                let y1 = start_screen[1].max(py);
                for ch in &mut self.channels {
                    if !ch.visible {
                        continue;
                    }
                    for k in &mut ch.keys {
                        let kx = rect[0] + 36.0 + (k.time_s - self.view_start_t) * self.zoom_x;
                        let ky =
                            rect[1] + rect[3] - 24.0 - (k.value - self.view_min_v) * self.zoom_y;
                        k.selected = kx >= x0 && kx <= x1 && ky >= y0 && ky <= y1;
                    }
                }
            }
            CurveDragMode::MoveSelected => {
                let dt = dx / self.zoom_x.max(10.0);
                let dv = -dy / self.zoom_y.max(10.0);
                if dt.abs() > 1e-6 || dv.abs() > 1e-6 {
                    for ch in &mut self.channels {
                        for k in &mut ch.keys {
                            if k.selected {
                                k.time_s += dt;
                                k.value += dv;
                            }
                        }
                    }
                    self.compute_auto_tangents();
                    self.dirty_since_down = true;
                    events.push(format!(
                        "ui.curve.changed:{}:{}",
                        self.id,
                        self.to_json_string()
                    ));
                }
            }
            CurveDragMode::MoveInTangent { channel_id, key_id } => {
                let dt = dx / self.zoom_x.max(10.0);
                let dv = -dy / self.zoom_y.max(10.0);
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == channel_id) {
                    if let Some(k) = ch.keys.iter_mut().find(|k| k.id == key_id) {
                        k.in_tangent[0] = (k.in_tangent[0] + dt).min(-0.005);
                        k.in_tangent[1] += dv;
                        if k.tangent_mode == TangentMode::Auto
                            || k.tangent_mode == TangentMode::Linear
                        {
                            k.tangent_mode = TangentMode::User;
                        }
                        if k.tangent_mode == TangentMode::User {
                            let len_in = (k.in_tangent[0].powi(2) + k.in_tangent[1].powi(2))
                                .sqrt()
                                .max(1e-4);
                            let len_out = (k.out_tangent[0].powi(2) + k.out_tangent[1].powi(2))
                                .sqrt()
                                .max(0.05);
                            k.out_tangent[0] = (-k.in_tangent[0] / len_in) * len_out;
                            k.out_tangent[1] = (-k.in_tangent[1] / len_in) * len_out;
                        }
                        self.dirty_since_down = true;
                        events.push(format!(
                            "ui.curve.changed:{}:{}",
                            self.id,
                            self.to_json_string()
                        ));
                    }
                }
            }
            CurveDragMode::MoveOutTangent { channel_id, key_id } => {
                let dt = dx / self.zoom_x.max(10.0);
                let dv = -dy / self.zoom_y.max(10.0);
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == channel_id) {
                    if let Some(k) = ch.keys.iter_mut().find(|k| k.id == key_id) {
                        k.out_tangent[0] = (k.out_tangent[0] + dt).max(0.005);
                        k.out_tangent[1] += dv;
                        if k.tangent_mode == TangentMode::Auto
                            || k.tangent_mode == TangentMode::Linear
                        {
                            k.tangent_mode = TangentMode::User;
                        }
                        if k.tangent_mode == TangentMode::User {
                            let len_out = (k.out_tangent[0].powi(2) + k.out_tangent[1].powi(2))
                                .sqrt()
                                .max(1e-4);
                            let len_in = (k.in_tangent[0].powi(2) + k.in_tangent[1].powi(2))
                                .sqrt()
                                .max(0.05);
                            k.in_tangent[0] = (-k.out_tangent[0] / len_out) * len_in;
                            k.in_tangent[1] = (-k.out_tangent[1] / len_out) * len_in;
                        }
                        self.dirty_since_down = true;
                        events.push(format!(
                            "ui.curve.changed:{}:{}",
                            self.id,
                            self.to_json_string()
                        ));
                    }
                }
            }
            CurveDragMode::None => {}
        }
        events
    }

    pub fn pointer_up(&mut self) -> Vec<String> {
        let was_dirty = self.dirty_since_down;
        self.dirty_since_down = false;
        self.drag_mode = CurveDragMode::None;
        if was_dirty {
            vec![format!(
                "ui.curve.commit:{}:{}",
                self.id,
                self.to_json_string()
            )]
        } else {
            Vec::new()
        }
    }

    pub fn wheel_zoom_xy(
        &mut self,
        rect: [f32; 4],
        px: f32,
        py: f32,
        wheel_y: f32,
        zoom_x_axis: bool,
        zoom_y_axis: bool,
    ) -> String {
        let t_anchor = self.x_to_time(rect, px);
        let v_anchor = self.y_to_val(rect, py);
        let factor = if wheel_y > 0.0 { 1.15 } else { 1.0 / 1.15 };
        if zoom_x_axis {
            self.zoom_x = (self.zoom_x * factor).clamp(20.0, 2000.0);
            self.view_start_t = t_anchor - (px - (rect[0] + 36.0)) / self.zoom_x;
        }
        if zoom_y_axis {
            self.zoom_y = (self.zoom_y * factor).clamp(20.0, 2000.0);
            self.view_min_v = v_anchor - (rect[1] + rect[3] - 24.0 - py) / self.zoom_y;
        }
        format!(
            "ui.curve.zoom:{}:{:.1}:{:.1}",
            self.id, self.zoom_x, self.zoom_y
        )
    }

    /// Pinch-to-zoom anchored around `(cx, cy)`, emitting `ui.curve.zoom`.
    pub fn handle_pinch_zoom(
        &mut self,
        rect: [f32; 4],
        cx: f32,
        cy: f32,
        scale_factor: f32,
    ) -> String {
        let t_anchor = self.x_to_time(rect, cx);
        let v_anchor = self.y_to_val(rect, cy);
        let factor = if scale_factor.is_finite() && scale_factor > 0.01 {
            scale_factor
        } else {
            1.0
        };
        self.zoom_x = (self.zoom_x * factor).clamp(20.0, 2000.0);
        self.zoom_y = (self.zoom_y * factor).clamp(20.0, 2000.0);
        self.view_start_t = t_anchor - (cx - (rect[0] + 36.0)) / self.zoom_x;
        self.view_min_v = v_anchor - (rect[1] + rect[3] - 24.0 - cy) / self.zoom_y;
        format!(
            "ui.curve.zoom:{}:{:.1}:{:.1}",
            self.id, self.zoom_x, self.zoom_y
        )
    }

    /// Touch/inertia pan delta `(dx, dy)` in DP, emitting `ui.curve.pan`.
    pub fn handle_touch_pan(&mut self, dx: f32, dy: f32) -> String {
        self.view_start_t -= dx / self.zoom_x.max(10.0);
        self.view_min_v += dy / self.zoom_y.max(10.0);
        format!(
            "ui.curve.pan:{}:{:.3}:{:.3}",
            self.id, self.view_start_t, self.view_min_v
        )
    }

    /// Gamepad D-pad / face-button / shoulder navigation for the curve editor.
    pub fn handle_gamepad_nav(&mut self, rect: [f32; 4], action: GamepadNavAction) -> Vec<String> {
        let mut events = Vec::new();
        match action {
            GamepadNavAction::Left | GamepadNavAction::Right => {
                // Cycle keyframes within the active visible channel (or first visible channel)
                let active_ci = self
                    .channels
                    .iter()
                    .position(|c| c.visible && c.keys.iter().any(|k| k.selected))
                    .or_else(|| {
                        self.channels
                            .iter()
                            .position(|c| c.visible && !c.keys.is_empty())
                    });
                if let Some(ci) = active_ci {
                    let key_cnt = self.channels[ci].keys.len();
                    if key_cnt > 0 {
                        let cur_ki = self.channels[ci].keys.iter().position(|k| k.selected);
                        let next_ki = match (cur_ki, action) {
                            (Some(i), GamepadNavAction::Left) => i.saturating_sub(1),
                            (Some(i), GamepadNavAction::Right) => (i + 1).min(key_cnt - 1),
                            _ => 0,
                        };
                        for ch in &mut self.channels {
                            for k in &mut ch.keys {
                                k.selected = false;
                            }
                        }
                        self.channels[ci].keys[next_ki].selected = true;
                        let kid = self.channels[ci].keys[next_ki].id.clone();
                        events.push(format!("ui.curve.select:{}:{}", self.id, kid));
                    }
                }
            }
            GamepadNavAction::Up | GamepadNavAction::Down => {
                let dv = if action == GamepadNavAction::Up {
                    10.0 / self.zoom_y.max(10.0)
                } else {
                    -10.0 / self.zoom_y.max(10.0)
                };
                let has_selected = self
                    .channels
                    .iter()
                    .any(|c| c.visible && c.keys.iter().any(|k| k.selected));
                if !has_selected {
                    if let Some(ch) = self
                        .channels
                        .iter_mut()
                        .find(|c| c.visible && !c.keys.is_empty())
                    {
                        ch.keys[0].selected = true;
                        let kid = ch.keys[0].id.clone();
                        events.push(format!("ui.curve.select:{}:{}", self.id, kid));
                    }
                } else {
                    for ch in &mut self.channels {
                        if !ch.visible {
                            continue;
                        }
                        for k in &mut ch.keys {
                            if k.selected {
                                k.value += dv;
                            }
                        }
                    }
                    self.compute_auto_tangents();
                    events.push(format!(
                        "ui.curve.changed:{}:{}",
                        self.id,
                        self.to_json_string()
                    ));
                }
            }
            GamepadNavAction::PrevPage | GamepadNavAction::NextPage => {
                let vis_indices: Vec<usize> = self
                    .channels
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.visible && !c.keys.is_empty())
                    .map(|(i, _)| i)
                    .collect();
                if !vis_indices.is_empty() {
                    let cur_pos = vis_indices
                        .iter()
                        .position(|&ci| self.channels[ci].keys.iter().any(|k| k.selected));
                    let next_pos = match (cur_pos, action) {
                        (Some(p), GamepadNavAction::NextPage) => (p + 1) % vis_indices.len(),
                        (Some(p), GamepadNavAction::PrevPage) => {
                            if p == 0 {
                                vis_indices.len() - 1
                            } else {
                                p - 1
                            }
                        }
                        _ => 0,
                    };
                    let ci = vis_indices[next_pos];
                    for ch in &mut self.channels {
                        for k in &mut ch.keys {
                            k.selected = false;
                        }
                    }
                    self.channels[ci].keys[0].selected = true;
                    let kid = self.channels[ci].keys[0].id.clone();
                    events.push(format!("ui.curve.select:{}:{}", self.id, kid));
                }
            }
            GamepadNavAction::Confirm => {
                events.push(format!(
                    "ui.curve.commit:{}:{}",
                    self.id,
                    self.to_json_string()
                ));
            }
            GamepadNavAction::Cancel => {
                for ch in &mut self.channels {
                    for k in &mut ch.keys {
                        k.selected = false;
                    }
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

    pub fn build_vector_geometry(
        &self,
        rect: [f32; 4],
        dark_theme: bool,
        verts: &mut Vec<UiVectorVertex>,
    ) -> Vec<(String, f32, f32, f32, [f32; 4], bool)> {
        self.build_vector_geometry_themed(rect, &CurveEditorTheme::from_dark(dark_theme), verts)
    }

    pub fn build_vector_geometry_themed(
        &self,
        rect: [f32; 4],
        theme: &CurveEditorTheme,
        verts: &mut Vec<UiVectorVertex>,
    ) -> Vec<(String, f32, f32, f32, [f32; 4], bool)> {
        let mut labels = Vec::new();
        let [rx, ry, rw, rh] = rect;
        let bg_col = theme.bg;
        let grid_col = theme.grid;
        let axis_col = theme.axis;
        let txt_dim = theme.text_dim;

        push_solid_vector_quad(verts, rect, bg_col, 0.0);

        let plot_x = rx + 36.0;
        let plot_y = ry + 8.0;
        let plot_w = (rw - 44.0).max(16.0);
        let plot_h = (rh - 32.0).max(16.0);

        // Time grid lines & labels
        let t_step = nice_step(self.zoom_x, 60.0);
        let t_min = self.x_to_time(rect, plot_x);
        let t_max = self.x_to_time(rect, plot_x + plot_w);
        let mut t = (t_min / t_step).floor() * t_step;
        while t <= t_max + 1e-4 {
            let gx = self.time_to_x(rect, t);
            if gx >= plot_x && gx <= plot_x + plot_w {
                let is_zero = t.abs() < 1e-4;
                push_aa_segment(
                    verts,
                    [gx, plot_y],
                    [gx, plot_y + plot_h],
                    if is_zero { 0.8 } else { 0.4 },
                    0.5,
                    if is_zero { axis_col } else { grid_col },
                    0.0,
                );
                labels.push((
                    format!("{t:.1}s"),
                    gx + 2.0,
                    plot_y + plot_h + 4.0,
                    42.0,
                    txt_dim,
                    false,
                ));
            }
            t += t_step;
        }

        // Value grid lines & labels
        let v_step = nice_step(self.zoom_y, 44.0);
        let v_min = self.y_to_val(rect, plot_y + plot_h);
        let v_max = self.y_to_val(rect, plot_y);
        let mut v = (v_min / v_step).floor() * v_step;
        while v <= v_max + 1e-4 {
            let gy = self.val_to_y(rect, v);
            if gy >= plot_y && gy <= plot_y + plot_h {
                let is_zero = v.abs() < 1e-4;
                push_aa_segment(
                    verts,
                    [plot_x, gy],
                    [plot_x + plot_w, gy],
                    if is_zero { 0.8 } else { 0.4 },
                    0.5,
                    if is_zero { axis_col } else { grid_col },
                    0.0,
                );
                labels.push((format!("{v:.1}"), rx + 4.0, gy - 6.0, 30.0, txt_dim, false));
            }
            v += v_step;
        }

        // Curves + Keyframes + Tangents
        for ch in &self.channels {
            if !ch.visible || ch.keys.is_empty() {
                continue;
            }
            let samples = 48usize;
            for i in 0..ch.keys.len().saturating_sub(1) {
                let k0 = &ch.keys[i];
                let k1 = &ch.keys[i + 1];
                let mut prev = [
                    self.time_to_x(rect, k0.time_s),
                    self.val_to_y(rect, k0.value),
                ];
                for s in 1..=samples {
                    let frac = s as f32 / samples as f32;
                    let ts = k0.time_s + (k1.time_s - k0.time_s) * frac;
                    let vs = eval_segment(k0, k1, ts);
                    let cur = [self.time_to_x(rect, ts), self.val_to_y(rect, vs)];
                    push_aa_segment(verts, prev, cur, 1.35, 0.9, ch.color, 0.25);
                    prev = cur;
                }
            }

            for k in &ch.keys {
                let kx = self.time_to_x(rect, k.time_s);
                let ky = self.val_to_y(rect, k.value);
                if k.selected
                    && !matches!(k.tangent_mode, TangentMode::Constant | TangentMode::Linear)
                {
                    let ix = self.time_to_x(rect, k.time_s + k.in_tangent[0]);
                    let iy = self.val_to_y(rect, k.value + k.in_tangent[1]);
                    let ox = self.time_to_x(rect, k.time_s + k.out_tangent[0]);
                    let oy = self.val_to_y(rect, k.value + k.out_tangent[1]);
                    let hcol = [0.98, 0.82, 0.30, 0.95];
                    push_aa_segment(verts, [kx, ky], [ix, iy], 0.85, 0.7, hcol, 0.15);
                    push_aa_segment(verts, [kx, ky], [ox, oy], 0.85, 0.7, hcol, 0.15);
                    push_aa_disc(verts, [ix, iy], 3.8, hcol, 0.25);
                    push_aa_disc(verts, [ox, oy], 3.8, hcol, 0.25);
                }
                let kcol = if k.selected {
                    theme.selected_key
                } else {
                    ch.color
                };
                push_aa_disc(verts, [kx, ky], 4.8, kcol, 0.35);
                push_aa_ring(verts, [kx, ky], 5.8, 1.0, [0.98, 0.99, 1.0, 0.92], 0.0);
            }
        }

        // Box marquee selection overlay
        if let CurveDragMode::BoxSelect {
            start_screen,
            cur_screen,
        } = self.drag_mode
        {
            let bx = start_screen[0].min(cur_screen[0]);
            let by = start_screen[1].min(cur_screen[1]);
            let bw = (start_screen[0] - cur_screen[0]).abs();
            let bh = (start_screen[1] - cur_screen[1]).abs();
            if bw > 2.0 && bh > 2.0 {
                push_solid_vector_quad(verts, [bx, by, bw, bh], [0.23, 0.51, 0.97, 0.14], 0.0);
                let border = [0.35, 0.65, 1.0, 0.90];
                push_aa_segment(verts, [bx, by], [bx + bw, by], 0.8, 0.6, border, 0.2);
                push_aa_segment(
                    verts,
                    [bx + bw, by],
                    [bx + bw, by + bh],
                    0.8,
                    0.6,
                    border,
                    0.2,
                );
                push_aa_segment(
                    verts,
                    [bx + bw, by + bh],
                    [bx, by + bh],
                    0.8,
                    0.6,
                    border,
                    0.2,
                );
                push_aa_segment(verts, [bx, by + bh], [bx, by], 0.8, 0.6, border, 0.2);
            }
        }

        labels
    }
}

fn nice_step(zoom_px_per_unit: f32, target_px: f32) -> f32 {
    let raw = (target_px / zoom_px_per_unit.max(1.0)).max(0.01);
    let pow10 = 10.0f32.powf(raw.log10().floor());
    let norm = raw / pow10;
    let nice = if norm < 1.5 {
        1.0
    } else if norm < 3.5 {
        2.0
    } else if norm < 7.5 {
        5.0
    } else {
        10.0
    };
    (nice * pow10).max(0.05)
}

/// Evaluates sorted keyframes at `time_s` using exact cubic Bézier inversion on monotonic X.
pub fn eval_curve_keys_at(keys: &[CurveKeyframe], time_s: f32) -> f32 {
    if keys.is_empty() {
        return 0.0;
    }
    if time_s <= keys[0].time_s {
        return keys[0].value;
    }
    let last = keys.len() - 1;
    if time_s >= keys[last].time_s {
        return keys[last].value;
    }
    for i in 0..last {
        let k0 = &keys[i];
        let k1 = &keys[i + 1];
        if time_s >= k0.time_s && time_s <= k1.time_s {
            return eval_segment(k0, k1, time_s);
        }
    }
    keys[last].value
}

fn eval_segment(k0: &CurveKeyframe, k1: &CurveKeyframe, time_s: f32) -> f32 {
    let dt = k1.time_s - k0.time_s;
    if dt <= 1e-6 {
        return k0.value;
    }
    if k0.tangent_mode == TangentMode::Constant {
        return if time_s >= k1.time_s {
            k1.value
        } else {
            k0.value
        };
    }
    if k0.tangent_mode == TangentMode::Linear && k1.tangent_mode == TangentMode::Linear {
        let frac = ((time_s - k0.time_s) / dt).clamp(0.0, 1.0);
        return k0.value + (k1.value - k0.value) * frac;
    }
    let p0x = k0.time_s;
    let p0y = k0.value;
    let p3x = k1.time_s;
    let p3y = k1.value;
    let p1x = (k0.time_s + k0.out_tangent[0]).clamp(p0x, p3x);
    let p1y = k0.value + k0.out_tangent[1];
    let p2x = (k1.time_s + k1.in_tangent[0]).clamp(p0x, p3x);
    let p2y = k1.value + k1.in_tangent[1];

    // Binary search parameter u in [0, 1] such that BezierX(u) == time_s
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..18 {
        let mid = 0.5 * (lo + hi);
        let x = eval_cubic_1d(p0x, p1x, p2x, p3x, mid);
        if x < time_s {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let u = 0.5 * (lo + hi);
    eval_cubic_1d(p0y, p1y, p2y, p3y, u)
}

#[inline]
fn eval_cubic_1d(p0: f32, p1: f32, p2: f32, p3: f32, u: f32) -> f32 {
    let v = 1.0 - u;
    let v2 = v * v;
    let u2 = u * u;
    v2 * v * p0 + 3.0 * v2 * u * p1 + 3.0 * v * u2 * p2 + u2 * u * p3
}
