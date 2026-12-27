//! `<TimelineCanvas>` — Universal Multi-Track Zoomable Timeline & Sequencer Canvas (`Track U1`).
//!
//! Shared foundation for `Anim` / `Sequencer` and `Insights` Flamegraph:
//! - Zoomable time ruler (`pixels_per_sec`) + draggable Playhead scrubber
//! - Collapsible multi-track rows
//! - Draggable diamond keyframes (`ui.timeline.key_move`)
//! - Draggable duration interval bars with left/right trim handles (`ui.timeline.interval_change`).

use crate::editor_widgets::{push_aa_segment, push_solid_vector_quad};
use crate::rhmotion::UiVectorVertex;
use crate::widget_theme::{GamepadNavAction, TimelineTheme};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineKeyframe {
    pub id: String,
    pub time_s: f32,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineInterval {
    pub id: String,
    pub start_s: f32,
    pub end_s: f32,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_interval_color")]
    pub color: [f32; 4],
}

fn default_interval_color() -> [f32; 4] {
    [0.24, 0.56, 0.94, 0.86]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TimelineTrackKind {
    CameraCut,
    #[default]
    Property,
    Event,
    Audio,
}

impl TimelineTrackKind {
    pub fn badge_label(self) -> &'static str {
        match self {
            Self::CameraCut => "CAM",
            Self::Property => "PROP",
            Self::Event => "EVT",
            Self::Audio => "AUD",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct TimelineTrack {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: TimelineTrackKind,
    #[serde(default = "default_interval_color")]
    pub color: [f32; 4],
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub keyframes: Vec<TimelineKeyframe>,
    #[serde(default)]
    pub intervals: Vec<TimelineInterval>,
    #[serde(default)]
    pub children: Vec<TimelineTrack>,
}

#[derive(Clone, Debug, Default)]
pub enum TimelineDragMode {
    #[default]
    None,
    ScrubPlayhead,
    MoveKeyframe {
        track_id: String,
        key_id: String,
    },
    MoveIntervalBody {
        track_id: String,
        interval_id: String,
    },
    TrimIntervalStart {
        track_id: String,
        interval_id: String,
    },
    TrimIntervalEnd {
        track_id: String,
        interval_id: String,
    },
    MarqueeSelect {
        start_screen: [f32; 2],
        cur_screen: [f32; 2],
    },
    TrimPlayRangeStart,
    TrimPlayRangeEnd,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimelineState {
    pub id: String,
    #[serde(default = "default_duration")]
    pub duration_s: f32,
    #[serde(default)]
    pub playhead_s: f32,
    #[serde(default)]
    pub view_start_s: f32,
    #[serde(default = "default_pps")]
    pub pixels_per_sec: f32,
    #[serde(default)]
    pub time_unit: Option<String>,
    #[serde(default)]
    pub snap_fps: Option<f32>,
    #[serde(default)]
    pub play_range: Option<[f32; 2]>,
    #[serde(default)]
    pub tracks: Vec<TimelineTrack>,
    #[serde(skip)]
    pub drag_mode: TimelineDragMode,
}

fn default_duration() -> f32 {
    10.0
}

fn default_pps() -> f32 {
    120.0
}

impl TimelineState {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            duration_s: 10.0,
            playhead_s: 0.0,
            view_start_s: 0.0,
            pixels_per_sec: 120.0,
            time_unit: None,
            snap_fps: None,
            play_range: None,
            tracks: Vec::new(),
            drag_mode: TimelineDragMode::None,
        }
    }

    pub fn snap_time(&self, t_s: f32) -> f32 {
        let clamped = t_s.clamp(0.0, self.duration_s);
        if let Some(fps) = self.snap_fps.filter(|&f| f > 0.5) {
            ((clamped * fps).round() / fps).clamp(0.0, self.duration_s)
        } else {
            clamped
        }
    }

    /// Proportionally scales all selected keyframes around `pivot_s`.
    pub fn scale_selected_keys(&mut self, pivot_s: f32, scale_factor: f32) -> Vec<String> {
        let mut events = Vec::new();
        let tl_id = self.id.clone();
        let snap_fps = self.snap_fps;
        let dur = self.duration_s;
        fn walk(
            tracks: &mut [TimelineTrack],
            tl_id: &str,
            pivot_s: f32,
            scale_factor: f32,
            snap_fps: Option<f32>,
            dur: f32,
            events: &mut Vec<String>,
        ) {
            for tr in tracks {
                for kf in &mut tr.keyframes {
                    if kf.selected {
                        let raw = (pivot_s + (kf.time_s - pivot_s) * scale_factor).clamp(0.0, dur);
                        kf.time_s = if let Some(fps) = snap_fps.filter(|&f| f > 0.5) {
                            ((raw * fps).round() / fps).clamp(0.0, dur)
                        } else {
                            raw
                        };
                        events.push(format!(
                            "ui.timeline.key_move:{}:{}:{}:{:.3}",
                            tl_id, tr.id, kf.id, kf.time_s
                        ));
                    }
                }
                walk(
                    &mut tr.children,
                    tl_id,
                    pivot_s,
                    scale_factor,
                    snap_fps,
                    dur,
                    events,
                );
            }
        }
        walk(
            &mut self.tracks,
            &tl_id,
            pivot_s,
            scale_factor,
            snap_fps,
            dur,
            &mut events,
        );
        events
    }

    pub fn from_json_str(id: impl Into<String>, json_str: &str) -> Result<Self, String> {
        let mut t: Self = serde_json::from_str(json_str).map_err(|e| e.to_string())?;
        if t.id.is_empty() {
            t.id = id.into();
        }
        t.duration_s = t.duration_s.max(0.1);
        t.pixels_per_sec = t.pixels_per_sec.clamp(24.0, 800.0);
        Ok(t)
    }

    pub fn header_width(&self, rect: [f32; 4]) -> f32 {
        (rect[2] * 0.24).clamp(110.0, 170.0)
    }

    pub fn ruler_height(&self) -> f32 {
        26.0
    }

    pub fn row_height(&self) -> f32 {
        26.0
    }

    pub fn time_to_x(&self, rect: [f32; 4], t_s: f32) -> f32 {
        let lane_x = rect[0] + self.header_width(rect);
        lane_x + (t_s - self.view_start_s) * self.pixels_per_sec
    }

    pub fn x_to_time(&self, rect: [f32; 4], x: f32) -> f32 {
        let lane_x = rect[0] + self.header_width(rect);
        (self.view_start_s + (x - lane_x) / self.pixels_per_sec.max(10.0))
            .clamp(0.0, self.duration_s)
    }

    /// Flattens visible tracks taking `collapsed` parent state into account: `(track_id, depth, row_rect)`.
    pub(crate) fn flattened_tracks(
        &self,
        rect: [f32; 4],
    ) -> Vec<(&TimelineTrack, usize, [f32; 4])> {
        let mut out = Vec::new();
        let rh = self.row_height();
        let start_y = rect[1] + self.ruler_height();

        fn walk<'a>(
            tracks: &'a [TimelineTrack],
            depth: usize,
            rect: [f32; 4],
            start_y: f32,
            rh: f32,
            out: &mut Vec<(&'a TimelineTrack, usize, [f32; 4])>,
        ) {
            for tr in tracks {
                let ry = start_y + out.len() as f32 * rh;
                out.push((tr, depth, [rect[0], ry, rect[2], rh]));
                if !tr.collapsed && !tr.children.is_empty() {
                    walk(&tr.children, depth + 1, rect, start_y, rh, out);
                }
            }
        }
        walk(&self.tracks, 0, rect, start_y, rh, &mut out);
        out
    }

    fn find_track_mut<'a>(
        tracks: &'a mut [TimelineTrack],
        track_id: &str,
    ) -> Option<&'a mut TimelineTrack> {
        for tr in tracks {
            if tr.id == track_id {
                return Some(tr);
            }
            if let Some(found) = Self::find_track_mut(&mut tr.children, track_id) {
                return Some(found);
            }
        }
        None
    }

    pub fn pointer_down(&mut self, rect: [f32; 4], px: f32, py: f32) -> Vec<String> {
        self.pointer_down_ex(rect, px, py, false)
    }

    pub fn pointer_down_ex(
        &mut self,
        rect: [f32; 4],
        px: f32,
        py: f32,
        marquee_mod: bool,
    ) -> Vec<String> {
        let mut events = Vec::new();
        let hdr_w = self.header_width(rect);
        let ruler_h = self.ruler_height();

        // 1. Ruler: check PlayRange handles first, then scrub playhead
        if py >= rect[1] && py <= rect[1] + ruler_h && px >= rect[0] + hdr_w {
            if let Some([rs, re]) = self.play_range {
                let rx0 = self.time_to_x(rect, rs);
                let rx1 = self.time_to_x(rect, re);
                if (px - rx0).abs() <= 6.0 {
                    self.drag_mode = TimelineDragMode::TrimPlayRangeStart;
                    return events;
                }
                if (px - rx1).abs() <= 6.0 {
                    self.drag_mode = TimelineDragMode::TrimPlayRangeEnd;
                    return events;
                }
            }
            self.drag_mode = TimelineDragMode::ScrubPlayhead;
            self.playhead_s = self.snap_time(self.x_to_time(rect, px));
            events.push(format!(
                "ui.timeline.scrub:{}:{:.3}",
                self.id, self.playhead_s
            ));
            return events;
        }

        // 2. Check track header collapse toggle vs lane items (keyframes / intervals)
        let flat = self.flattened_tracks(rect);
        let mut toggle_id: Option<String> = None;
        let mut picked_mode: Option<TimelineDragMode> = None;

        for (tr, _depth, rrect) in &flat {
            if py < rrect[1] || py > rrect[1] + rrect[3] {
                continue;
            }
            if px <= rect[0] + hdr_w {
                if !tr.children.is_empty() {
                    toggle_id = Some(tr.id.clone());
                }
                break;
            }
            // Keyframe diamond hit-test
            let cy = rrect[1] + rrect[3] * 0.5;
            for kf in &tr.keyframes {
                let kx = self.time_to_x(rect, kf.time_s);
                if (px - kx).abs() <= 8.0 && (py - cy).abs() <= 8.0 {
                    picked_mode = Some(TimelineDragMode::MoveKeyframe {
                        track_id: tr.id.clone(),
                        key_id: kf.id.clone(),
                    });
                    break;
                }
            }
            if picked_mode.is_some() {
                break;
            }
            // Interval bar + trim handles hit-test
            for iv in &tr.intervals {
                let x0 = self.time_to_x(rect, iv.start_s);
                let x1 = self.time_to_x(rect, iv.end_s).max(x0 + 8.0);
                if px >= x0 - 4.0 && px <= x1 + 4.0 {
                    if (px - x0).abs() <= 6.0 {
                        picked_mode = Some(TimelineDragMode::TrimIntervalStart {
                            track_id: tr.id.clone(),
                            interval_id: iv.id.clone(),
                        });
                    } else if (px - x1).abs() <= 6.0 {
                        picked_mode = Some(TimelineDragMode::TrimIntervalEnd {
                            track_id: tr.id.clone(),
                            interval_id: iv.id.clone(),
                        });
                    } else {
                        picked_mode = Some(TimelineDragMode::MoveIntervalBody {
                            track_id: tr.id.clone(),
                            interval_id: iv.id.clone(),
                        });
                    }
                    break;
                }
            }
            break;
        }

        if let Some(tid) = toggle_id {
            if let Some(tr) = Self::find_track_mut(&mut self.tracks, &tid) {
                tr.collapsed = !tr.collapsed;
                events.push(format!(
                    "ui.timeline.track_toggle:{}:{}:{}",
                    self.id, tid, tr.collapsed
                ));
            }
            return events;
        }

        if let Some(mode) = picked_mode {
            self.drag_mode = mode;
            return events;
        }

        // Empty lane click -> marquee box when Shift held, otherwise scrub playhead
        if px >= rect[0] + hdr_w {
            if marquee_mod {
                self.drag_mode = TimelineDragMode::MarqueeSelect {
                    start_screen: [px, py],
                    cur_screen: [px, py],
                };
            } else {
                self.drag_mode = TimelineDragMode::ScrubPlayhead;
                self.playhead_s = self.snap_time(self.x_to_time(rect, px));
                events.push(format!(
                    "ui.timeline.scrub:{}:{:.3}",
                    self.id, self.playhead_s
                ));
            }
        }
        events
    }

    pub fn pointer_move(&mut self, rect: [f32; 4], px: f32, dx: f32) -> Vec<String> {
        self.pointer_move_ex(rect, px, rect[1], dx, 0.0)
    }

    pub fn pointer_move_ex(
        &mut self,
        rect: [f32; 4],
        px: f32,
        py: f32,
        dx: f32,
        _dy: f32,
    ) -> Vec<String> {
        let mut events = Vec::new();
        let dt = dx / self.pixels_per_sec.max(10.0);
        let duration = self.duration_s;
        let tl_id = self.id.clone();

        match self.drag_mode.clone() {
            TimelineDragMode::ScrubPlayhead => {
                self.playhead_s = self.snap_time(self.x_to_time(rect, px));
                events.push(format!(
                    "ui.timeline.scrub:{}:{:.3}",
                    tl_id, self.playhead_s
                ));
            }
            TimelineDragMode::TrimPlayRangeStart => {
                let nt = self.snap_time(self.x_to_time(rect, px));
                if let Some(ref mut pr) = self.play_range {
                    pr[0] = nt.min((pr[1] - 0.05).max(0.0));
                    events.push(format!(
                        "ui.timeline.play_range:{}:{:.3}:{:.3}",
                        tl_id, pr[0], pr[1]
                    ));
                }
            }
            TimelineDragMode::TrimPlayRangeEnd => {
                let nt = self.snap_time(self.x_to_time(rect, px));
                if let Some(ref mut pr) = self.play_range {
                    pr[1] = nt.max((pr[0] + 0.05).min(duration));
                    events.push(format!(
                        "ui.timeline.play_range:{}:{:.3}:{:.3}",
                        tl_id, pr[0], pr[1]
                    ));
                }
            }
            TimelineDragMode::MarqueeSelect { start_screen, .. } => {
                self.drag_mode = TimelineDragMode::MarqueeSelect {
                    start_screen,
                    cur_screen: [px, py],
                };
                let x0 = start_screen[0].min(px);
                let x1 = start_screen[0].max(px);
                let y0 = start_screen[1].min(py);
                let y1 = start_screen[1].max(py);
                let rh = self.row_height();
                let start_y = rect[1] + self.ruler_height();
                let lane_x = rect[0] + self.header_width(rect);
                let view_start = self.view_start_s;
                let pps = self.pixels_per_sec;
                fn walk_sel(
                    tracks: &mut [TimelineTrack],
                    row_idx: &mut usize,
                    start_y: f32,
                    rh: f32,
                    lane_x: f32,
                    view_start: f32,
                    pps: f32,
                    b: [f32; 4],
                ) {
                    for tr in tracks {
                        let cy = start_y + *row_idx as f32 * rh + rh * 0.5;
                        *row_idx += 1;
                        for kf in &mut tr.keyframes {
                            let kx = lane_x + (kf.time_s - view_start) * pps;
                            kf.selected = kx >= b[0] && kx <= b[1] && cy >= b[2] && cy <= b[3];
                        }
                        if !tr.collapsed && !tr.children.is_empty() {
                            walk_sel(
                                &mut tr.children,
                                row_idx,
                                start_y,
                                rh,
                                lane_x,
                                view_start,
                                pps,
                                b,
                            );
                        }
                    }
                }
                let mut ri = 0usize;
                walk_sel(
                    &mut self.tracks,
                    &mut ri,
                    start_y,
                    rh,
                    lane_x,
                    view_start,
                    pps,
                    [x0, x1, y0, y1],
                );
            }
            TimelineDragMode::MoveKeyframe { track_id, key_id } => {
                let raw_t = self.tracks.iter().find_map(|_| None::<f32>);
                let _ = raw_t;
                let snap_fps = self.snap_fps;
                if let Some(tr) = Self::find_track_mut(&mut self.tracks, &track_id) {
                    if let Some(kf) = tr.keyframes.iter_mut().find(|k| k.id == key_id) {
                        let raw = (kf.time_s + dt).clamp(0.0, duration);
                        kf.time_s = if let Some(fps) = snap_fps.filter(|&f| f > 0.5) {
                            ((raw * fps).round() / fps).clamp(0.0, duration)
                        } else {
                            raw
                        };
                        events.push(format!(
                            "ui.timeline.key_move:{}:{}:{}:{:.3}",
                            tl_id, track_id, key_id, kf.time_s
                        ));
                    }
                }
            }
            TimelineDragMode::MoveIntervalBody {
                track_id,
                interval_id,
            } => {
                if let Some(tr) = Self::find_track_mut(&mut self.tracks, &track_id) {
                    if let Some(iv) = tr.intervals.iter_mut().find(|i| i.id == interval_id) {
                        let len = (iv.end_s - iv.start_s).max(0.05);
                        let ns = (iv.start_s + dt).clamp(0.0, (duration - len).max(0.0));
                        iv.start_s = ns;
                        iv.end_s = (ns + len).min(duration);
                        events.push(format!(
                            "ui.timeline.interval_change:{}:{}:{}:{:.3}:{:.3}",
                            tl_id, track_id, interval_id, iv.start_s, iv.end_s
                        ));
                    }
                }
            }
            TimelineDragMode::TrimIntervalStart {
                track_id,
                interval_id,
            } => {
                if let Some(tr) = Self::find_track_mut(&mut self.tracks, &track_id) {
                    if let Some(iv) = tr.intervals.iter_mut().find(|i| i.id == interval_id) {
                        iv.start_s = (iv.start_s + dt).clamp(0.0, (iv.end_s - 0.05).max(0.0));
                        events.push(format!(
                            "ui.timeline.interval_change:{}:{}:{}:{:.3}:{:.3}",
                            tl_id, track_id, interval_id, iv.start_s, iv.end_s
                        ));
                    }
                }
            }
            TimelineDragMode::TrimIntervalEnd {
                track_id,
                interval_id,
            } => {
                if let Some(tr) = Self::find_track_mut(&mut self.tracks, &track_id) {
                    if let Some(iv) = tr.intervals.iter_mut().find(|i| i.id == interval_id) {
                        iv.end_s = (iv.end_s + dt).clamp(iv.start_s + 0.05, duration);
                        events.push(format!(
                            "ui.timeline.interval_change:{}:{}:{}:{:.3}:{:.3}",
                            tl_id, track_id, interval_id, iv.start_s, iv.end_s
                        ));
                    }
                }
            }
            TimelineDragMode::None => {}
        }
        events
    }

    pub fn pointer_up(&mut self) {
        self.drag_mode = TimelineDragMode::None;
    }

    pub fn wheel_zoom(&mut self, wheel_y: f32) -> String {
        let factor = if wheel_y > 0.0 { 1.15 } else { 1.0 / 1.15 };
        self.pixels_per_sec = (self.pixels_per_sec * factor).clamp(24.0, 800.0);
        format!("ui.timeline.zoom:{}:{:.1}", self.id, self.pixels_per_sec)
    }

    /// Pinch-to-zoom horizontally anchored around screen `cx`, emitting `ui.timeline.zoom`.
    pub fn handle_pinch_zoom(&mut self, rect: [f32; 4], cx: f32, scale_factor: f32) -> String {
        let t_anchor = self.x_to_time(rect, cx);
        let factor = if scale_factor.is_finite() && scale_factor > 0.01 {
            scale_factor
        } else {
            1.0
        };
        self.pixels_per_sec = (self.pixels_per_sec * factor).clamp(24.0, 800.0);
        let lane_x = rect[0] + self.header_width(rect);
        self.view_start_s =
            (t_anchor - (cx - lane_x) / self.pixels_per_sec).clamp(0.0, self.duration_s);
        format!("ui.timeline.zoom:{}:{:.1}", self.id, self.pixels_per_sec)
    }

    /// Touch/inertia pan delta `(dx, dy)` in DP, emitting `ui.timeline.pan`.
    pub fn handle_touch_pan(&mut self, dx: f32, _dy: f32) -> String {
        let dt = dx / self.pixels_per_sec.max(10.0);
        self.view_start_s = (self.view_start_s - dt).clamp(0.0, self.duration_s);
        format!("ui.timeline.pan:{}:{:.3}", self.id, self.view_start_s)
    }

    /// Gamepad D-pad / face-button / shoulder navigation for the timeline canvas.
    pub fn handle_gamepad_nav(&mut self, rect: [f32; 4], action: GamepadNavAction) -> Vec<String> {
        let mut events = Vec::new();
        let step_s = self
            .snap_fps
            .filter(|&f| f > 0.5)
            .map(|f| 1.0 / f)
            .unwrap_or(0.1);
        let lane_w = (rect[2] - self.header_width(rect)).max(32.0);
        let vis_dur = lane_w / self.pixels_per_sec.max(10.0);

        match action {
            GamepadNavAction::Left => {
                self.playhead_s = self.snap_time((self.playhead_s - step_s).max(0.0));
                if self.playhead_s < self.view_start_s {
                    self.view_start_s = self.playhead_s;
                }
                events.push(format!(
                    "ui.timeline.scrub:{}:{:.3}",
                    self.id, self.playhead_s
                ));
            }
            GamepadNavAction::Right => {
                self.playhead_s = self.snap_time((self.playhead_s + step_s).min(self.duration_s));
                if self.playhead_s > self.view_start_s + vis_dur {
                    self.view_start_s = (self.playhead_s - vis_dur).max(0.0);
                }
                events.push(format!(
                    "ui.timeline.scrub:{}:{:.3}",
                    self.id, self.playhead_s
                ));
            }
            GamepadNavAction::PrevPage | GamepadNavAction::NextPage => {
                let mut key_times: Vec<f32> = Vec::new();
                fn collect_times(tracks: &[TimelineTrack], out: &mut Vec<f32>) {
                    for tr in tracks {
                        for kf in &tr.keyframes {
                            out.push(kf.time_s);
                        }
                        if !tr.collapsed && !tr.children.is_empty() {
                            collect_times(&tr.children, out);
                        }
                    }
                }
                collect_times(&self.tracks, &mut key_times);
                key_times.sort_by(f32::total_cmp);
                key_times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

                let target = if action == GamepadNavAction::PrevPage {
                    key_times
                        .iter()
                        .rfind(|&&t| t < self.playhead_s - 1e-4)
                        .copied()
                        .unwrap_or_else(|| (self.playhead_s - 1.0).max(0.0))
                } else {
                    key_times
                        .iter()
                        .find(|&&t| t > self.playhead_s + 1e-4)
                        .copied()
                        .unwrap_or_else(|| (self.playhead_s + 1.0).min(self.duration_s))
                };
                self.playhead_s = self.snap_time(target);
                if self.playhead_s < self.view_start_s {
                    self.view_start_s = self.playhead_s;
                } else if self.playhead_s > self.view_start_s + vis_dur {
                    self.view_start_s = (self.playhead_s - vis_dur).max(0.0);
                }
                events.push(format!(
                    "ui.timeline.scrub:{}:{:.3}",
                    self.id, self.playhead_s
                ));
            }
            GamepadNavAction::Up | GamepadNavAction::Down => {
                let flat_ids: Vec<String> = self
                    .flattened_tracks(rect)
                    .into_iter()
                    .map(|(tr, _, _)| tr.id.clone())
                    .collect();
                if !flat_ids.is_empty() {
                    fn find_selected_track(tracks: &[TimelineTrack]) -> Option<String> {
                        for tr in tracks {
                            if tr.keyframes.iter().any(|k| k.selected) {
                                return Some(tr.id.clone());
                            }
                            if let Some(sub) = find_selected_track(&tr.children) {
                                return Some(sub);
                            }
                        }
                        None
                    }
                    fn clear_selected(tracks: &mut [TimelineTrack]) {
                        for tr in tracks {
                            for kf in &mut tr.keyframes {
                                kf.selected = false;
                            }
                            clear_selected(&mut tr.children);
                        }
                    }
                    let cur_pos = find_selected_track(&self.tracks)
                        .and_then(|tid| flat_ids.iter().position(|id| *id == tid));
                    let next_pos = match (cur_pos, action) {
                        (Some(i), GamepadNavAction::Up) => i.saturating_sub(1),
                        (Some(i), GamepadNavAction::Down) => (i + 1).min(flat_ids.len() - 1),
                        _ => 0,
                    };
                    let target_tid = flat_ids[next_pos].clone();
                    let ph = self.playhead_s;
                    clear_selected(&mut self.tracks);
                    if let Some(tr) = Self::find_track_mut(&mut self.tracks, &target_tid) {
                        if let Some((ki, _)) =
                            tr.keyframes.iter().enumerate().min_by(|(_, a), (_, b)| {
                                (a.time_s - ph).abs().total_cmp(&(b.time_s - ph).abs())
                            })
                        {
                            tr.keyframes[ki].selected = true;
                            self.playhead_s = tr.keyframes[ki].time_s;
                            events.push(format!(
                                "ui.timeline.scrub:{}:{:.3}",
                                self.id, self.playhead_s
                            ));
                        }
                    }
                }
            }
            GamepadNavAction::Confirm => {
                events.push(format!(
                    "ui.timeline.commit:{}:{:.3}",
                    self.id, self.playhead_s
                ));
            }
            GamepadNavAction::Cancel => {
                fn clear_sel(tracks: &mut [TimelineTrack]) {
                    for tr in tracks {
                        for kf in &mut tr.keyframes {
                            kf.selected = false;
                        }
                        clear_sel(&mut tr.children);
                    }
                }
                clear_sel(&mut self.tracks);
            }
            GamepadNavAction::ZoomIn => {
                let cx = rect[0] + self.header_width(rect) + lane_w * 0.5;
                events.push(self.handle_pinch_zoom(rect, cx, 1.15));
            }
            GamepadNavAction::ZoomOut => {
                let cx = rect[0] + self.header_width(rect) + lane_w * 0.5;
                events.push(self.handle_pinch_zoom(rect, cx, 1.0 / 1.15));
            }
        }
        events
    }

    /// Emits ruler, track rows, interval bars, diamond keyframes, and playhead scrubber into `verts`.
    /// Returns text labels `(text, x, y, max_w, color, bold)` to draw via MSDF text.
    pub fn build_vector_geometry(
        &self,
        rect: [f32; 4],
        dark_theme: bool,
        verts: &mut Vec<UiVectorVertex>,
    ) -> Vec<(String, f32, f32, f32, [f32; 4], bool)> {
        self.build_vector_geometry_themed(rect, &TimelineTheme::from_dark(dark_theme), verts)
    }

    pub fn build_vector_geometry_themed(
        &self,
        rect: [f32; 4],
        theme: &TimelineTheme,
        verts: &mut Vec<UiVectorVertex>,
    ) -> Vec<(String, f32, f32, f32, [f32; 4], bool)> {
        let mut labels = Vec::new();
        let [rx, ry, rw, rh] = rect;
        let hdr_w = self.header_width(rect);
        let ruler_h = self.ruler_height();

        let bg_col = theme.bg;
        let hdr_bg = theme.header_bg;
        let row_even = theme.row_even;
        let row_odd = theme.row_odd;
        let tick_col = theme.tick;
        let txt_hi = theme.text_hi;
        let txt_dim = theme.text_dim;

        push_solid_vector_quad(verts, rect, bg_col, 0.0);
        push_solid_vector_quad(verts, [rx, ry, rw, ruler_h], hdr_bg, 0.0);
        push_solid_vector_quad(verts, [rx, ry, hdr_w, rh], hdr_bg, 0.0);

        // Time ruler ticks (adaptive step based on pixels_per_sec)
        let tick_step = if self.pixels_per_sec >= 180.0 {
            0.25
        } else if self.pixels_per_sec >= 80.0 {
            0.5
        } else {
            1.0
        };
        let mut t = (self.view_start_s / tick_step).floor() * tick_step;
        while t <= self.duration_s + 0.001 {
            let tx = self.time_to_x(rect, t);
            if tx >= rx + hdr_w && tx <= rx + rw {
                let is_major = (t - t.round()).abs() < 0.01;
                let th = if is_major { 12.0 } else { 6.0 };
                push_aa_segment(
                    verts,
                    [tx, ry + ruler_h - th],
                    [tx, ry + ruler_h],
                    0.5,
                    0.5,
                    tick_col,
                    0.0,
                );
                if is_major {
                    let unit = self
                        .time_unit
                        .as_deref()
                        .filter(|u| !u.is_empty())
                        .unwrap_or("s");
                    labels.push((
                        format!("{t:.0}{unit}"),
                        tx + 3.0,
                        ry + 5.0,
                        42.0,
                        txt_dim,
                        false,
                    ));
                }
            }
            t += tick_step;
        }

        // Visible track rows + intervals + diamond keyframes
        let flat = self.flattened_tracks(rect);
        for (ri, (tr, depth, rrect)) in flat.iter().enumerate() {
            if rrect[1] + rrect[3] > ry + rh {
                break;
            }
            let bg = if ri % 2 == 0 { row_even } else { row_odd };
            push_solid_vector_quad(
                verts,
                [rx + hdr_w, rrect[1], rw - hdr_w, rrect[3] - 1.0],
                bg,
                0.0,
            );

            // Track header accent & name
            let indent = *depth as f32 * 12.0;
            push_solid_vector_quad(
                verts,
                [rx + 4.0 + indent, rrect[1] + 5.0, 3.0, rrect[3] - 10.0],
                tr.color,
                0.0,
            );
            let arrow = if tr.children.is_empty() {
                "  "
            } else if tr.collapsed {
                "▸ "
            } else {
                "▾ "
            };
            labels.push((
                format!("{arrow}{}", tr.name),
                rx + 10.0 + indent,
                rrect[1] + 6.0,
                (hdr_w - 16.0 - indent).max(24.0),
                txt_hi,
                false,
            ));

            // Interval bars
            for iv in &tr.intervals {
                let x0 = self.time_to_x(rect, iv.start_s).max(rx + hdr_w);
                let x1 = self.time_to_x(rect, iv.end_s).min(rx + rw);
                if x1 > x0 + 2.0 {
                    let bar = [x0, rrect[1] + 4.0, (x1 - x0).max(4.0), rrect[3] - 8.0];
                    push_solid_vector_quad(verts, bar, iv.color, 0.0);
                    // Trim handle ticks
                    push_solid_vector_quad(
                        verts,
                        [bar[0], bar[1], 3.0, bar[3]],
                        [1.0, 1.0, 1.0, 0.55],
                        0.0,
                    );
                    push_solid_vector_quad(
                        verts,
                        [bar[0] + bar[2] - 3.0, bar[1], 3.0, bar[3]],
                        [1.0, 1.0, 1.0, 0.55],
                        0.0,
                    );
                    if !iv.label.is_empty() && bar[2] > 28.0 {
                        labels.push((
                            iv.label.clone(),
                            bar[0] + 6.0,
                            bar[1] + 2.0,
                            bar[2] - 10.0,
                            [1.0; 4],
                            false,
                        ));
                    }
                }
            }

            // Diamond keyframes
            let cy = rrect[1] + rrect[3] * 0.5;
            for kf in &tr.keyframes {
                let kx = self.time_to_x(rect, kf.time_s);
                if kx < rx + hdr_w || kx > rx + rw {
                    continue;
                }
                let r = 5.5f32;
                let kcol = if kf.selected {
                    [1.0, 0.85, 0.25, 1.0]
                } else {
                    tr.color
                };
                push_diamond(verts, [kx, cy], r, kcol, 0.35);
            }
        }

        // Play-range shaded bar & trim handles on ruler
        if let Some([rs, re]) = self.play_range {
            let x0 = self.time_to_x(rect, rs).max(rx + hdr_w);
            let x1 = self.time_to_x(rect, re).min(rx + rw);
            if x1 > x0 {
                push_solid_vector_quad(
                    verts,
                    [x0, ry + 2.0, x1 - x0, 6.0],
                    [0.23, 0.58, 0.96, 0.45],
                    0.0,
                );
                push_solid_vector_quad(
                    verts,
                    [x0 - 2.0, ry + 1.0, 4.0, 10.0],
                    [0.35, 0.78, 1.0, 0.95],
                    0.0,
                );
                push_solid_vector_quad(
                    verts,
                    [x1 - 2.0, ry + 1.0, 4.0, 10.0],
                    [0.35, 0.78, 1.0, 0.95],
                    0.0,
                );
            }
        }

        // Playhead line + top triangle cap
        let ph_x = self.time_to_x(rect, self.playhead_s);
        if ph_x >= rx + hdr_w && ph_x <= rx + rw {
            let ph_col = theme.playhead;
            push_solid_vector_quad(verts, [ph_x - 5.0, ry, 10.0, 12.0], ph_col, 0.4);
            push_aa_segment(verts, [ph_x, ry], [ph_x, ry + rh], 0.9, 0.6, ph_col, 0.4);
        }

        // Marquee selection box
        if let TimelineDragMode::MarqueeSelect {
            start_screen,
            cur_screen,
        } = self.drag_mode
        {
            let bx = start_screen[0].min(cur_screen[0]);
            let by = start_screen[1].min(cur_screen[1]);
            let bw = (start_screen[0] - cur_screen[0]).abs();
            let bh = (start_screen[1] - cur_screen[1]).abs();
            if bw > 2.0 && bh > 2.0 {
                push_solid_vector_quad(verts, [bx, by, bw, bh], [0.23, 0.51, 0.97, 0.16], 0.0);
                let mb = [0.32, 0.64, 1.0, 0.92];
                push_aa_segment(verts, [bx, by], [bx + bw, by], 0.8, 0.6, mb, 0.2);
                push_aa_segment(verts, [bx + bw, by], [bx + bw, by + bh], 0.8, 0.6, mb, 0.2);
                push_aa_segment(verts, [bx + bw, by + bh], [bx, by + bh], 0.8, 0.6, mb, 0.2);
                push_aa_segment(verts, [bx, by + bh], [bx, by], 0.8, 0.6, mb, 0.2);
            }
        }

        labels
    }
}

fn push_diamond(
    verts: &mut Vec<UiVectorVertex>,
    center: [f32; 2],
    r: f32,
    col: [f32; 4],
    emissive: f32,
) {
    let mk = |pos: [f32; 2]| UiVectorVertex {
        pos,
        uv: [0.5, 0.5],
        color: col,
        edge_alpha: 1.0,
        emissive,
        material_id: 0.0,
        _pad: 0.0,
    };
    let top = mk([center[0], center[1] - r]);
    let right = mk([center[0] + r, center[1]]);
    let bot = mk([center[0], center[1] + r]);
    let left = mk([center[0] - r, center[1]]);
    verts.extend_from_slice(&[top, right, bot, top, bot, left]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_ruler_honors_optional_time_unit_defaulting_to_seconds() {
        let default_json = r#"{"id":"seq","duration_s":3.0,"pixels_per_sec":100.0,"tracks":[]}"#;
        let tl_s = TimelineState::from_json_str("seq", default_json).unwrap();
        assert_eq!(tl_s.time_unit, None);
        let mut verts = Vec::new();
        let labels_s = tl_s.build_vector_geometry([0.0, 0.0, 600.0, 180.0], true, &mut verts);
        assert!(labels_s.iter().any(|l| l.0 == "0s"));
        assert!(labels_s.iter().any(|l| l.0 == "1s"));
        assert!(labels_s.iter().any(|l| l.0 == "2s"));

        let ms_json = r#"{"id":"flame","duration_s":16.67,"pixels_per_sec":72.0,"time_unit":"ms","tracks":[]}"#;
        let tl_ms = TimelineState::from_json_str("flame", ms_json).unwrap();
        assert_eq!(tl_ms.time_unit.as_deref(), Some("ms"));
        verts.clear();
        let labels_ms = tl_ms.build_vector_geometry([0.0, 0.0, 1200.0, 260.0], true, &mut verts);
        assert!(labels_ms.iter().any(|l| l.0 == "0ms"));
        assert!(labels_ms.iter().any(|l| l.0 == "1ms"));
        assert!(labels_ms.iter().any(|l| l.0 == "2ms"));
        assert!(!labels_ms.iter().any(|l| l.0 == "1s"));

        let empty_unit_json =
            r#"{"id":"seq2","duration_s":2.0,"pixels_per_sec":100.0,"time_unit":"","tracks":[]}"#;
        let tl_empty = TimelineState::from_json_str("seq2", empty_unit_json).unwrap();
        verts.clear();
        let labels_empty =
            tl_empty.build_vector_geometry([0.0, 0.0, 600.0, 180.0], false, &mut verts);
        assert!(labels_empty.iter().any(|l| l.0 == "0s"));
    }
}
