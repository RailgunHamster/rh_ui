//! Replaces early M5 prototype stub with full `rh_ui::UniversalUiRuntime` & `rh_ui::RhMotionPlayerV2`!
//! Preserves backwards-compatible wrapper API for existing `rh_gameplay_systems` / `MSystems` callers
//! while executing 100% on the production Universal UI & `.rhmotion` v2 engine.

use crate::{
    ArtboardV2, BoneV2, ConditionV2, KeyframeV2, PaintV2, PathCmdV2, RhMotionAssetV2,
    RhMotionPlayerV2, ShapeV2, StateLayerV2, StateMachineV2, StateNodeV2, TimelineClipV2, TrackV2,
    TransitionV2, UiPanelSpace, UiTemplateNode, UniversalUiRuntime,
};

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

static UI_TREE_CONSTRUCTED_PROCESS: AtomicU64 = AtomicU64::new(0);
thread_local! {
    static UI_TREE_CONSTRUCTED_THREAD: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[inline]
pub fn ui_tree_constructed_counters() -> (u64, u64) {
    (
        UI_TREE_CONSTRUCTED_PROCESS.load(Ordering::Relaxed),
        UI_TREE_CONSTRUCTED_THREAD.with(|c| c.get()),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiElementSpec {
    pub id: String,
    pub class_name: String,
    pub space: UiPanelSpace,
    pub text: Option<String>,
    pub on_click_command: Option<String>,
    pub children: Vec<UiElementSpec>,
}

impl UiElementSpec {
    fn into_template(self) -> UiTemplateNode {
        UiTemplateNode {
            tag: if self.on_click_command.is_some() {
                "Button".into()
            } else if self.text.is_some() && self.children.is_empty() {
                "Text".into()
            } else {
                "Panel".into()
            },
            id: self.id,
            classes: self
                .class_name
                .split_whitespace()
                .map(String::from)
                .collect(),
            text: self.text,
            on_click: self.on_click_command,
            space: self.space,
            children: self.children.into_iter().map(Self::into_template).collect(),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiLayoutRect {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub pointer_events: bool,
    #[serde(default)]
    pub color_rgba: [f32; 4],
    pub on_click_command: Option<String>,
}

/// Compatibility façade backed 100% by `rh_ui::UniversalUiRuntime` (zero M5 stub code!).
pub struct UiTreeRuntime {
    pub inner: UniversalUiRuntime,
    computed_rects: Vec<UiLayoutRect>,
    /// True ONLY when populated via legacy `set_root(UiElementSpec)` (for `FIX-03` legacy UiRect path);
    /// cleared when using modern `.rhui` Universal UI (`hot_reload_rhui`) so plain `RenderFrameBinV2`
    /// frames never emit ghost flat panel rectangles!
    pub legacy_rect_mode: bool,
}

impl UiTreeRuntime {
    pub fn new(viewport_w: f32, viewport_h: f32) -> Self {
        UI_TREE_CONSTRUCTED_PROCESS.fetch_add(1, Ordering::Relaxed);
        UI_TREE_CONSTRUCTED_THREAD.with(|c| c.set(c.get().saturating_add(1)));
        Self {
            inner: UniversalUiRuntime::new(viewport_w, viewport_h),
            computed_rects: Vec::new(),
            legacy_rect_mode: false,
        }
    }

    pub fn set_root(&mut self, root: UiElementSpec) {
        self.legacy_rect_mode = true;
        self.inner.set_template(root.into_template());
        self.relayout();
    }

    pub fn set_viewport(&mut self, viewport_w: f32, viewport_h: f32) {
        self.inner.set_viewport(viewport_w, viewport_h);
        self.relayout();
    }

    pub fn set_physical_viewport(&mut self, phys_w: u32, phys_h: u32, dpi_scale: f32) {
        self.inner.set_physical_viewport(phys_w, phys_h, dpi_scale);
    }

    pub fn hot_reload_css(&mut self, css_text: &str) -> u64 {
        let us = self.inner.hot_reload_rhss(css_text);
        self.sync_rects();
        us
    }

    pub fn last_reload_us(&self) -> u64 {
        self.inner.last_rhss_reload_us
    }

    pub fn computed_rects(&self) -> &[UiLayoutRect] {
        &self.computed_rects
    }

    pub fn relayout(&mut self) {
        self.inner.build_frame(0.0);
        self.sync_rects();
    }

    fn sync_rects(&mut self) {
        self.computed_rects = self
            .inner
            .last_packet()
            .nodes
            .iter()
            .map(|n| UiLayoutRect {
                id: n.id.clone(),
                x: n.rect[0],
                y: n.rect[1],
                width: n.rect[2],
                height: n.rect[3],
                pointer_events: n.pointer_events,
                color_rgba: n.color_rgba,
                on_click_command: n.on_click.clone(),
            })
            .collect();
    }

    pub fn hit_test_click(&mut self, px: f32, py: f32) -> crate::UiHitResult {
        self.inner.hit_test_click(px, py)
    }

    pub fn export_accessibility_tree(&self) -> crate::AccessibilityTreeSnapshot {
        self.inner.export_accessibility_tree()
    }

    pub fn perform_accessibility_action(
        &mut self,
        node_id: u64,
        action: crate::AccessibilityAction,
    ) -> Result<crate::AccessibilityActionResult, String> {
        let res = self.inner.perform_accessibility_action(node_id, action)?;
        self.sync_rects();
        Ok(res)
    }

    pub fn announce_live_region(&mut self, message: &str) {
        self.inner.announce_live_region(message);
    }
}

/// Legacy v1 `.rhmotion` auto-upgrader into production `RhMotionPlayerV2` (zero CPU stub!).
pub struct MotionVectorPlayer {
    pub inner: RhMotionPlayerV2,
}

impl MotionVectorPlayer {
    pub fn from_json(raw: &str) -> Result<Self, String> {
        if let Ok(v2) = RhMotionPlayerV2::from_json(raw) {
            return Ok(Self { inner: v2 });
        }
        // Auto-upgrade legacy v1 JSON seamlessly onto v2 engine
        let v: serde_json::Value =
            serde_json::from_str(raw).map_err(|e| format!("invalid .rhmotion JSON: {e}"))?;
        let name = v
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("LegacyMotion")
            .to_string();
        let dur = v.get("duration_s").and_then(|x| x.as_f64()).unwrap_or(1.0) as f32;
        let mut bones = Vec::new();
        if let Some(arr) = v.get("bones").and_then(|x| x.as_array()) {
            for b in arr {
                let ox = b
                    .get("origin")
                    .and_then(|o| o.get(0))
                    .and_then(|n| n.as_f64())
                    .unwrap_or(0.0) as f32;
                let oy = b
                    .get("origin")
                    .and_then(|o| o.get(1))
                    .and_then(|n| n.as_f64())
                    .unwrap_or(0.0) as f32;
                let ang = b
                    .get("base_angle_rad")
                    .and_then(|n| n.as_f64())
                    .unwrap_or(0.0) as f32;
                bones.push(BoneV2 {
                    name: b
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("bone")
                        .into(),
                    parent: None,
                    local_pos: [ox, oy],
                    length: 10.0,
                    rotation_deg: ang.to_degrees(),
                    scale: [1.0, 1.0],
                });
            }
        }
        let mut cmds = Vec::new();
        if let Some(arr) = v.get("vertices").and_then(|x| x.as_array()) {
            for (i, vx) in arr.iter().enumerate() {
                let px = vx
                    .get("pos")
                    .and_then(|p| p.get(0))
                    .and_then(|n| n.as_f64())
                    .unwrap_or(0.0) as f32;
                let py = vx
                    .get("pos")
                    .and_then(|p| p.get(1))
                    .and_then(|n| n.as_f64())
                    .unwrap_or(0.0) as f32;
                if i == 0 {
                    cmds.push(PathCmdV2::MoveTo { x: px, y: py });
                } else {
                    cmds.push(PathCmdV2::LineTo { x: px, y: py });
                }
            }
            if cmds.len() >= 3 {
                cmds.push(PathCmdV2::Close);
            }
        }
        let mut states = vec![StateNodeV2 {
            name: "Idle".into(),
            clip: "Idle".into(),
            speed: 1.0,
            blend_input_x: None,
            blend_points: vec![],
            on_enter_event: None,
        }];
        let mut transitions = Vec::new();
        let mut timelines = vec![TimelineClipV2 {
            name: "Idle".into(),
            duration_s: dur,
            looping: true,
            tracks: vec![TrackV2 {
                target: "bone.0.rotation".into(),
                keyframes: vec![
                    KeyframeV2 {
                        time_s: 0.0,
                        value: 0.0,
                        ease: [0.42, 0.0, 0.58, 1.0],
                    },
                    KeyframeV2 {
                        time_s: dur,
                        value: 90.0,
                        ease: [0.42, 0.0, 0.58, 1.0],
                    },
                ],
            }],
        }];
        if let Some(rules) = v.get("state_machine").and_then(|x| x.as_array()) {
            for r in rules {
                let sname = r
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("State")
                    .to_string();
                let off_deg = (r
                    .get("target_angle_offset")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(0.5) as f32)
                    .to_degrees();
                states.push(StateNodeV2 {
                    name: sname.clone(),
                    clip: sname.clone(),
                    speed: r.get("clip_speed").and_then(|x| x.as_f64()).unwrap_or(1.0) as f32,
                    blend_input_x: None,
                    blend_points: vec![],
                    on_enter_event: None,
                });
                timelines.push(TimelineClipV2 {
                    name: sname.clone(),
                    duration_s: dur,
                    looping: true,
                    tracks: vec![TrackV2 {
                        target: "bone.0.rotation".into(),
                        keyframes: vec![
                            KeyframeV2 {
                                time_s: 0.0,
                                value: off_deg,
                                ease: [0.42, 0.0, 0.58, 1.0],
                            },
                            KeyframeV2 {
                                time_s: dur,
                                value: off_deg + 90.0,
                                ease: [0.42, 0.0, 0.58, 1.0],
                            },
                        ],
                    }],
                });
                if let Some(bp) = r.get("bool_param").and_then(|x| x.as_str()) {
                    transitions.push(TransitionV2 {
                        from: "*".into(),
                        to: sname,
                        duration_s: 0.05,
                        conditions: vec![ConditionV2 {
                            input: bp.into(),
                            op: "==".into(),
                            float_val: 0.0,
                            bool_val: true,
                        }],
                        emit_event: None,
                    });
                }
            }
        }
        let asset = RhMotionAssetV2 {
            schema_version: 2,
            name,
            artboard: ArtboardV2 {
                name: "Main".into(),
                width: 100.0,
                height: 100.0,
                background: [0.0; 4],
            },
            bones,
            constraints: vec![],
            shapes: vec![ShapeV2 {
                id: "legacy_path".into(),
                bone_index: Some(0),
                commands: cmds,
                fill: PaintV2::Solid {
                    color: [1.0, 1.0, 1.0, 1.0],
                },
                stroke: None,
                clip_path_id: None,
                emissive: 0.0,
                ui_material: None,
                material_params: [0.0; 8],
            }],
            meshes: vec![],
            text_slots: vec![],
            image_slots: vec![],
            timelines,
            state_machine: Some(StateMachineV2 {
                name: "LegacySM".into(),
                inputs: vec![],
                layers: vec![StateLayerV2 {
                    name: "Base".into(),
                    blend_mode: "Override".into(),
                    weight: 1.0,
                    entry_state: "Idle".into(),
                    states,
                    transitions,
                }],
            }),
        };
        Ok(Self {
            inner: RhMotionPlayerV2::from_asset(asset),
        })
    }

    pub fn set_bool(&mut self, name: &str, v: bool) {
        self.inner.set_bool(name, v);
    }

    pub fn set_float(&mut self, name: &str, v: f32) {
        self.inner.set_float(name, v);
    }

    pub fn fire_trigger(&mut self, name: &str) {
        self.inner.fire_trigger(name);
    }

    pub fn active_state(&self) -> &str {
        self.inner.active_state(0)
    }

    pub fn step_and_deform(&mut self, dt: f32) -> Vec<[f32; 2]> {
        let (verts, _) = self.inner.step_and_build_geometry(
            dt,
            [0.0, 0.0, 100.0, 100.0],
            crate::math::Mat4::IDENTITY.cols,
        );
        if verts.is_empty() {
            let poses = self.inner.solve_skeleton(&HashMap::new());
            poses.into_iter().map(|p| p.pos).collect()
        } else {
            verts.into_iter().map(|v| v.pos).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_tree_css_hot_reload_under_50ms_and_input_blocks_3d() {
        let mut ui = UiTreeRuntime::new(1280.0, 720.0);
        ui.set_root(UiElementSpec {
            id: "hud_root".into(),
            class_name: "hud".into(),
            space: UiPanelSpace::ScreenHud2D,
            text: None,
            on_click_command: None,
            children: vec![UiElementSpec {
                id: "btn_relay".into(),
                class_name: "action_btn".into(),
                space: UiPanelSpace::ScreenHud2D,
                text: Some("开启继电器".into()),
                on_click_command: Some("game.activate_relay".into()),
                children: vec![],
            }],
        });

        let reload1_us = ui.hot_reload_css(".hud { width: 400px; height: 120px; padding: 10px; pointer-events: none; } .action_btn { width: 180px; height: 48px; }");
        assert!(
            reload1_us < 50_000,
            "CSS hot-reload must be <50ms, got {reload1_us}us"
        );
        let hit_btn = ui.hit_test_click(50.0, 30.0);
        assert!(hit_btn.blocked_3d_scene);
        assert_eq!(
            hit_btn.dispatched_command.as_deref(),
            Some("game.activate_relay")
        );

        let hit_3d = ui.hit_test_click(350.0, 30.0);
        assert!(!hit_3d.blocked_3d_scene);

        let reload2_us = ui.hot_reload_css(".hud { width: 400px; height: 120px; padding: 10px; pointer-events: none; } .action_btn { width: 360px; height: 48px; }");
        assert!(reload2_us < 50_000);
        assert!(ui.hit_test_click(350.0, 30.0).blocked_3d_scene);
    }
}
