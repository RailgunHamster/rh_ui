//! RHEngine `.rhmotion` v2 — Rive-Inspired Plain-Text Vector, 2D Skeleton/IK/Constraints,
//! Skinned Mesh, Cubic-Bézier Timeline, Multi-Layer Blended State Machine, SVG Importer,
//! and Native GPU Vector Tessellation / Rasterization Geometry Generator.

use crate::style::parse_css_color;
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, Serialize, Deserialize)]
pub struct UiVectorVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    /// Signed edge distance factor (`1.0` interior, `0.0` outer AA feather edge) for analytical AA!
    pub edge_alpha: f32,
    pub emissive: f32,
    pub material_id: f32,
    pub _pad: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiVectorBatch {
    pub first_vertex: u32,
    pub vertex_count: u32,
    pub clip_rect: [f32; 4],
    pub material_name: Option<String>,
    pub material_params: [f32; 8],
    pub blend_additive: bool,
    pub transform: [[f32; 4]; 4],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtboardV2 {
    pub name: String,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub background: [f32; 4],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "cmd")]
pub enum PathCmdV2 {
    MoveTo {
        x: f32,
        y: f32,
    },
    LineTo {
        x: f32,
        y: f32,
    },
    QuadTo {
        cx: f32,
        cy: f32,
        x: f32,
        y: f32,
    },
    CubicTo {
        c1x: f32,
        c1y: f32,
        c2x: f32,
        c2y: f32,
        x: f32,
        y: f32,
    },
    Close,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum PaintV2 {
    None,
    Solid {
        color: [f32; 4],
    },
    LinearGradient {
        start: [f32; 2],
        end: [f32; 2],
        color0: [f32; 4],
        color1: [f32; 4],
    },
    RadialGradient {
        center: [f32; 2],
        radius: f32,
        color0: [f32; 4],
        color1: [f32; 4],
    },
}

impl Default for PaintV2 {
    fn default() -> Self {
        Self::Solid {
            color: [1.0, 1.0, 1.0, 1.0],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StrokeStyleV2 {
    pub paint: PaintV2,
    pub width: f32,
    #[serde(default = "default_cap")]
    pub cap: String, // butt | round | square
    #[serde(default = "default_join")]
    pub join: String, // miter | round | bevel
    #[serde(default)]
    pub dash: Vec<f32>,
    #[serde(default)]
    pub trim_start: f32, // [0..1]
    #[serde(default = "default_one")]
    pub trim_end: f32, // [0..1]
    #[serde(default)]
    pub trim_offset: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShapeV2 {
    pub id: String,
    #[serde(default)]
    pub bone_index: Option<usize>,
    pub commands: Vec<PathCmdV2>,
    #[serde(default)]
    pub fill: PaintV2,
    #[serde(default)]
    pub stroke: Option<StrokeStyleV2>,
    #[serde(default)]
    pub clip_path_id: Option<String>,
    #[serde(default)]
    pub emissive: f32,
    #[serde(default)]
    pub ui_material: Option<String>,
    #[serde(default)]
    pub material_params: [f32; 8],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeshVertexV2 {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub bones: [u16; 4],
    pub weights: [f32; 4],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkinnedMeshV2 {
    pub id: String,
    pub vertices: Vec<MeshVertexV2>,
    pub indices: Vec<u32>,
    #[serde(default)]
    pub fill: PaintV2,
    #[serde(default)]
    pub emissive: f32,
    #[serde(default)]
    pub ui_material: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoneV2 {
    pub name: String,
    pub parent: Option<usize>,
    pub local_pos: [f32; 2],
    pub length: f32,
    pub rotation_deg: f32,
    #[serde(default = "default_scale_one")]
    pub scale: [f32; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ConstraintV2 {
    TwoBoneIk {
        upper_bone: usize,
        lower_bone: usize,
        target: [f32; 2],
        #[serde(default)]
        invert_bend: bool,
        #[serde(default = "default_one")]
        mix: f32,
    },
    Distance {
        bone: usize,
        anchor: [f32; 2],
        distance: f32,
        #[serde(default = "default_one")]
        mix: f32,
    },
    Rotation {
        bone: usize,
        source_bone: usize,
        ratio: f32,
        #[serde(default = "default_one")]
        mix: f32,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeyframeV2 {
    pub time_s: f32,
    pub value: f32,
    /// Cubic Bézier easing control points `(x1, y1, x2, y2)` (default ease-in-out `[0.42, 0.0, 0.58, 1.0]`).
    #[serde(default = "default_ease")]
    pub ease: [f32; 4],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackV2 {
    /// e.g. `bone.0.rotation`, `bone.0.scale`, `bone.1.x`, `shape.ring.trim_end`, `shape.ring.emissive`, `artboard.scale`, `ik.0.x`, `ik.0.y`
    pub target: String,
    pub keyframes: Vec<KeyframeV2>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimelineClipV2 {
    pub name: String,
    pub duration_s: f32,
    #[serde(default = "default_true")]
    pub looping: bool,
    pub tracks: Vec<TrackV2>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum StateInputDefV2 {
    Bool { name: String, default: bool },
    Float { name: String, default: f32 },
    Trigger { name: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConditionV2 {
    pub input: String,
    pub op: String, // "==" | "!=" | ">=" | "<=" | ">" | "<" | "triggered"
    #[serde(default)]
    pub float_val: f32,
    #[serde(default)]
    pub bool_val: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransitionV2 {
    pub from: String, // "*" for AnyState
    pub to: String,
    pub duration_s: f32,
    #[serde(default)]
    pub conditions: Vec<ConditionV2>,
    #[serde(default)]
    pub emit_event: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlendSpacePointV2 {
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    pub clip: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StateNodeV2 {
    pub name: String,
    #[serde(default)]
    pub clip: String,
    #[serde(default = "default_one")]
    pub speed: f32,
    #[serde(default)]
    pub blend_input_x: Option<String>,
    #[serde(default)]
    pub blend_points: Vec<BlendSpacePointV2>,
    #[serde(default)]
    pub on_enter_event: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StateLayerV2 {
    pub name: String,
    #[serde(default = "default_override")]
    pub blend_mode: String, // "Override" | "Additive"
    #[serde(default = "default_one")]
    pub weight: f32,
    pub entry_state: String,
    pub states: Vec<StateNodeV2>,
    pub transitions: Vec<TransitionV2>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StateMachineV2 {
    pub name: String,
    #[serde(default)]
    pub inputs: Vec<StateInputDefV2>,
    pub layers: Vec<StateLayerV2>,
}

fn default_slot_max_width() -> f32 {
    160.0
}
fn default_slot_font_size() -> f32 {
    16.0
}
fn default_slot_color() -> [f32; 4] {
    [1.0, 1.0, 1.0, 1.0]
}
fn default_slot_size() -> [f32; 2] {
    [48.0, 48.0]
}
fn default_slot_align() -> String {
    "center".to_string()
}

/// First-class bone-attached dynamic MSDF text slot inside `.rhmotion` v2 (`L10N-02` / `G-L10N-02`).
/// Keeps stylized drawn frames language-neutral while binding live localized text, auto-fit & optional UI material.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextSlotV2 {
    pub name: String,
    #[serde(default)]
    pub bone_index: Option<usize>,
    #[serde(default)]
    pub local_pos: [f32; 2],
    #[serde(default = "default_slot_max_width")]
    pub max_width: f32,
    #[serde(default = "default_slot_font_size")]
    pub font_size: f32,
    #[serde(default)]
    pub loc_key: Option<String>,
    #[serde(default)]
    pub loc_args: Option<String>,
    #[serde(default)]
    pub fallback_text: String,
    #[serde(default)]
    pub text_fit: String, // "none" | "compact-fallback" | "shrink" | "ellipsis"
    #[serde(default = "default_slot_align")]
    pub text_align: String,
    #[serde(default = "default_slot_color")]
    pub color: [f32; 4],
    #[serde(default)]
    pub outline_color: [f32; 4],
    #[serde(default)]
    pub outline_width: f32,
    #[serde(default)]
    pub emissive: f32,
    #[serde(default)]
    pub ui_material: Option<String>,
}

/// First-class bone-attached localized image slot inside `.rhmotion` v2 (`L10N-02` / `G-L10N-02`).
/// Bound to a `LocaleAssetRedirector` logical key with explicit `rtl_flip` control.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImageSlotV2 {
    pub name: String,
    #[serde(default)]
    pub bone_index: Option<usize>,
    #[serde(default)]
    pub local_pos: [f32; 2],
    #[serde(default = "default_slot_size")]
    pub size: [f32; 2],
    #[serde(default)]
    pub loc_asset: Option<String>,
    #[serde(default)]
    pub fallback_asset: String,
    #[serde(default = "default_true")]
    pub rtl_flip: bool,
}

/// Evaluated screen-space geometry for a bone-attached `.rhmotion` v2 `TextSlotV2`.
#[derive(Clone, Debug)]
pub struct EvaluatedTextSlotV2 {
    pub slot: TextSlotV2,
    pub screen_center: [f32; 2],
    pub scaled_max_width: f32,
    pub scaled_font_size: f32,
    pub rot_rad: f32,
    pub scale: [f32; 2],
}

/// Evaluated screen-space geometry for a bone-attached `.rhmotion` v2 `ImageSlotV2`.
#[derive(Clone, Debug)]
pub struct EvaluatedImageSlotV2 {
    pub slot: ImageSlotV2,
    pub screen_rect: [f32; 4],
    pub rot_rad: f32,
}

/// Complete plain-text `.rhmotion` v2 Asset (AI & Git friendly, zero proprietary binary black box).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RhMotionAssetV2 {
    pub schema_version: u32,
    pub name: String,
    pub artboard: ArtboardV2,
    #[serde(default)]
    pub bones: Vec<BoneV2>,
    #[serde(default)]
    pub constraints: Vec<ConstraintV2>,
    #[serde(default)]
    pub shapes: Vec<ShapeV2>,
    #[serde(default)]
    pub meshes: Vec<SkinnedMeshV2>,
    #[serde(default)]
    pub text_slots: Vec<TextSlotV2>,
    #[serde(default)]
    pub image_slots: Vec<ImageSlotV2>,
    #[serde(default)]
    pub timelines: Vec<TimelineClipV2>,
    #[serde(default)]
    pub state_machine: Option<StateMachineV2>,
}

#[derive(Clone, Debug)]
struct LayerRuntime {
    current_state: String,
    current_time: f32,
    prev_state: Option<String>,
    prev_time: f32,
    blend_elapsed: f32,
    blend_duration: f32,
    /// Snapshot of animated properties at interruption time so mid-flight interruptions NEVER pop!
    interrupted_snapshot: HashMap<String, f32>,
}

#[derive(Clone, Copy, Debug)]
pub struct WorldBonePose {
    pub pos: [f32; 2],
    pub rot_rad: f32,
    pub scale: [f32; 2],
}

/// Runtime player for `.rhmotion` v2: solves multi-layer blended state machines, 2-bone IK/constraints,
/// skinned meshes, cubic-Bézier timelines, emits C# `[GameCommand]` events, and tessellates AA GPU geometry!
pub struct RhMotionPlayerV2 {
    pub asset: RhMotionAssetV2,
    bool_inputs: HashMap<String, bool>,
    float_inputs: HashMap<String, f32>,
    triggers: HashMap<String, bool>,
    layers: Vec<LayerRuntime>,
    last_props: HashMap<String, f32>,
    pub pending_events: Vec<String>,
    pub total_time_s: f32,
}

impl RhMotionPlayerV2 {
    pub fn from_asset(asset: RhMotionAssetV2) -> Self {
        let mut bool_inputs = HashMap::new();
        let mut float_inputs = HashMap::new();
        let mut layers = Vec::new();
        if let Some(ref sm) = asset.state_machine {
            for inp in &sm.inputs {
                match inp {
                    StateInputDefV2::Bool { name, default } => {
                        bool_inputs.insert(name.clone(), *default);
                    }
                    StateInputDefV2::Float { name, default } => {
                        float_inputs.insert(name.clone(), *default);
                    }
                    StateInputDefV2::Trigger { .. } => {}
                }
            }
            for l in &sm.layers {
                layers.push(LayerRuntime {
                    current_state: l.entry_state.clone(),
                    current_time: 0.0,
                    prev_state: None,
                    prev_time: 0.0,
                    blend_elapsed: 0.0,
                    blend_duration: 0.0,
                    interrupted_snapshot: HashMap::new(),
                });
            }
        }
        Self {
            asset,
            bool_inputs,
            float_inputs,
            triggers: HashMap::new(),
            layers,
            last_props: HashMap::new(),
            pending_events: Vec::new(),
            total_time_s: 0.0,
        }
    }

    pub fn from_json(raw: &str) -> Result<Self, String> {
        let asset: RhMotionAssetV2 =
            serde_json::from_str(raw).map_err(|e| format!("invalid .rhmotion v2 JSON: {e}"))?;
        Ok(Self::from_asset(asset))
    }

    pub fn set_bool(&mut self, name: &str, v: bool) {
        self.bool_inputs.insert(name.to_string(), v);
    }

    pub fn set_float(&mut self, name: &str, v: f32) {
        self.float_inputs.insert(name.to_string(), v);
    }

    pub fn fire_trigger(&mut self, name: &str) {
        self.triggers.insert(name.to_string(), true);
    }

    pub fn active_state(&self, layer_idx: usize) -> &str {
        self.layers
            .get(layer_idx)
            .map(|l| l.current_state.as_str())
            .unwrap_or("Default")
    }

    pub fn drain_events(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_events)
    }

    /// Returns `true` when this `.rhmotion` player has active keyframe playback, transitions, or triggers.
    /// Static SVG logos/emblems imported with 0 keyframed tracks return `false` so parent Retainers stay cached!
    pub fn is_animating(&self) -> bool {
        if !self.triggers.is_empty() || self.layers.iter().any(|l| l.prev_state.is_some()) {
            return true;
        }
        let has_keyframed = self
            .asset
            .timelines
            .iter()
            .any(|c| c.duration_s > 1e-4 && c.tracks.iter().any(|t| t.keyframes.len() > 1));
        if !has_keyframed {
            return false;
        }
        if self.asset.state_machine.is_none() {
            if let Some(clip) = self.asset.timelines.first() {
                return clip.looping || self.total_time_s < clip.duration_s;
            }
            return false;
        }
        true
    }

    pub fn static_state_signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.asset.name.hash(&mut h);
        for l in &self.layers {
            l.current_state.hash(&mut h);
        }
        for (k, v) in &self.bool_inputs {
            k.hash(&mut h);
            v.hash(&mut h);
        }
        for (k, v) in &self.float_inputs {
            k.hash(&mut h);
            v.to_bits().hash(&mut h);
        }
        h.finish()
    }

    /// Advances all state machine layers, computes smooth interruption-safe blended properties,
    /// solves 2D skeleton + 2-Bone IK + constraints, and emits anti-aliased GPU triangles!
    pub fn step_and_build_geometry(
        &mut self,
        dt: f32,
        dst_rect: [f32; 4],
        world_transform: [[f32; 4]; 4],
    ) -> (Vec<UiVectorVertex>, Vec<UiVectorBatch>) {
        self.total_time_s += dt.max(0.0);
        let props = self.step_state_machine(dt.max(0.0));
        self.last_props = props.clone();
        let poses = self.solve_skeleton(&props);
        self.tessellate_to_gpu(&props, &poses, dst_rect, world_transform)
    }

    /// Evaluates bone-attached `TextSlotV2` and `ImageSlotV2` positions in screen space using the
    /// most recently solved skeleton pose (`L10N-02` / `G-L10N-02`).
    pub fn evaluate_slots(
        &self,
        dst_rect: [f32; 4],
    ) -> (Vec<EvaluatedTextSlotV2>, Vec<EvaluatedImageSlotV2>) {
        if self.asset.text_slots.is_empty() && self.asset.image_slots.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let poses = self.solve_skeleton(&self.last_props);
        let ab_w = self.asset.artboard.width.max(1.0);
        let ab_h = self.asset.artboard.height.max(1.0);
        let ab_scale = self
            .last_props
            .get("artboard.scale")
            .copied()
            .unwrap_or(1.0);
        let sx = (dst_rect[2] / ab_w) * ab_scale;
        let sy = (dst_rect[3] / ab_h) * ab_scale;
        let ox = dst_rect[0] + dst_rect[2] * 0.5 * (1.0 - ab_scale);
        let oy = dst_rect[1] + dst_rect[3] * 0.5 * (1.0 - ab_scale);
        let to_screen = |p: [f32; 2]| -> [f32; 2] { [ox + p[0] * sx, oy + p[1] * sy] };

        let mut text_out = Vec::with_capacity(self.asset.text_slots.len());
        for ts in &self.asset.text_slots {
            let (art_pt, rot_rad, bscale) =
                if let Some(pose) = ts.bone_index.and_then(|bi| poses.get(bi)) {
                    (
                        apply_bone_transform(ts.local_pos, pose),
                        pose.rot_rad,
                        pose.scale,
                    )
                } else {
                    (ts.local_pos, 0.0, [1.0, 1.0])
                };
            let sc = to_screen(art_pt);
            let uni = ((sx.abs() + sy.abs()) * 0.5 * ((bscale[0].abs() + bscale[1].abs()) * 0.5))
                .max(0.25);
            text_out.push(EvaluatedTextSlotV2 {
                slot: ts.clone(),
                screen_center: sc,
                scaled_max_width: (ts.max_width * sx.abs() * bscale[0].abs()).max(16.0),
                scaled_font_size: (ts.font_size * uni).clamp(8.0, 96.0),
                rot_rad,
                scale: [bscale[0], bscale[1]],
            });
        }

        let mut img_out = Vec::with_capacity(self.asset.image_slots.len());
        for is in &self.asset.image_slots {
            let (art_pt, rot_rad, bscale) =
                if let Some(pose) = is.bone_index.and_then(|bi| poses.get(bi)) {
                    (
                        apply_bone_transform(is.local_pos, pose),
                        pose.rot_rad,
                        pose.scale,
                    )
                } else {
                    (is.local_pos, 0.0, [1.0, 1.0])
                };
            let sc = to_screen(art_pt);
            let w = (is.size[0] * sx.abs() * bscale[0].abs()).max(4.0);
            let h = (is.size[1] * sy.abs() * bscale[1].abs()).max(4.0);
            img_out.push(EvaluatedImageSlotV2 {
                slot: is.clone(),
                screen_rect: [sc[0] - w * 0.5, sc[1] - h * 0.5, w, h],
                rot_rad,
            });
        }

        (text_out, img_out)
    }

    fn step_state_machine(&mut self, dt: f32) -> HashMap<String, f32> {
        let mut blended: HashMap<String, f32> = HashMap::new();
        let Some(sm) = self.asset.state_machine.clone() else {
            if let Some(clip) = self.asset.timelines.first() {
                let t = if clip.looping && clip.duration_s > 1e-4 {
                    self.total_time_s % clip.duration_s
                } else {
                    self.total_time_s.min(clip.duration_s)
                };
                sample_clip_into(clip, t, 1.0, false, &mut blended);
            }
            return blended;
        };

        for (li, layer) in sm.layers.iter().enumerate() {
            let rt = &mut self.layers[li];
            // Check transitions
            let mut chosen: Option<&TransitionV2> = None;
            for tr in &layer.transitions {
                if tr.from != "*" && tr.from != rt.current_state {
                    continue;
                }
                if tr.to == rt.current_state {
                    continue;
                }
                let ok = tr.conditions.iter().all(|c| match c.op.as_str() {
                    "triggered" => *self.triggers.get(&c.input).unwrap_or(&false),
                    "==" | "eq" => {
                        if let Some(&b) = self.bool_inputs.get(&c.input) {
                            b == c.bool_val
                        } else {
                            (*self.float_inputs.get(&c.input).unwrap_or(&0.0) - c.float_val).abs()
                                < 1e-4
                        }
                    }
                    "!=" | "ne" => {
                        if let Some(&b) = self.bool_inputs.get(&c.input) {
                            b != c.bool_val
                        } else {
                            (*self.float_inputs.get(&c.input).unwrap_or(&0.0) - c.float_val).abs()
                                >= 1e-4
                        }
                    }
                    ">=" => *self.float_inputs.get(&c.input).unwrap_or(&0.0) >= c.float_val,
                    "<=" => *self.float_inputs.get(&c.input).unwrap_or(&0.0) <= c.float_val,
                    ">" => *self.float_inputs.get(&c.input).unwrap_or(&0.0) > c.float_val,
                    "<" => *self.float_inputs.get(&c.input).unwrap_or(&0.0) < c.float_val,
                    _ => false,
                });
                if ok {
                    chosen = Some(tr);
                    break;
                }
            }

            if let Some(tr) = chosen {
                // Capture exact current property pose for interruption-safe smooth crossfade!
                rt.interrupted_snapshot = self.last_props.clone();
                rt.prev_state = Some(rt.current_state.clone());
                rt.prev_time = rt.current_time;
                rt.current_state = tr.to.clone();
                rt.current_time = 0.0;
                rt.blend_elapsed = 0.0;
                rt.blend_duration = tr.duration_s.max(0.0);
                if let Some(ref ev) = tr.emit_event {
                    self.pending_events.push(ev.clone());
                }
                if let Some(st) = layer.states.iter().find(|s| s.name == rt.current_state) {
                    if let Some(ref ev) = st.on_enter_event {
                        self.pending_events.push(ev.clone());
                    }
                }
            }

            // Advance clocks
            let cur_node = layer.states.iter().find(|s| s.name == rt.current_state);
            let speed = cur_node.map(|s| s.speed).unwrap_or(1.0);
            rt.current_time += dt * speed;
            rt.prev_time += dt;
            if rt.blend_duration > 0.0 {
                rt.blend_elapsed += dt;
                if rt.blend_elapsed >= rt.blend_duration {
                    rt.prev_state = None;
                    rt.blend_duration = 0.0;
                    rt.interrupted_snapshot.clear();
                }
            }

            // Evaluate current state properties (supporting 1D BlendSpace!)
            let mut cur_props = HashMap::new();
            if let Some(node) = cur_node {
                eval_state_node(
                    &self.asset.timelines,
                    &self.float_inputs,
                    node,
                    rt.current_time,
                    &mut cur_props,
                );
            }

            // Smooth crossfade if transitioning
            let mut layer_props = cur_props;
            if rt.blend_duration > 1e-4 {
                let alpha = smoothstep((rt.blend_elapsed / rt.blend_duration).clamp(0.0, 1.0));
                if !rt.interrupted_snapshot.is_empty() {
                    for (k, &old_v) in &rt.interrupted_snapshot {
                        let new_v = layer_props.get(k).copied().unwrap_or(old_v);
                        layer_props.insert(k.clone(), old_v + (new_v - old_v) * alpha);
                    }
                } else if let Some(ref ps_name) = rt.prev_state {
                    if let Some(pnode) = layer.states.iter().find(|s| s.name == *ps_name) {
                        let mut prev_props = HashMap::new();
                        eval_state_node(
                            &self.asset.timelines,
                            &self.float_inputs,
                            pnode,
                            rt.prev_time,
                            &mut prev_props,
                        );
                        for (k, old_v) in prev_props {
                            let new_v = layer_props.get(&k).copied().unwrap_or(old_v);
                            layer_props.insert(k, old_v + (new_v - old_v) * alpha);
                        }
                    }
                }
            }

            let is_additive = layer.blend_mode.eq_ignore_ascii_case("Additive");
            let w = layer.weight.clamp(0.0, 1.0);
            for (k, v) in layer_props {
                if is_additive {
                    *blended.entry(k).or_insert(0.0) += v * w;
                } else {
                    let base = blended.get(&k).copied().unwrap_or(0.0);
                    blended.insert(k, base * (1.0 - w) + v * w);
                }
            }
        }
        self.triggers.clear();
        blended
    }

    pub fn solve_skeleton(&self, props: &HashMap<String, f32>) -> Vec<WorldBonePose> {
        let mut local_bones = self.asset.bones.clone();
        for (i, b) in local_bones.iter_mut().enumerate() {
            if let Some(&v) = props
                .get(&format!("bone.{i}.rotation"))
                .or_else(|| props.get(&format!("bone.{i}.rotation_deg")))
                .or_else(|| props.get(&format!("bone.{}.rotation", b.name)))
                .or_else(|| props.get(&format!("bone.{}.rotation_deg", b.name)))
            {
                b.rotation_deg = v;
            }
            if let Some(&v) = props.get(&format!("bone.{i}.x")) {
                b.local_pos[0] = v;
            }
            if let Some(&v) = props.get(&format!("bone.{i}.y")) {
                b.local_pos[1] = v;
            }
            if let Some(&v) = props.get(&format!("bone.{i}.scale")) {
                b.scale = [v, v];
            }
        }

        // Apply Rotation constraints on local angles first
        for c in &self.asset.constraints {
            if let ConstraintV2::Rotation {
                bone,
                source_bone,
                ratio,
                mix,
            } = *c
            {
                if bone < local_bones.len() && source_bone < local_bones.len() {
                    let src_deg = local_bones[source_bone].rotation_deg * ratio;
                    local_bones[bone].rotation_deg =
                        local_bones[bone].rotation_deg * (1.0 - mix) + src_deg * mix;
                }
            }
        }

        let mut world = compute_fk(&local_bones);

        // Apply Analytical 2-Bone IK & Distance constraints
        for (ci, c) in self.asset.constraints.iter().enumerate() {
            match *c {
                ConstraintV2::TwoBoneIk {
                    upper_bone,
                    lower_bone,
                    mut target,
                    invert_bend,
                    mix,
                } => {
                    if let Some(&tx) = props.get(&format!("ik.{ci}.x")) {
                        target[0] = tx;
                    }
                    if let Some(&ty) = props.get(&format!("ik.{ci}.y")) {
                        target[1] = ty;
                    }
                    if upper_bone < local_bones.len() && lower_bone < local_bones.len() {
                        let root_pos = world[upper_bone].pos;
                        let l1 = local_bones[upper_bone].length.max(1.0);
                        let l2 = local_bones[lower_bone].length.max(1.0);
                        let dx = target[0] - root_pos[0];
                        let dy = target[1] - root_pos[1];
                        let dist = dx.hypot(dy).clamp((l1 - l2).abs() + 0.01, l1 + l2 - 0.01);
                        let base_ang = dy.atan2(dx);
                        let cos_a = ((l1 * l1 + dist * dist - l2 * l2) / (2.0 * l1 * dist))
                            .clamp(-1.0, 1.0);
                        let cos_b =
                            ((l1 * l1 + l2 * l2 - dist * dist) / (2.0 * l1 * l2)).clamp(-1.0, 1.0);
                        let sign = if invert_bend { -1.0 } else { 1.0 };
                        let upper_world = base_ang - sign * cos_a.acos();
                        let lower_local = sign * (std::f32::consts::PI - cos_b.acos());
                        let parent_rot = local_bones[upper_bone]
                            .parent
                            .and_then(|p| world.get(p))
                            .map(|w| w.rot_rad)
                            .unwrap_or(0.0);
                        let upper_local_deg = (upper_world - parent_rot).to_degrees();
                        let lower_local_deg = lower_local.to_degrees();
                        local_bones[upper_bone].rotation_deg = local_bones[upper_bone].rotation_deg
                            * (1.0 - mix)
                            + upper_local_deg * mix;
                        local_bones[lower_bone].rotation_deg = local_bones[lower_bone].rotation_deg
                            * (1.0 - mix)
                            + lower_local_deg * mix;
                        world = compute_fk(&local_bones);
                    }
                }
                ConstraintV2::Distance {
                    bone,
                    anchor,
                    distance,
                    mix,
                } => {
                    if bone < world.len() {
                        let dx = world[bone].pos[0] - anchor[0];
                        let dy = world[bone].pos[1] - anchor[1];
                        let d = dx.hypot(dy).max(1e-4);
                        let goal = [anchor[0] + dx / d * distance, anchor[1] + dy / d * distance];
                        world[bone].pos[0] = world[bone].pos[0] * (1.0 - mix) + goal[0] * mix;
                        world[bone].pos[1] = world[bone].pos[1] * (1.0 - mix) + goal[1] * mix;
                    }
                }
                ConstraintV2::Rotation { .. } => {}
            }
        }
        world
    }

    fn tessellate_to_gpu(
        &self,
        props: &HashMap<String, f32>,
        poses: &[WorldBonePose],
        dst_rect: [f32; 4],
        world_transform: [[f32; 4]; 4],
    ) -> (Vec<UiVectorVertex>, Vec<UiVectorBatch>) {
        let ab_w = self.asset.artboard.width.max(1.0);
        let ab_h = self.asset.artboard.height.max(1.0);
        let ab_scale = props.get("artboard.scale").copied().unwrap_or(1.0);
        let sx = (dst_rect[2] / ab_w) * ab_scale;
        let sy = (dst_rect[3] / ab_h) * ab_scale;
        let ox = dst_rect[0] + dst_rect[2] * 0.5 * (1.0 - ab_scale);
        let oy = dst_rect[1] + dst_rect[3] * 0.5 * (1.0 - ab_scale);

        let to_screen = |p: [f32; 2]| -> [f32; 2] { [ox + p[0] * sx, oy + p[1] * sy] };
        let to_uv = |p: [f32; 2]| -> [f32; 2] { [p[0] / ab_w, p[1] / ab_h] };

        let mut verts: Vec<UiVectorVertex> = Vec::new();
        let mut batches: Vec<UiVectorBatch> = Vec::new();

        // 1. Skinned Meshes (multi-bone linear blend skinning!)
        for mesh in &self.asset.meshes {
            let start = verts.len() as u32;
            let mut deformed = Vec::with_capacity(mesh.vertices.len());
            for mv in &mesh.vertices {
                let mut acc = [0.0f32; 2];
                let mut w_sum = 0.0f32;
                for k in 0..4 {
                    let w = mv.weights[k];
                    if w <= 1e-4 {
                        continue;
                    }
                    let bi = mv.bones[k] as usize;
                    let bp = if let Some(pose) = poses.get(bi) {
                        apply_bone_transform(mv.pos, pose)
                    } else {
                        mv.pos
                    };
                    acc[0] += bp[0] * w;
                    acc[1] += bp[1] * w;
                    w_sum += w;
                }
                let p = if w_sum > 1e-4 {
                    [acc[0] / w_sum, acc[1] / w_sum]
                } else {
                    mv.pos
                };
                deformed.push((p, mv.uv));
            }
            for tri in mesh.indices.chunks_exact(3) {
                for &idx in tri {
                    if let Some(&(p, uv)) = deformed.get(idx as usize) {
                        let col = eval_paint(&mesh.fill, p);
                        verts.push(UiVectorVertex {
                            pos: to_screen(p),
                            uv,
                            color: col,
                            edge_alpha: 1.0,
                            emissive: mesh.emissive,
                            material_id: material_name_to_id(mesh.ui_material.as_deref()),
                            _pad: 0.0,
                        });
                    }
                }
            }
            // Emit analytical 1.35px outer AA feather fringe along all SkinnedMesh boundary edges!
            {
                let mut edge_counts: HashMap<(u32, u32), (usize, (u32, u32))> = HashMap::new();
                for tri in mesh.indices.chunks_exact(3) {
                    let [i0, i1, i2] = [tri[0], tri[1], tri[2]];
                    for (a, b) in [(i0, i1), (i1, i2), (i2, i0)] {
                        let key = if a < b { (a, b) } else { (b, a) };
                        let e = edge_counts.entry(key).or_insert((0, (a, b)));
                        e.0 += 1;
                    }
                }
                let mat_id = material_name_to_id(mesh.ui_material.as_deref());
                let feather_px = 1.35f32;
                // Compute signed mesh area in screen space to orient outward normals consistently
                let mut mesh_area2 = 0.0f32;
                for tri in mesh.indices.chunks_exact(3) {
                    if let (Some(&(p0, _)), Some(&(p1, _)), Some(&(p2, _))) = (
                        deformed.get(tri[0] as usize),
                        deformed.get(tri[1] as usize),
                        deformed.get(tri[2] as usize),
                    ) {
                        let s0 = to_screen(p0);
                        let s1 = to_screen(p1);
                        let s2 = to_screen(p2);
                        mesh_area2 +=
                            (s1[0] - s0[0]) * (s2[1] - s0[1]) - (s1[1] - s0[1]) * (s2[0] - s0[0]);
                    }
                }
                let sign = if mesh_area2 >= 0.0 { 1.0f32 } else { -1.0f32 };
                for (_, (cnt, (ia, ib))) in edge_counts {
                    if cnt != 1 {
                        continue;
                    }
                    let (Some(&(pa, uva)), Some(&(pb, uvb))) =
                        (deformed.get(ia as usize), deformed.get(ib as usize))
                    else {
                        continue;
                    };
                    let sa = to_screen(pa);
                    let sb = to_screen(pb);
                    let dx = sb[0] - sa[0];
                    let dy = sb[1] - sa[1];
                    let len = dx.hypot(dy);
                    if len < 1e-4 {
                        continue;
                    }
                    let nx = (dy / len) * sign * feather_px;
                    let ny = (-dx / len) * sign * feather_px;
                    let ca = eval_paint(&mesh.fill, pa);
                    let cb = eval_paint(&mesh.fill, pb);
                    let va = UiVectorVertex {
                        pos: sa,
                        uv: uva,
                        color: ca,
                        edge_alpha: 1.0,
                        emissive: mesh.emissive,
                        material_id: mat_id,
                        _pad: 0.0,
                    };
                    let vb = UiVectorVertex {
                        pos: sb,
                        uv: uvb,
                        color: cb,
                        edge_alpha: 1.0,
                        emissive: mesh.emissive,
                        material_id: mat_id,
                        _pad: 0.0,
                    };
                    let vao = UiVectorVertex {
                        pos: [sa[0] + nx, sa[1] + ny],
                        uv: uva,
                        color: ca,
                        edge_alpha: 0.0,
                        emissive: mesh.emissive,
                        material_id: mat_id,
                        _pad: 0.0,
                    };
                    let vbo = UiVectorVertex {
                        pos: [sb[0] + nx, sb[1] + ny],
                        uv: uvb,
                        color: cb,
                        edge_alpha: 0.0,
                        emissive: mesh.emissive,
                        material_id: mat_id,
                        _pad: 0.0,
                    };
                    verts.extend_from_slice(&[va, vb, vbo, va, vbo, vao]);
                }
            }
            if verts.len() as u32 > start {
                batches.push(UiVectorBatch {
                    first_vertex: start,
                    vertex_count: verts.len() as u32 - start,
                    clip_rect: dst_rect,
                    material_name: mesh.ui_material.clone(),
                    material_params: [0.0; 8],
                    blend_additive: false,
                    transform: world_transform,
                });
            }
        }

        // 2. Vector Shapes (Cubic Bézier adaptive flatten -> Fill Triangulation + AA Fringe + TrimPath Stroke Ribbon)
        for shape in &self.asset.shapes {
            let start = verts.len() as u32;
            let emissive = props
                .get(&format!("shape.{}.emissive", shape.id))
                .copied()
                .unwrap_or(shape.emissive);
            let mat_id = material_name_to_id(shape.ui_material.as_deref());
            let mut subpaths = flatten_path_commands(&shape.commands);

            // Transform path vertices by attached bone if bound
            if let Some(bi) = shape.bone_index {
                if let Some(pose) = poses.get(bi) {
                    for sp in &mut subpaths {
                        for pt in &mut sp.points {
                            *pt = apply_bone_transform(*pt, pose);
                        }
                    }
                }
            }

            // Fill Pass (fan/ear-clipping triangulation + analytical 1.25px outer AA feather fringe!)
            if !matches!(shape.fill, PaintV2::None) {
                for sp in &subpaths {
                    if sp.points.len() < 3 {
                        continue;
                    }
                    let tris = triangulate_polygon(&sp.points);
                    for [i0, i1, i2] in tris {
                        for idx in [i0, i1, i2] {
                            let p = sp.points[idx];
                            verts.push(UiVectorVertex {
                                pos: to_screen(p),
                                uv: to_uv(p),
                                color: eval_paint(&shape.fill, p),
                                edge_alpha: 1.0,
                                emissive,
                                material_id: mat_id,
                                _pad: 0.0,
                            });
                        }
                    }
                    // Anti-aliased 1.0px outer feather ring along contour edges (razor sharp at 4x zoom!)
                    emit_aa_fringe(
                        &sp.points,
                        &shape.fill,
                        sx,
                        sy,
                        &to_screen,
                        &to_uv,
                        emissive,
                        mat_id,
                        &mut verts,
                    );
                }
            }

            // Stroke Pass with `trim_start` / `trim_end` / `trim_offset` & AA ribbon edges!
            if let Some(ref stroke) = shape.stroke {
                let trim_s = props
                    .get(&format!("shape.{}.trim_start", shape.id))
                    .copied()
                    .unwrap_or(stroke.trim_start);
                let trim_e = props
                    .get(&format!("shape.{}.trim_end", shape.id))
                    .copied()
                    .unwrap_or(stroke.trim_end);
                let trim_o = props
                    .get(&format!("shape.{}.trim_offset", shape.id))
                    .copied()
                    .unwrap_or(stroke.trim_offset);
                let half_w = (stroke.width * 0.5).max(0.5);
                for sp in &subpaths {
                    let trimmed = trim_polyline(&sp.points, sp.closed, trim_s, trim_e, trim_o);
                    emit_stroke_ribbon(
                        &trimmed,
                        half_w,
                        &stroke.paint,
                        &to_screen,
                        &to_uv,
                        emissive,
                        mat_id,
                        &mut verts,
                    );
                }
            }

            if verts.len() as u32 > start {
                batches.push(UiVectorBatch {
                    first_vertex: start,
                    vertex_count: verts.len() as u32 - start,
                    clip_rect: [
                        dst_rect[0],
                        dst_rect[1],
                        dst_rect[0] + dst_rect[2],
                        dst_rect[1] + dst_rect[3],
                    ],
                    material_name: shape.ui_material.clone(),
                    material_params: shape.material_params,
                    blend_additive: false,
                    transform: world_transform,
                });
            }
        }

        (verts, batches)
    }
}

/// Imports a standard SVG string (`<svg>`, `<path d="...">`, `<rect>`, `<circle>`, `<polygon>`, `<linearGradient>`)
/// into a clean, human/AI-readable plain-text `.rhmotion` v2 asset!
pub fn import_svg_to_rhmotion_v2(name: &str, svg_xml: &str) -> Result<RhMotionAssetV2, String> {
    let mut width = 256.0f32;
    let mut height = 256.0f32;
    if let Some(vb) = extract_xml_attr(svg_xml, "viewBox") {
        let nums: Vec<f32> = vb
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter_map(|s| s.parse().ok())
            .collect();
        if nums.len() >= 4 {
            width = nums[2].max(1.0);
            height = nums[3].max(1.0);
        }
    } else {
        if let Some(w) =
            extract_xml_attr(svg_xml, "width").and_then(|s| s.trim_end_matches("px").parse().ok())
        {
            width = w;
        }
        if let Some(h) =
            extract_xml_attr(svg_xml, "height").and_then(|s| s.trim_end_matches("px").parse().ok())
        {
            height = h;
        }
    }

    // Parse simple <linearGradient id="..."> definitions
    let mut gradients: HashMap<String, PaintV2> = HashMap::new();
    let mut scan = svg_xml;
    while let Some(pos) = scan.find("<linearGradient") {
        let rest = &scan[pos..];
        let Some(end) = rest.find("</linearGradient>") else {
            break;
        };
        let block = &rest[..end];
        if let Some(id) = extract_xml_attr(block, "id") {
            let mut stops = Vec::new();
            let mut sscan = block;
            while let Some(sp) = sscan.find("<stop") {
                let srest = &sscan[sp..];
                let send = srest.find('>').unwrap_or(srest.len());
                let stag = &srest[..send];
                if let Some(col_s) = extract_xml_attr(stag, "stop-color") {
                    if let Some(c) = parse_css_color(&col_s) {
                        stops.push(c);
                    }
                }
                sscan = &srest[send.min(srest.len())..];
            }
            if stops.len() >= 2 {
                gradients.insert(
                    id,
                    PaintV2::LinearGradient {
                        start: [0.0, 0.0],
                        end: [width, height],
                        color0: stops[0],
                        color1: *stops.last().unwrap(),
                    },
                );
            }
        }
        scan = &rest[end + 17..];
    }

    let resolve_paint = |val: Option<String>, default_solid: bool| -> PaintV2 {
        let Some(v) = val else {
            return if default_solid {
                PaintV2::Solid {
                    color: [0.9, 0.95, 1.0, 1.0],
                }
            } else {
                PaintV2::None
            };
        };
        let t = v.trim();
        if t.eq_ignore_ascii_case("none") {
            return PaintV2::None;
        }
        if let Some(gid) = t.strip_prefix("url(#").and_then(|x| x.strip_suffix(')')) {
            if let Some(p) = gradients.get(gid) {
                return p.clone();
            }
        }
        if let Some(c) = parse_css_color(t) {
            return PaintV2::Solid { color: c };
        }
        PaintV2::None
    };

    let mut shapes = Vec::new();
    let mut shape_idx = 0usize;
    let mut cur = svg_xml;
    while let Some(lt) = cur.find('<') {
        let rest = &cur[lt + 1..];
        let Some(gt) = rest.find('>') else { break };
        let tag_body = &rest[..gt];
        let tag_name = tag_body.split_whitespace().next().unwrap_or("");
        let mut cmds: Option<Vec<PathCmdV2>> = None;
        match tag_name {
            "path" => {
                if let Some(d) = extract_xml_attr(tag_body, "d") {
                    cmds = Some(parse_svg_path_d(&d));
                }
            }
            "rect" => {
                let x = extract_f32_attr(tag_body, "x", 0.0);
                let y = extract_f32_attr(tag_body, "y", 0.0);
                let w = extract_f32_attr(tag_body, "width", 32.0);
                let h = extract_f32_attr(tag_body, "height", 32.0);
                cmds = Some(vec![
                    PathCmdV2::MoveTo { x, y },
                    PathCmdV2::LineTo { x: x + w, y },
                    PathCmdV2::LineTo { x: x + w, y: y + h },
                    PathCmdV2::LineTo { x, y: y + h },
                    PathCmdV2::Close,
                ]);
            }
            "circle" => {
                let cx = extract_f32_attr(tag_body, "cx", width * 0.5);
                let cy = extract_f32_attr(tag_body, "cy", height * 0.5);
                let r = extract_f32_attr(tag_body, "r", 32.0);
                cmds = Some(circle_to_cubic_cmds(cx, cy, r, r));
            }
            "ellipse" => {
                let cx = extract_f32_attr(tag_body, "cx", width * 0.5);
                let cy = extract_f32_attr(tag_body, "cy", height * 0.5);
                let rx = extract_f32_attr(tag_body, "rx", 32.0);
                let ry = extract_f32_attr(tag_body, "ry", 24.0);
                cmds = Some(circle_to_cubic_cmds(cx, cy, rx, ry));
            }
            "polygon" => {
                if let Some(pts_s) = extract_xml_attr(tag_body, "points") {
                    let nums: Vec<f32> = pts_s
                        .split(|c: char| c.is_ascii_whitespace() || c == ',')
                        .filter_map(|s| s.parse().ok())
                        .collect();
                    let mut p = Vec::new();
                    for (i, pair) in nums.chunks_exact(2).enumerate() {
                        if i == 0 {
                            p.push(PathCmdV2::MoveTo {
                                x: pair[0],
                                y: pair[1],
                            });
                        } else {
                            p.push(PathCmdV2::LineTo {
                                x: pair[0],
                                y: pair[1],
                            });
                        }
                    }
                    if !p.is_empty() {
                        p.push(PathCmdV2::Close);
                        cmds = Some(p);
                    }
                }
            }
            _ => {}
        }
        if let Some(commands) = cmds {
            if !commands.is_empty() {
                let id = extract_xml_attr(tag_body, "id")
                    .unwrap_or_else(|| format!("svg_shape_{shape_idx}"));
                shape_idx += 1;
                let fill = resolve_paint(extract_xml_attr(tag_body, "fill"), true);
                let stroke_paint = resolve_paint(extract_xml_attr(tag_body, "stroke"), false);
                let stroke = if matches!(stroke_paint, PaintV2::None) {
                    None
                } else {
                    Some(StrokeStyleV2 {
                        paint: stroke_paint,
                        width: extract_f32_attr(tag_body, "stroke-width", 2.0),
                        cap: "round".into(),
                        join: "round".into(),
                        dash: vec![],
                        trim_start: 0.0,
                        trim_end: 1.0,
                        trim_offset: 0.0,
                    })
                };
                shapes.push(ShapeV2 {
                    id,
                    bone_index: Some(0),
                    commands,
                    fill,
                    stroke,
                    clip_path_id: None,
                    emissive: 0.0,
                    ui_material: None,
                    material_params: [0.0; 8],
                });
            }
        }
        cur = &rest[gt + 1..];
    }

    if shapes.is_empty() {
        return Err(
            "SVG contained no supported vector primitives (<path>/<rect>/<circle>/<polygon>)"
                .into(),
        );
    }

    Ok(RhMotionAssetV2 {
        schema_version: 2,
        name: name.to_string(),
        artboard: ArtboardV2 {
            name: "Main".into(),
            width,
            height,
            background: [0.0; 4],
        },
        bones: vec![BoneV2 {
            name: "root".into(),
            parent: None,
            local_pos: [width * 0.5, height * 0.5],
            length: height * 0.25,
            rotation_deg: 0.0,
            scale: [1.0, 1.0],
        }],
        constraints: vec![],
        shapes,
        meshes: vec![],
        text_slots: vec![],
        image_slots: vec![],
        timelines: vec![],
        state_machine: None,
    })
}

fn circle_to_cubic_cmds(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<PathCmdV2> {
    let k = 0.552_284_8;
    let kx = rx * k;
    let ky = ry * k;
    vec![
        PathCmdV2::MoveTo { x: cx + rx, y: cy },
        PathCmdV2::CubicTo {
            c1x: cx + rx,
            c1y: cy + ky,
            c2x: cx + kx,
            c2y: cy + ry,
            x: cx,
            y: cy + ry,
        },
        PathCmdV2::CubicTo {
            c1x: cx - kx,
            c1y: cy + ry,
            c2x: cx - rx,
            c2y: cy + ky,
            x: cx - rx,
            y: cy,
        },
        PathCmdV2::CubicTo {
            c1x: cx - rx,
            c1y: cy - ky,
            c2x: cx - kx,
            c2y: cy - ry,
            x: cx,
            y: cy - ry,
        },
        PathCmdV2::CubicTo {
            c1x: cx + kx,
            c1y: cy - ry,
            c2x: cx + rx,
            c2y: cy - ky,
            x: cx + rx,
            y: cy,
        },
        PathCmdV2::Close,
    ]
}

fn parse_svg_path_d(d: &str) -> Vec<PathCmdV2> {
    // Tokenize commands and numbers
    let mut tokens: Vec<String> = Vec::new();
    let mut num = String::new();
    let flush_num = |num: &mut String, tokens: &mut Vec<String>| {
        if !num.is_empty() {
            tokens.push(std::mem::take(num));
        }
    };
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() && ch != 'e' && ch != 'E' {
            flush_num(&mut num, &mut tokens);
            tokens.push(ch.to_string());
        } else if ch == ',' || ch.is_ascii_whitespace() {
            flush_num(&mut num, &mut tokens);
        } else if (ch == '-' || ch == '+')
            && !num.is_empty()
            && !num.ends_with('e')
            && !num.ends_with('E')
        {
            flush_num(&mut num, &mut tokens);
            num.push(ch);
        } else {
            num.push(ch);
        }
    }
    flush_num(&mut num, &mut tokens);

    let mut out = Vec::new();
    let mut idx = 0usize;
    let mut cmd = ' ';
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;
    let next_f = |tokens: &[String], idx: &mut usize| -> Option<f32> {
        let v = tokens.get(*idx)?.parse::<f32>().ok()?;
        *idx += 1;
        Some(v)
    };
    while idx < tokens.len() {
        if tokens[idx].len() == 1 && tokens[idx].chars().next().unwrap().is_ascii_alphabetic() {
            cmd = tokens[idx].chars().next().unwrap();
            idx += 1;
        }
        match cmd {
            'M' | 'm' => {
                if let (Some(x), Some(y)) = (next_f(&tokens, &mut idx), next_f(&tokens, &mut idx)) {
                    if cmd == 'm' {
                        cx += x;
                        cy += y;
                    } else {
                        cx = x;
                        cy = y;
                    }
                    sx = cx;
                    sy = cy;
                    out.push(PathCmdV2::MoveTo { x: cx, y: cy });
                    cmd = if cmd == 'm' { 'l' } else { 'L' };
                } else {
                    break;
                }
            }
            'L' | 'l' => {
                if let (Some(x), Some(y)) = (next_f(&tokens, &mut idx), next_f(&tokens, &mut idx)) {
                    if cmd == 'l' {
                        cx += x;
                        cy += y;
                    } else {
                        cx = x;
                        cy = y;
                    }
                    out.push(PathCmdV2::LineTo { x: cx, y: cy });
                } else {
                    break;
                }
            }
            'H' | 'h' => {
                if let Some(x) = next_f(&tokens, &mut idx) {
                    if cmd == 'h' {
                        cx += x;
                    } else {
                        cx = x;
                    }
                    out.push(PathCmdV2::LineTo { x: cx, y: cy });
                } else {
                    break;
                }
            }
            'V' | 'v' => {
                if let Some(y) = next_f(&tokens, &mut idx) {
                    if cmd == 'v' {
                        cy += y;
                    } else {
                        cy = y;
                    }
                    out.push(PathCmdV2::LineTo { x: cx, y: cy });
                } else {
                    break;
                }
            }
            'Q' | 'q' => {
                if let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    next_f(&tokens, &mut idx),
                    next_f(&tokens, &mut idx),
                    next_f(&tokens, &mut idx),
                    next_f(&tokens, &mut idx),
                ) {
                    let (qx, qy, nx, ny) = if cmd == 'q' {
                        (cx + x1, cy + y1, cx + x, cy + y)
                    } else {
                        (x1, y1, x, y)
                    };
                    out.push(PathCmdV2::QuadTo {
                        cx: qx,
                        cy: qy,
                        x: nx,
                        y: ny,
                    });
                    cx = nx;
                    cy = ny;
                } else {
                    break;
                }
            }
            'C' | 'c' => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    next_f(&tokens, &mut idx),
                    next_f(&tokens, &mut idx),
                    next_f(&tokens, &mut idx),
                    next_f(&tokens, &mut idx),
                    next_f(&tokens, &mut idx),
                    next_f(&tokens, &mut idx),
                ) {
                    let (c1x, c1y, c2x, c2y, nx, ny) = if cmd == 'c' {
                        (cx + x1, cy + y1, cx + x2, cy + y2, cx + x, cy + y)
                    } else {
                        (x1, y1, x2, y2, x, y)
                    };
                    out.push(PathCmdV2::CubicTo {
                        c1x,
                        c1y,
                        c2x,
                        c2y,
                        x: nx,
                        y: ny,
                    });
                    cx = nx;
                    cy = ny;
                } else {
                    break;
                }
            }
            'Z' | 'z' => {
                cx = sx;
                cy = sy;
                out.push(PathCmdV2::Close);
                cmd = ' ';
            }
            _ => {
                idx += 1;
            }
        }
    }
    out
}

fn extract_xml_attr(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        let mut search_from = 0usize;
        while let Some(rel) = tag[search_from..].find(&needle) {
            let pos = search_from + rel;
            let boundary_ok = pos == 0 || bytes[pos - 1].is_ascii_whitespace();
            if boundary_ok {
                let rest = &tag[pos + needle.len()..];
                if let Some(end) = rest.find(quote) {
                    return Some(rest[..end].to_string());
                }
            }
            search_from = pos + 1;
        }
    }
    None
}

fn extract_f32_attr(tag: &str, name: &str, def: f32) -> f32 {
    extract_xml_attr(tag, name)
        .and_then(|s| s.trim_end_matches("px").parse().ok())
        .unwrap_or(def)
}

fn compute_fk(bones: &[BoneV2]) -> Vec<WorldBonePose> {
    let mut world = vec![
        WorldBonePose {
            pos: [0.0, 0.0],
            rot_rad: 0.0,
            scale: [1.0, 1.0],
        };
        bones.len()
    ];
    for (i, b) in bones.iter().enumerate() {
        let local_rot = b.rotation_deg.to_radians();
        if let Some(pi) = b.parent {
            if pi < i {
                let p = world[pi];
                let (s, c) = p.rot_rad.sin_cos();
                let lx = b.local_pos[0] * p.scale[0];
                let ly = b.local_pos[1] * p.scale[1];
                world[i] = WorldBonePose {
                    pos: [p.pos[0] + lx * c - ly * s, p.pos[1] + lx * s + ly * c],
                    rot_rad: p.rot_rad + local_rot,
                    scale: [p.scale[0] * b.scale[0], p.scale[1] * b.scale[1]],
                };
                continue;
            }
        }
        world[i] = WorldBonePose {
            pos: b.local_pos,
            rot_rad: local_rot,
            scale: b.scale,
        };
    }
    world
}

fn apply_bone_transform(p: [f32; 2], pose: &WorldBonePose) -> [f32; 2] {
    let dx = (p[0] - pose.pos[0]) * pose.scale[0];
    let dy = (p[1] - pose.pos[1]) * pose.scale[1];
    let (s, c) = pose.rot_rad.sin_cos();
    [pose.pos[0] + dx * c - dy * s, pose.pos[1] + dx * s + dy * c]
}

fn eval_state_node(
    timelines: &[TimelineClipV2],
    float_inputs: &HashMap<String, f32>,
    node: &StateNodeV2,
    time_s: f32,
    out: &mut HashMap<String, f32>,
) {
    if let Some(ref bx) = node.blend_input_x {
        if node.blend_points.len() >= 2 {
            let val = *float_inputs.get(bx).unwrap_or(&0.0);
            let mut pts = node.blend_points.clone();
            pts.sort_by(|a, b| a.x.total_cmp(&b.x));
            let mut idx = 0;
            while idx + 2 < pts.len() && val > pts[idx + 1].x {
                idx += 1;
            }
            let p0 = &pts[idx];
            let p1 = &pts[idx + 1];
            let t = ((val - p0.x) / (p1.x - p0.x).max(1e-4)).clamp(0.0, 1.0);
            if let Some(c0) = timelines.iter().find(|c| c.name == p0.clip) {
                let ct = wrap_time(c0, time_s);
                sample_clip_into(c0, ct, 1.0 - t, false, out);
            }
            if let Some(c1) = timelines.iter().find(|c| c.name == p1.clip) {
                let ct = wrap_time(c1, time_s);
                sample_clip_into(c1, ct, t, true, out);
            }
            return;
        }
    }
    if let Some(clip) = timelines.iter().find(|c| c.name == node.clip) {
        let ct = wrap_time(clip, time_s);
        sample_clip_into(clip, ct, 1.0, false, out);
    }
}

fn wrap_time(clip: &TimelineClipV2, t: f32) -> f32 {
    let d = clip.duration_s.max(1e-4);
    if clip.looping { t % d } else { t.clamp(0.0, d) }
}

fn sample_clip_into(
    clip: &TimelineClipV2,
    t: f32,
    weight: f32,
    accumulate: bool,
    out: &mut HashMap<String, f32>,
) {
    for track in &clip.tracks {
        if track.keyframes.is_empty() {
            continue;
        }
        let val = sample_track_cubic_bezier(&track.keyframes, t);
        if accumulate {
            *out.entry(track.target.clone()).or_insert(0.0) += val * weight;
        } else {
            out.insert(track.target.clone(), val * weight);
        }
    }
}

fn sample_track_cubic_bezier(kfs: &[KeyframeV2], t: f32) -> f32 {
    if t <= kfs[0].time_s || kfs.len() == 1 {
        return kfs[0].value;
    }
    let last = kfs.last().unwrap();
    if t >= last.time_s {
        return last.value;
    }
    for w in kfs.windows(2) {
        if t >= w[0].time_s && t <= w[1].time_s {
            let u = ((t - w[0].time_s) / (w[1].time_s - w[0].time_s).max(1e-5)).clamp(0.0, 1.0);
            let e = eval_cubic_bezier_easing(w[0].ease, u);
            return w[0].value + (w[1].value - w[0].value) * e;
        }
    }
    last.value
}

fn eval_cubic_bezier_easing(ease: [f32; 4], x: f32) -> f32 {
    let (x1, y1, x2, y2) = (ease[0], ease[1], ease[2], ease[3]);
    let mut t = x;
    for _ in 0..5 {
        let u = 1.0 - t;
        let bx = 3.0 * u * u * t * x1 + 3.0 * u * t * t * x2 + t * t * t;
        let dbx = 3.0 * u * u * x1 + 6.0 * u * t * (x2 - x1) + 3.0 * t * t * (1.0 - x2);
        if dbx.abs() < 1e-5 {
            break;
        }
        t = (t - (bx - x) / dbx).clamp(0.0, 1.0);
    }
    let u = 1.0 - t;
    3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

struct Subpath {
    points: Vec<[f32; 2]>,
    closed: bool,
}

fn flatten_path_commands(cmds: &[PathCmdV2]) -> Vec<Subpath> {
    let mut out: Vec<Subpath> = Vec::new();
    let mut cur = [0.0f32; 2];
    for c in cmds {
        match *c {
            PathCmdV2::MoveTo { x, y } => {
                cur = [x, y];
                out.push(Subpath {
                    points: vec![cur],
                    closed: false,
                });
            }
            PathCmdV2::LineTo { x, y } => {
                cur = [x, y];
                if let Some(sp) = out.last_mut() {
                    sp.points.push(cur);
                }
            }
            PathCmdV2::QuadTo { cx, cy, x, y } => {
                if let Some(sp) = out.last_mut() {
                    let p0 = cur;
                    let steps = 12usize;
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        let u = 1.0 - t;
                        sp.points.push([
                            u * u * p0[0] + 2.0 * u * t * cx + t * t * x,
                            u * u * p0[1] + 2.0 * u * t * cy + t * t * y,
                        ]);
                    }
                }
                cur = [x, y];
            }
            PathCmdV2::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => {
                if let Some(sp) = out.last_mut() {
                    let p0 = cur;
                    let steps = 16usize;
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        let u = 1.0 - t;
                        sp.points.push([
                            u * u * u * p0[0]
                                + 3.0 * u * u * t * c1x
                                + 3.0 * u * t * t * c2x
                                + t * t * t * x,
                            u * u * u * p0[1]
                                + 3.0 * u * u * t * c1y
                                + 3.0 * u * t * t * c2y
                                + t * t * t * y,
                        ]);
                    }
                }
                cur = [x, y];
            }
            PathCmdV2::Close => {
                if let Some(sp) = out.last_mut() {
                    sp.closed = true;
                }
            }
        }
    }
    out
}

/// Ear-clipping triangulator for arbitrary simple (concave or convex) polygons.
fn triangulate_polygon(pts: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    // Deduplicate closing vertex if identical to start
    let mut ring: Vec<usize> = (0..n).collect();
    if ring.len() > 3 {
        let f = pts[0];
        let l = pts[n - 1];
        if (f[0] - l[0]).abs() < 1e-3 && (f[1] - l[1]).abs() < 1e-3 {
            ring.pop();
        }
    }
    // Ensure consistent signed area orientation
    let mut area2 = 0.0f32;
    for i in 0..ring.len() {
        let a = pts[ring[i]];
        let b = pts[ring[(i + 1) % ring.len()]];
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    if area2 < 0.0 {
        ring.reverse();
    }

    let mut tris = Vec::with_capacity(ring.len().saturating_sub(2));
    let mut guard = ring.len() * ring.len() + 8;
    while ring.len() > 3 && guard > 0 {
        guard -= 1;
        let m = ring.len();
        let mut clipped = false;
        for i in 0..m {
            let i_prev = ring[(i + m - 1) % m];
            let i_curr = ring[i];
            let i_next = ring[(i + 1) % m];
            let a = pts[i_prev];
            let b = pts[i_curr];
            let c = pts[i_next];
            if cross2(a, b, c) <= 1e-5 {
                continue;
            }
            let mut any_inside = false;
            for &k in &ring {
                if k == i_prev || k == i_curr || k == i_next {
                    continue;
                }
                if point_in_tri(pts[k], a, b, c) {
                    any_inside = true;
                    break;
                }
            }
            if !any_inside {
                tris.push([i_prev, i_curr, i_next]);
                ring.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if ring.len() == 3 {
        tris.push([ring[0], ring[1], ring[2]]);
    } else if ring.len() > 3 {
        // Fallback fan if degenerate
        for i in 1..ring.len() - 1 {
            tris.push([ring[0], ring[i], ring[i + 1]]);
        }
    }
    tris
}

fn cross2(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_tri(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let d1 = cross2(a, b, p);
    let d2 = cross2(b, c, p);
    let d3 = cross2(c, a, p);
    d1 >= -1e-5 && d2 >= -1e-5 && d3 >= -1e-5
}

#[allow(clippy::too_many_arguments)]
fn emit_aa_fringe<FS, FU>(
    pts: &[[f32; 2]],
    paint: &PaintV2,
    _sx: f32,
    _sy: f32,
    to_screen: &FS,
    to_uv: &FU,
    emissive: f32,
    mat_id: f32,
    out: &mut Vec<UiVectorVertex>,
) where
    FS: Fn([f32; 2]) -> [f32; 2],
    FU: Fn([f32; 2]) -> [f32; 2],
{
    let n = pts.len();
    if n < 3 {
        return;
    }
    // Compute exact screen-space outward 1.35px feather normals + bevel corner joins!
    let spts: Vec<[f32; 2]> = pts.iter().map(|&p| to_screen(p)).collect();
    let feather_px = 1.35f32;
    let mut area2 = 0.0f32;
    for i in 0..n {
        let a = spts[i];
        let b = spts[(i + 1) % n];
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    let sign = if area2 >= 0.0 { 1.0f32 } else { -1.0f32 };

    let mut edge_normals: Vec<[f32; 2]> = Vec::with_capacity(n);
    for i in 0..n {
        let a = spts[i];
        let b = spts[(i + 1) % n];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.hypot(dy);
        if len < 1e-4 {
            edge_normals.push([0.0, 0.0]);
        } else {
            edge_normals.push([
                (dy / len) * sign * feather_px,
                (-dx / len) * sign * feather_px,
            ]);
        }
    }

    for i in 0..n {
        let j = (i + 1) % n;
        let en = edge_normals[i];
        if en[0].abs() + en[1].abs() < 1e-5 {
            continue;
        }
        let sa = spts[i];
        let sb = spts[j];
        let ca = eval_paint(paint, pts[i]);
        let cb = eval_paint(paint, pts[j]);
        let uva = to_uv(pts[i]);
        let uvb = to_uv(pts[j]);
        let sao = [sa[0] + en[0], sa[1] + en[1]];
        let sbo = [sb[0] + en[0], sb[1] + en[1]];
        let va = UiVectorVertex {
            pos: sa,
            uv: uva,
            color: ca,
            edge_alpha: 1.0,
            emissive,
            material_id: mat_id,
            _pad: 0.0,
        };
        let vb = UiVectorVertex {
            pos: sb,
            uv: uvb,
            color: cb,
            edge_alpha: 1.0,
            emissive,
            material_id: mat_id,
            _pad: 0.0,
        };
        let vao = UiVectorVertex {
            pos: sao,
            uv: uva,
            color: ca,
            edge_alpha: 0.0,
            emissive,
            material_id: mat_id,
            _pad: 0.0,
        };
        let vbo = UiVectorVertex {
            pos: sbo,
            uv: uvb,
            color: cb,
            edge_alpha: 0.0,
            emissive,
            material_id: mat_id,
            _pad: 0.0,
        };
        out.extend_from_slice(&[va, vb, vbo, va, vbo, vao]);

        // Smooth bevel join triangle closing the outer corner gap between previous edge and current edge
        let prev_i = (i + n - 1) % n;
        let pn = edge_normals[prev_i];
        if pn[0].abs() + pn[1].abs() > 1e-5 {
            let sao_prev = [sa[0] + pn[0], sa[1] + pn[1]];
            let vao_prev = UiVectorVertex {
                pos: sao_prev,
                uv: uva,
                color: ca,
                edge_alpha: 0.0,
                emissive,
                material_id: mat_id,
                _pad: 0.0,
            };
            out.extend_from_slice(&[va, vao_prev, vao]);
        }
    }
}

fn trim_polyline(
    pts: &[[f32; 2]],
    closed: bool,
    trim_s: f32,
    trim_e: f32,
    trim_o: f32,
) -> Vec<[f32; 2]> {
    if pts.len() < 2 {
        return Vec::new();
    }
    let mut seq = pts.to_vec();
    if closed {
        seq.push(pts[0]);
    }
    let mut cum = vec![0.0f32; seq.len()];
    for i in 1..seq.len() {
        cum[i] = cum[i - 1] + (seq[i][0] - seq[i - 1][0]).hypot(seq[i][1] - seq[i - 1][1]);
    }
    let total = *cum.last().unwrap_or(&0.0);
    if total < 1e-4 {
        return Vec::new();
    }
    let s0 = (trim_s + trim_o).clamp(0.0, 1.0) * total;
    let s1 = (trim_e + trim_o).clamp(0.0, 1.0) * total;
    if s1 <= s0 + 1e-4 {
        return Vec::new();
    }
    let sample_at = |d: f32| -> [f32; 2] {
        for i in 1..seq.len() {
            if d <= cum[i] {
                let seg = (cum[i] - cum[i - 1]).max(1e-5);
                let t = ((d - cum[i - 1]) / seg).clamp(0.0, 1.0);
                return [
                    seq[i - 1][0] + (seq[i][0] - seq[i - 1][0]) * t,
                    seq[i - 1][1] + (seq[i][1] - seq[i - 1][1]) * t,
                ];
            }
        }
        *seq.last().unwrap()
    };
    let mut out = vec![sample_at(s0)];
    for i in 1..seq.len() {
        if cum[i] > s0 && cum[i] < s1 {
            out.push(seq[i]);
        }
    }
    out.push(sample_at(s1));
    out
}

#[allow(clippy::too_many_arguments)]
fn emit_stroke_ribbon<FS, FU>(
    pts: &[[f32; 2]],
    half_w: f32,
    paint: &PaintV2,
    to_screen: &FS,
    to_uv: &FU,
    emissive: f32,
    mat_id: f32,
    out: &mut Vec<UiVectorVertex>,
) where
    FS: Fn([f32; 2]) -> [f32; 2],
    FU: Fn([f32; 2]) -> [f32; 2],
{
    if pts.len() < 2 {
        return;
    }
    let aa = 0.75f32;
    for i in 0..pts.len() - 1 {
        let a = pts[i];
        let b = pts[i + 1];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.hypot(dy);
        if len < 1e-4 {
            continue;
        }
        let nx = -dy / len;
        let ny = dx / len;
        let ca = eval_paint(paint, a);
        let cb = eval_paint(paint, b);

        // Core solid ribbon + 2 outer AA fringes
        let mk = |p: [f32; 2], off: f32, c: [f32; 4], ea: f32| UiVectorVertex {
            pos: to_screen([p[0] + nx * off, p[1] + ny * off]),
            uv: to_uv(p),
            color: c,
            edge_alpha: ea,
            emissive,
            material_id: mat_id,
            _pad: 0.0,
        };
        let a_in_l = mk(a, -half_w, ca, 1.0);
        let a_in_r = mk(a, half_w, ca, 1.0);
        let b_in_l = mk(b, -half_w, cb, 1.0);
        let b_in_r = mk(b, half_w, cb, 1.0);
        let a_out_l = mk(a, -(half_w + aa), ca, 0.0);
        let a_out_r = mk(a, half_w + aa, ca, 0.0);
        let b_out_l = mk(b, -(half_w + aa), cb, 0.0);
        let b_out_r = mk(b, half_w + aa, cb, 0.0);

        out.extend_from_slice(&[
            a_in_l, b_in_l, b_in_r, a_in_l, b_in_r, a_in_r, a_out_l, b_out_l, b_in_l, a_out_l,
            b_in_l, a_in_l, a_in_r, b_in_r, b_out_r, a_in_r, b_out_r, a_out_r,
        ]);
    }
}

fn eval_paint(paint: &PaintV2, p: [f32; 2]) -> [f32; 4] {
    match *paint {
        PaintV2::None => [0.0; 4],
        PaintV2::Solid { color } => color,
        PaintV2::LinearGradient {
            start,
            end,
            color0,
            color1,
        } => {
            let vx = end[0] - start[0];
            let vy = end[1] - start[1];
            let d2 = (vx * vx + vy * vy).max(1e-4);
            let t = (((p[0] - start[0]) * vx + (p[1] - start[1]) * vy) / d2).clamp(0.0, 1.0);
            lerp_rgba(color0, color1, t)
        }
        PaintV2::RadialGradient {
            center,
            radius,
            color0,
            color1,
        } => {
            let t = ((p[0] - center[0]).hypot(p[1] - center[1]) / radius.max(1e-4)).clamp(0.0, 1.0);
            lerp_rgba(color0, color1, t)
        }
    }
}

fn lerp_rgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

pub fn material_name_to_id(name: Option<&str>) -> f32 {
    match name {
        None => 0.0,
        Some(n) if n.eq_ignore_ascii_case("dissolve") => 1.0,
        Some(n) if n.eq_ignore_ascii_case("holo") || n.eq_ignore_ascii_case("hologram") => 2.0,
        Some(n) if n.eq_ignore_ascii_case("glitch") => 3.0,
        Some(n) if n.eq_ignore_ascii_case("liquid_sweep") || n.eq_ignore_ascii_case("sweep") => 4.0,
        Some(n) if n.eq_ignore_ascii_case("ripple_hp") => 5.0,
        Some(_) => 6.0,
    }
}

fn default_cap() -> String {
    "round".into()
}
fn default_join() -> String {
    "round".into()
}
fn default_one() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}
fn default_scale_one() -> [f32; 2] {
    [1.0, 1.0]
}
fn default_ease() -> [f32; 4] {
    [0.42, 0.0, 0.58, 1.0]
}
fn default_override() -> String {
    "Override".into()
}
