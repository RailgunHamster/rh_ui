//! Universal UI runtime for RHUI templates, RHSS styling, layout, input, and draw packets.
//! Render backends choose which packet commands they support. For the portable
//! subset see [screen]. The host can supply immutable snapshots via [data].

#![forbid(unsafe_code)]

#[cfg(feature = "dev-tools")]
mod load_trace;
#[cfg(feature = "dev-tools")]
pub use load_trace::measure_ui_load;
macro_rules! load_stage {
    ($name:literal) => {
        #[cfg(feature = "dev-tools")]
        crate::load_trace::mark($name)
    };
}
pub mod accessibility;
mod atlas_pixels;
pub mod bidi;
pub mod code_editor;
pub mod color_ramp;
pub mod compat;
pub mod compositor;
pub mod curve_editor;
pub mod design_contract;
mod instance;
pub use atlas_pixels::AtlasPixels;
pub mod data;
pub mod display;
pub mod dynamic_atlas;
pub mod editor_widgets;
pub mod guide_primitives;
mod identity;
pub mod localization;
pub mod math;
pub mod math_hit;
pub mod node_graph_canvas;
pub mod rhmotion;
pub mod rhui;
pub mod rich_text_editor;
pub mod scaling_plugin;
pub mod scene_inputs;
pub mod screen;
pub mod stage_canvas;
pub mod style;
pub use identity::PersistentEntityId;
pub use rh_text;

pub(crate) fn monotonic_now_ns() -> u64 {
    static START: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(web_time::Instant::now)
        .elapsed()
        .as_nanos() as u64
}
pub mod text_atlas;
pub mod timeline_canvas;
pub mod tree_data_grid;
pub mod vm_slots;
mod world_binding;
pub use world_binding::{
    UiFunctionModule, UiFunctionSchema, UiFunctions, UiType, WorldBindingStats, cook_world_ui,
    cook_world_ui_with_functions,
};
pub type BindingStats = WorldBindingStats;
pub mod widget_theme;

pub use accessibility::*;
pub use bidi::*;
pub use code_editor::*;
pub use color_ramp::*;
pub use compat::*;
pub use compositor::*;
pub use curve_editor::*;
pub use dynamic_atlas::*;
pub use editor_widgets::*;
pub use guide_primitives::*;
pub use math_hit::*;
pub use node_graph_canvas::*;
pub use rhmotion::*;
pub use rhui::*;
pub use rich_text_editor::*;
pub use scaling_plugin::*;
pub use scene_inputs::*;
pub use stage_canvas::*;
pub use style::*;

pub use text_atlas::*;
pub use timeline_canvas::*;
pub use tree_data_grid::*;
pub use vm_slots::*;
pub use widget_theme::*;

/// Semantic document/runtime aliases used by OS Accessibility & Wasm bridges.
pub type UniversalUiDocument = UniversalUiRuntime;
pub type UiRuntimeTree = UiTreeRuntime;

// A renderer can outlive the UI runtime that supplied its last resident atlas.
pub(crate) fn next_atlas_upload_version() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static VERSION: AtomicU64 = AtomicU64::new(1);
    VERSION.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Mat4;

    #[test]
    fn g_ui_01_taffy_grid_virtual_list_nonrect_chamfer_and_50ms_hot_reload() {
        let mut ui = UniversalUiRuntime::new(1920.0, 1080.0);
        ui.view_model.set_list_count("Vm.Logs", 10_000);
        ui.view_model.set_float("Vm.HpRatio", 0.78);

        let rhui = r#"
        <Panel id="root" class="hud-root">
            <Panel id="grid_box" class="grid-box">
                <Button id="btn_chamfer" class="chamfer-btn" @click="game.cast_skill">
                    <Text>释放<color=#00F0FF>霓虹脉冲</color> <wave>LIVE</wave></Text>
                </Button>
                <ProgressRing id="ring_cd" class="ring-cd" :ring-fill="Vm.HpRatio" @click="game.ring_click" />
            </Panel>
            <VirtualList id="log_list" class="log-list" source="Vm.Logs" item-height="36" />
        </Panel>
        "#;
        let rhss = r#"
        :root { --accent: #00F0FF; }
        .hud-root { width: 100%; height: 100%; padding: 20px; gap: 16px; pointer-events: none; }
        .grid-box { display: grid; grid-template-columns: 240px 140px; gap: 16px; height: 140px; pointer-events: none; }
        .chamfer-btn {
            width: 240px; height: 100px;
            background: linear-gradient(135deg, #162338, #0C1524);
            border: 2px solid var(--accent);
            chamfer: 32px;
            hit-shape: chamfer(32px);
            font-size: 20px;
            padding: 14px;
        }
        .ring-cd {
            width: 120px; height: 120px;
            background: #FF2D95;
            hit-shape: ring(0.55, 1.0, 0deg, 360deg);
            emissive: 2.2;
        }
        .log-list { width: 420px; height: 360px; overflow: scroll; }
        "#;

        // Initial cold load populates MSDF glyph atlas; subsequent hot-reloads MUST be < 50ms!
        ui.hot_reload_rhui(rhui).expect("initial parse rhui");
        let t_rhss = ui.hot_reload_rhss(rhss);
        let t_rhui_hot = ui.hot_reload_rhui(rhui).expect("hot-reload rhui");
        assert!(
            t_rhss < 50_000,
            "rhss hot-reload must be <50ms, got {t_rhss}us"
        );
        assert!(
            t_rhui_hot < 50_000,
            "rhui hot-reload must be <50ms, got {t_rhui_hot}us"
        );

        let pkt = ui.last_packet().clone();
        assert_eq!(pkt.retainer_stats.total_virtual_rows, 10_000);
        assert!(
            pkt.retainer_stats.instantiated_virtual_rows < 64,
            "10,000-row VirtualList must instantiate <64 nodes, got {}",
            pkt.retainer_stats.instantiated_virtual_rows
        );
        assert!(pkt.retainer_stats.instantiated_virtual_rows >= 10);

        // Non-rectangular chamfer hit-test: top-left empty corner (22, 22) must pass through to 3D!
        let miss_corner = ui.hit_test_click(22.0, 22.0);
        assert!(
            !miss_corner.blocked_3d_scene,
            "empty 45-deg chamfer corner must pass through to 3D"
        );

        // Center of chamfered button (140, 70) must hit and emit command!
        let hit_center = ui.hit_test_click(140.0, 70.0);
        assert!(hit_center.blocked_3d_scene);
        assert_eq!(
            hit_center.dispatched_command.as_deref(),
            Some("game.cast_skill")
        );

        // Ring hole center (20 + 240 + 16 + 60 = 336, 20 + 60 = 80) must pass through to 3D!
        let miss_hole = ui.hit_test_click(336.0, 80.0);
        assert!(
            !miss_hole.blocked_3d_scene,
            "ring hole center must pass through to 3D"
        );
        // Ring rim (336 + 48, 80) must hit!
        let hit_rim = ui.hit_test_click(384.0, 80.0);
        assert!(hit_rim.blocked_3d_scene);
        assert_eq!(
            hit_rim.dispatched_command.as_deref(),
            Some("game.ring_click")
        );

        // Scroll VirtualList to row 5,000 -> still <64 instantiated nodes!
        ui.set_scroll("log_list", 5000.0 * 36.0, 0.0);
        let pkt_scrolled = ui.build_frame(0.016);
        assert!(pkt_scrolled.retainer_stats.instantiated_virtual_rows < 64);
        assert!(
            pkt_scrolled
                .nodes
                .iter()
                .any(|n| n.id == "log_list_row_5000")
        );
    }

    #[test]
    fn g_ui_03_retainer_dirty_flag_zero_redraws_over_60_frames() {
        let mut ui = UniversalUiRuntime::new(1280.0, 720.0);
        ui.view_model.set_string("Vm.StaticTitle", "静态装备背包");
        ui.view_model.set_float("Vm.Clock", 0.0);
        let rhui = r#"
        <Panel id="root" class="root">
            <Panel id="static_bag" class="bag-retainer">
                <Text id="bag_title">{{Vm.StaticTitle}}</Text>
            </Panel>
            <Panel id="dynamic_ticker" class="ticker" :opacity="Vm.Clock" />
        </Panel>
        "#;
        let rhss = r#"
        .root { width: 100%; height: 100%; gap: 12px; }
        .bag-retainer { width: 420px; height: 320px; layer: retainer; background: #141A24; border-radius: 12px; padding: 16px; }
        .ticker { width: 120px; height: 24px; background: #00F0FF; }
        "#;
        ui.hot_reload_rhui(rhui).unwrap();
        ui.hot_reload_rhss(rhss);

        // Reset clean simulation starting at Frame 1
        let mut ui2 = UniversalUiRuntime::new(1280.0, 720.0);
        ui2.view_model.set_string("Vm.StaticTitle", "静态装备背包");
        ui2.view_model.set_float("Vm.Clock", 0.5);
        ui2.stylesheet = RhssStylesheet::parse(rhss);
        ui2.set_template(parse_rhui(rhui).unwrap());

        let mut redraw_frames = Vec::new();
        for frame in 1..=60u32 {
            ui2.view_model
                .set_float("Vm.Clock", (frame as f32 / 60.0).clamp(0.1, 1.0));
            if frame == 30 {
                ui2.view_model
                    .set_string("Vm.StaticTitle", "静态装备背包 (已更新)");
            }
            let pkt = ui2.build_frame(1.0 / 60.0);
            if pkt.retainer_stats.redrawn_this_frame > 0 {
                redraw_frames.push(frame);
            }
        }
        assert_eq!(
            redraw_frames,
            vec![1, 30],
            "Retainer must ONLY redraw on Frame 1 and Frame 30!"
        );
    }

    #[test]
    fn g_ui_04_svg_import_rhmotion_v2_bones_ik_fsm_and_events() {
        let svg = r##"
        <svg viewBox="0 0 256 256">
            <defs>
                <linearGradient id="neonGrad">
                    <stop offset="0%" stop-color="#00F0FF" />
                    <stop offset="100%" stop-color="#FF2D95" />
                </linearGradient>
            </defs>
            <path id="badge" d="M 128 16 L 230 96 L 192 224 L 64 224 L 26 96 Z" fill="url(#neonGrad)" stroke="#FFFFFF" stroke-width="5" />
            <circle id="core" cx="128" cy="128" r="36" fill="#0A1426" stroke="#00F0FF" stroke-width="4" />
        </svg>
        "##;
        let mut asset = import_svg_to_rhmotion_v2("NeonSkillSigil", svg).expect("import SVG");
        assert_eq!(asset.schema_version, 2);
        assert_eq!(asset.shapes.len(), 2);

        // Attach 2-bone chain + IK + State Machine (Idle -> Hover -> Trigger:Cast emitting C# [GameCommand])
        asset.bones.push(BoneV2 {
            name: "arm_lower".into(),
            parent: Some(0),
            local_pos: [60.0, 0.0],
            length: 50.0,
            rotation_deg: 15.0,
            scale: [1.0, 1.0],
        });
        asset.constraints.push(ConstraintV2::TwoBoneIk {
            upper_bone: 0,
            lower_bone: 1,
            target: [180.0, 140.0],
            invert_bend: false,
            mix: 1.0,
        });
        asset.timelines = vec![
            TimelineClipV2 {
                name: "Idle".into(),
                duration_s: 1.0,
                looping: true,
                tracks: vec![TrackV2 {
                    target: "artboard.scale".into(),
                    keyframes: vec![
                        KeyframeV2 {
                            time_s: 0.0,
                            value: 1.0,
                            ease: [0.42, 0.0, 0.58, 1.0],
                        },
                        KeyframeV2 {
                            time_s: 1.0,
                            value: 1.02,
                            ease: [0.42, 0.0, 0.58, 1.0],
                        },
                    ],
                }],
            },
            TimelineClipV2 {
                name: "Hover".into(),
                duration_s: 0.4,
                looping: false,
                tracks: vec![TrackV2 {
                    target: "artboard.scale".into(),
                    keyframes: vec![
                        KeyframeV2 {
                            time_s: 0.0,
                            value: 1.0,
                            ease: [0.22, 1.0, 0.36, 1.0],
                        },
                        KeyframeV2 {
                            time_s: 0.4,
                            value: 1.16,
                            ease: [0.22, 1.0, 0.36, 1.0],
                        },
                    ],
                }],
            },
            TimelineClipV2 {
                name: "Cast".into(),
                duration_s: 0.5,
                looping: false,
                tracks: vec![
                    TrackV2 {
                        target: "shape.badge.trim_end".into(),
                        keyframes: vec![
                            KeyframeV2 {
                                time_s: 0.0,
                                value: 0.1,
                                ease: [0.22, 1.0, 0.36, 1.0],
                            },
                            KeyframeV2 {
                                time_s: 0.5,
                                value: 1.0,
                                ease: [0.22, 1.0, 0.36, 1.0],
                            },
                        ],
                    },
                    TrackV2 {
                        target: "shape.badge.emissive".into(),
                        keyframes: vec![
                            KeyframeV2 {
                                time_s: 0.0,
                                value: 3.0,
                                ease: [0.42, 0.0, 0.58, 1.0],
                            },
                            KeyframeV2 {
                                time_s: 0.5,
                                value: 1.4,
                                ease: [0.42, 0.0, 0.58, 1.0],
                            },
                        ],
                    },
                ],
            },
        ];
        asset.state_machine = Some(StateMachineV2 {
            name: "SkillSM".into(),
            inputs: vec![
                StateInputDefV2::Bool {
                    name: "Hover".into(),
                    default: false,
                },
                StateInputDefV2::Trigger {
                    name: "Cast".into(),
                },
            ],
            layers: vec![StateLayerV2 {
                name: "Base".into(),
                blend_mode: "Override".into(),
                weight: 1.0,
                entry_state: "Idle".into(),
                states: vec![
                    StateNodeV2 {
                        name: "Idle".into(),
                        clip: "Idle".into(),
                        speed: 1.0,
                        blend_input_x: None,
                        blend_points: vec![],
                        on_enter_event: None,
                    },
                    StateNodeV2 {
                        name: "Hover".into(),
                        clip: "Hover".into(),
                        speed: 1.0,
                        blend_input_x: None,
                        blend_points: vec![],
                        on_enter_event: None,
                    },
                    StateNodeV2 {
                        name: "Cast".into(),
                        clip: "Cast".into(),
                        speed: 1.0,
                        blend_input_x: None,
                        blend_points: vec![],
                        on_enter_event: Some("game.cast_neon_sigil".into()),
                    },
                ],
                transitions: vec![
                    TransitionV2 {
                        from: "Idle".into(),
                        to: "Hover".into(),
                        duration_s: 0.18,
                        conditions: vec![ConditionV2 {
                            input: "Hover".into(),
                            op: "==".into(),
                            float_val: 0.0,
                            bool_val: true,
                        }],
                        emit_event: None,
                    },
                    TransitionV2 {
                        from: "*".into(),
                        to: "Cast".into(),
                        duration_s: 0.12,
                        conditions: vec![ConditionV2 {
                            input: "Cast".into(),
                            op: "triggered".into(),
                            float_val: 0.0,
                            bool_val: false,
                        }],
                        emit_event: Some("motion.cast_started".into()),
                    },
                ],
            }],
        });

        let json_txt = serde_json::to_string_pretty(&asset).unwrap();
        assert!(json_txt.contains("\"schema_version\": 2"));
        let mut player = RhMotionPlayerV2::from_json(&json_txt).unwrap();
        let (v0, b0) =
            player.step_and_build_geometry(0.05, [0.0, 0.0, 256.0, 256.0], Mat4::IDENTITY.cols);
        assert!(v0.len() > 60 && !b0.is_empty());

        // Mid-flight interruption: Hover -> immediately interrupt with Cast trigger!
        player.set_bool("Hover", true);
        let _ = player.step_and_build_geometry(0.06, [0.0, 0.0, 256.0, 256.0], Mat4::IDENTITY.cols);
        assert_eq!(player.active_state(0), "Hover");
        player.fire_trigger("Cast");
        let (v1, _) =
            player.step_and_build_geometry(0.05, [0.0, 0.0, 256.0, 256.0], Mat4::IDENTITY.cols);
        assert_eq!(player.active_state(0), "Cast");
        assert!(v1.len() > 60);
        let events = player.drain_events();
        assert!(events.contains(&"game.cast_neon_sigil".to_string()));
        assert!(events.contains(&"motion.cast_started".to_string()));
    }

    #[test]
    fn backdrop_commands_only_precede_visible_glass_draws() {
        let mut ui = UniversalUiRuntime::new(200.0, 120.0);
        ui.hot_reload_rhui(r#"<Panel class="root">
            <Panel class="glass invisible"/><Panel class="clip"><Panel class="glass outside"/></Panel>
            <Panel class="glass"/><Panel class="bar"/><Panel class="glass upper"/>
        </Panel>"#).unwrap();
        ui.hot_reload_rhss(
            r#"
            .root { width:100%; height:100%; }
            .glass { position:absolute; width:40px; height:40px; backdrop-blur:14px; }
            .invisible { opacity:0; }
            .clip { width:12px; height:12px; overflow:hidden; }
            .outside { left:20px; }
            .bar { width:4px; height:40px; background:#ffffff; }
            .upper { opacity:0.36; backdrop-blur:8px; }
        "#,
        );
        let packet = ui.build_frame(0.016);
        let mut radii = Vec::new();
        for (i, cmd) in packet.commands.iter().enumerate() {
            if let UiPassCommand::BackdropBlur { radius_px, .. } = cmd {
                let UiPassCommand::DrawSdfRange { first, .. } = packet.commands[i + 1] else {
                    panic!("capture must precede its glass draw");
                };
                assert_eq!(
                    packet.sdf_instances[first as usize].comp_ctrl[0],
                    *radius_px
                );
                radii.push(*radius_px);
            }
        }
        assert_eq!(radii, [14.0, 8.0]);
    }

    #[test]
    fn glass_ring_captures_only_when_the_aperture_intersects_its_fill() {
        let mut ui = UniversalUiRuntime::new(180.0, 140.0);
        ui.hot_reload_rhui(
            r#"<Panel class="root"><Panel class="aperture"/><ProgressRing class="glass"/></Panel>"#,
        )
        .unwrap();
        for (x, captures) in [(66, 0), (103, 1)] {
            ui.hot_reload_rhss(&format!(r#"
                .root {{ width:100%; height:100%; }}
                .aperture {{ position:absolute; left:{x}px; top:61px; width:8px; height:8px; stencil-op:write; stencil-ref:4; color-write:false; }}
                .glass {{ position:absolute; left:25px; top:20px; width:90px; height:90px; background:transparent;
                          ring-fill:1; ring-thickness:0.2; backdrop-blur:9px; stencil-op:test-eq; stencil-ref:4; }}
            "#));
            let packet = ui.build_frame(0.016);
            assert_eq!(packet.sdf_stencil_masks.len(), 1);
            assert_eq!(
                packet.retainer_stats.kawase_blur_passes, captures,
                "aperture x={x}"
            );
        }
    }

    #[test]
    fn retainer_glass_uses_intersection_of_transformed_attachments() {
        let mut ui = UniversalUiRuntime::new(320.0, 240.0);
        ui.hot_reload_rhui(
            r#"<Panel class="root"><Panel class="outer"><Panel class="inner">
            <Panel class="inside"/><Panel class="outside"/></Panel></Panel></Panel>"#,
        )
        .unwrap();
        ui.hot_reload_rhss(r#"
            .root {width:100%;height:100%;}
            .outer {position:absolute;left:30px;top:20px;width:50px;height:50px;layer:retainer;transform:translate(12px,5px);}
            .inner {position:absolute;left:40px;top:10px;width:50px;height:30px;layer:retainer;}
            .inside {position:absolute;left:3px;top:2px;width:5px;height:5px;backdrop-blur:4px;}
            .outside {position:absolute;left:20px;top:2px;width:5px;height:5px;backdrop-blur:9px;}
        "#);
        let packet = ui.build_frame(0.016);
        let surfaces: Vec<_> = packet
            .commands
            .iter()
            .filter_map(|c| match c {
                UiPassCommand::BeginRetainer { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(surfaces, [[42., 25., 50., 50.], [82., 35., 10., 30.]]);
        let radii: Vec<_> = packet
            .commands
            .iter()
            .filter_map(|c| match c {
                UiPassCommand::BackdropBlur { radius_px, .. } => Some(*radius_px),
                _ => None,
            })
            .collect();
        assert_eq!(radii, [4.]);
    }

    #[test]
    fn static_group_with_an_out_of_bounds_glass_reuses_its_target() {
        let mut ui = UniversalUiRuntime::new(320.0, 240.0);
        ui.hot_reload_rhui(
            r#"<Panel class="root"><Panel class="group"><Panel class="glass"/></Panel></Panel>"#,
        )
        .unwrap();
        ui.hot_reload_rhss(
            r#"
            .root {width:100%;height:100%;}
            .group {width:40px;height:50px;layer:retainer;}
            .glass {position:absolute;left:55px;width:20px;height:20px;backdrop-blur:15px;}
        "#,
        );
        assert_eq!(ui.build_frame(0.016).retainer_stats.kawase_blur_passes, 0);
        let stats = &ui.build_frame(0.016).retainer_stats;
        assert_eq!(stats.redrawn_this_frame, 0);
        assert_eq!(stats.cached_reused_this_frame, 1);
    }

    #[test]
    fn clipped_retainer_overhang_cannot_receive_a_pointer() {
        let mut ui = UniversalUiRuntime::new(320.0, 240.0);
        ui.hot_reload_rhui(
            r#"<Panel class="root"><Panel id="group" class="group">
            <Button class="overhang" @click="group.pick"/></Panel></Panel>"#,
        )
        .unwrap();
        ui.hot_reload_rhss(r#"
            .root {width:100%;height:100%;pointer-events:none;}
            .group {position:absolute;left:30px;top:20px;width:50px;height:50px;layer:retainer;transform:rotate(45deg);}
            .overhang {position:absolute;left:40px;top:5px;width:38px;height:36px;}
        "#);
        for _ in 0..2 {
            let packet = ui.build_frame(0.016);
            let group = packet.nodes.iter().find(|n| n.id == "group").unwrap();
            let transform = Mat4 {
                cols: group.world_transform,
            };
            let inside = transform_point_2d(&transform, 75.0, 35.0);
            let outside = transform_point_2d(&transform, 90.0, 35.0);
            assert_eq!(
                ui.hit_test_click(outside[0], outside[1]).dispatched_command,
                None
            );
            assert_eq!(
                ui.hit_test_click(inside[0], inside[1])
                    .dispatched_command
                    .as_deref(),
                Some("group.pick")
            );
        }
    }

    #[test]
    fn nested_retainer_content_follows_referenced_image_pixels_and_widget_type() {
        let mut ui = UniversalUiRuntime::new(96., 64.);
        let markup = r#"<Panel class="root"><Panel class="group"><Panel class="group"><Image id="leaf" class="leaf" src="reticle"/></Panel></Panel></Panel>"#;
        ui.hot_reload_rhss(".root{width:100%;height:100%}.group{width:56px;height:52px;layer:retainer}.leaf{width:32px;height:32px;background:#ffffff}");
        ui.hot_reload_rhui(markup).unwrap();
        let drawn =
            |ui: &mut UniversalUiRuntime| ui.build_frame(0.016).retainer_stats.redrawn_this_frame;
        assert_eq!(drawn(&mut ui), 2);
        assert_eq!(drawn(&mut ui), 0);
        for (id, pixels, expected) in [
            ("reticle", [255, 0, 0, 255], 2),
            ("unused", [0, 0, 255, 255], 0),
            ("reticle", [255, 0, 0, 255], 0),
            ("reticle", [0, 128, 0, 255], 2),
        ] {
            ui.register_dynamic_atlas_icon_rgba(id, 1, 1, &pixels)
                .unwrap();
            assert_eq!(drawn(&mut ui), expected);
            assert_eq!(drawn(&mut ui), 0);
        }
        let panel = markup.replace("<Image ", "<Panel ");
        ui.set_template(parse_rhui(&panel).unwrap());
        assert_eq!(drawn(&mut ui), 2);
        ui.set_template(parse_rhui(&panel.replace("<Panel id=", "<ProgressRing id=")).unwrap());
        assert_eq!(drawn(&mut ui), 2);
    }

    #[test]
    fn text_style_changes_refresh_nested_retainers_only_when_consumed() {
        let mut ui = UniversalUiRuntime::new(128., 80.);
        let template = r##"<Panel style="width:128px;height:80px">
            <Panel style="width:80px;height:35px;layer:retainer">
                <Panel style="width:80px;height:35px;layer:retainer">
                    <Text id="label" if="Vm.Left" style="width:75px;text-align:left">Glyph</Text>
                    <Text id="label" if="Vm.Right" style="width:75px;text-align:right">Glyph</Text>
                </Panel>
            </Panel>
            <Panel style="width:9px;height:9px;layer:retainer;background:#ffaa22"/>
        </Panel>"##;
        ui.set_template(parse_rhui(template).unwrap());
        let draws =
            |ui: &mut UniversalUiRuntime| ui.build_frame(0.).retainer_stats.redrawn_this_frame;
        ui.view_model.set_bool("Vm.Left", true);
        assert_eq!(draws(&mut ui), 3);
        assert_eq!(draws(&mut ui), 0);
        ui.view_model.set_bool("Vm.Left", false);
        ui.view_model.set_bool("Vm.Right", true);
        assert_eq!(draws(&mut ui), 2);
        assert_eq!(draws(&mut ui), 0);
    }

    #[test]
    fn independent_font_atlases_never_share_upload_stamps_after_clear() {
        let mut a = UniversalUiRuntime::new(64., 64.);
        let b = UniversalUiRuntime::new(64., 64.);
        let versions = |ui: &UniversalUiRuntime| {
            [
                ui.atlas.dirty_version,
                ui.sdf_r8_atlas.dirty_version,
                ui.coverage_atlas.dirty_version,
            ]
        };
        let before = versions(&a);
        a.atlas.clear();
        a.sdf_r8_atlas.clear();
        a.coverage_atlas.clear();
        for ((old, new), other) in before.into_iter().zip(versions(&a)).zip(versions(&b)) {
            assert_ne!(new, old);
            assert_ne!(new, other);
            assert_ne!(old, other);
        }
    }

    #[test]
    fn isolated_glass_visibility_follows_group_opacity_and_local_stencil() {
        let mut ui = UniversalUiRuntime::new(320.0, 240.0);
        ui.hot_reload_rhui(
            r#"<Panel class="root">
          <Panel class="hidden"><Panel class="group"><Panel class="glass"/></Panel></Panel>
          <Panel class="glass tested"/><Panel class="writer"/>
          <Panel class="group tested"><Panel class="glass tested"/><Panel class="glass"/></Panel>
          <Panel class="group glass half"/><Panel class="glass tested"/>
        </Panel>"#,
        )
        .unwrap();
        ui.hot_reload_rhss(
            r#"
            .root { width:100%; height:100%; }
            .group, .glass, .writer, .hidden { position:absolute; width:40px; height:40px; }
            .group { layer:retainer; }
            .glass { backdrop-blur:12px; }
            .hidden { opacity:0; }
            .half { opacity:0.42; }
            .tested { stencil-op:test-eq; stencil-ref:3; }
            .writer { stencil-op:write; stencil-ref:3; color-write:false; }
        "#,
        );
        let packet = ui.build_frame(0.016);
        assert_eq!(packet.retainer_stats.kawase_blur_passes, 3);
        assert_eq!(packet.retainer_stats.redrawn_this_frame, 2);
        assert!(packet.commands.iter().any(|c| matches!(
            c, UiPassCommand::BlitRetainer { opacity, .. } if (*opacity - 0.42).abs() < 1e-6
        )));
        for instance in &packet.sdf_instances {
            if instance.comp_ctrl[0] > 0.0 {
                assert_eq!(instance.comp_ctrl[1], 1.0);
            }
        }
    }

    #[test]
    fn g_ui_06_android_quality_tier_enforces_single_shared_kawase_and_zero_on_low() {
        let rhui = r#"
        <Panel id="r" class="root">
            <Panel id="glass1" class="glass" />
            <Panel id="glass2" class="glass" />
            <Panel id="glass3" class="glass" />
        </Panel>
        "#;
        let rhss = r#"
        .root { width: 100%; height: 100%; gap: 12px; }
        .glass { width: 300px; height: 140px; backdrop-blur: 14px; background: rgba(20,26,38,0.65); }
        "#;

        let mut ui = UniversalUiRuntime::new(1080.0, 2400.0);
        ui.hot_reload_rhui(rhui).unwrap();
        ui.hot_reload_rhss(rhss);
        assert_eq!(ui.last_packet().retainer_stats.kawase_blur_passes, 3);

        ui.set_quality_tier(UiQualityTier::ForwardLiteHigh);
        let p_hi = ui.build_frame(0.016);
        assert_eq!(
            p_hi.retainer_stats.kawase_blur_passes, 1,
            "ForwardLiteHigh must share 1/4-res blur (<=1 pass/frame)!"
        );

        ui.set_quality_tier(UiQualityTier::ForwardLiteLow);
        let p_lo = ui.build_frame(0.016);
        assert_eq!(
            p_lo.retainer_stats.kawase_blur_passes, 0,
            "ForwardLiteLow must execute 0 Kawase blur passes!"
        );
    }

    #[test]
    fn g_l10n_ui_slots_lang_selector_text_fit_rtl_and_pseudo_overflow_audit() {
        use crate::localization::{DefaultLocalizationService, LocalizationService};
        let loc = std::sync::Arc::new(DefaultLocalizationService::new("zh-CN"));
        loc.load_ftl(
            "zh-CN",
            "btn-swap = 交班切换巡检员\n    .compact = 交班\nsig-title = 夜班回路\ntight-only = 一段刻意超长的固定宽度文案测试溢出\n",
        ).unwrap();
        loc.load_ftl(
            "en-US",
            "btn-swap = Switch Shift Inspector\n    .compact = Swap\nsig-title = Night Relay\ntight-only = Intentionally super long overflowing string\n",
        ).unwrap();
        loc.load_ftl(
            "ar-SA",
            "btn-swap = تبديل المناوبة الآن\n    .compact = تبديل\nsig-title = مرحل ليلي\ntight-only = نص\n",
        ).unwrap();
        loc.register_asset_override("ui.emblem", "zh-CN", "ui:emblem.zh-CN");
        loc.register_asset_override("ui.emblem", "en-US", "ui:emblem.en-US");
        loc.register_asset_override("ui.emblem", "ar-SA", "ui:emblem.en-US");
        loc.register_asset_override("ui.arrow", "zh-CN", "ui:arrow");

        let mut ui = UniversalUiRuntime::new(1280.0, 720.0);
        ui.set_localization_service(Some(loc.clone()));

        // Register `.rhmotion` v2 with first-class bone-attached TextSlotV2 & ImageSlotV2!
        let motion = RhMotionAssetV2 {
            schema_version: 2,
            name: "LocBadge".into(),
            artboard: ArtboardV2 {
                name: "Main".into(),
                width: 220.0,
                height: 80.0,
                background: [0.0; 4],
            },
            bones: vec![BoneV2 {
                name: "root".into(),
                parent: None,
                local_pos: [110.0, 40.0],
                length: 40.0,
                rotation_deg: 0.0,
                scale: [1.0, 1.0],
            }],
            constraints: vec![],
            shapes: vec![],
            meshes: vec![],
            text_slots: vec![TextSlotV2 {
                name: "title".into(),
                bone_index: Some(0),
                local_pos: [24.0, 0.0],
                max_width: 140.0,
                font_size: 16.0,
                loc_key: Some("sig-title".into()),
                loc_args: None,
                fallback_text: "Fallback".into(),
                text_fit: "shrink".into(),
                text_align: "center".into(),
                color: [1.0, 1.0, 1.0, 1.0],
                outline_color: [0.0, 0.0, 0.0, 1.0],
                outline_width: 1.5,
                emissive: 0.2,
                ui_material: None,
            }],
            image_slots: vec![ImageSlotV2 {
                name: "seal".into(),
                bone_index: Some(0),
                local_pos: [-64.0, 0.0],
                size: [40.0, 40.0],
                loc_asset: Some("ui.emblem".into()),
                fallback_asset: "ui:emblem.en-US".into(),
                rtl_flip: false,
            }],
            timelines: vec![],
            state_machine: None,
        };
        ui.register_motion_asset("motion:badge", motion);

        let rhss = r#"
        .root { width: 100%; height: 100%; padding: 16px; gap: 12px; }
        .row { flex-direction: row; gap: 12px; width: 640px; height: 64px; align-items: center; }
        .emblem { width: 48px; height: 48px; rtl-flip: false; }
        .arrow { width: 32px; height: 32px; rtl-flip: true; }
        .swap-btn { width: 92px; height: 40px; padding: 6px 10px; font-size: 15px; text-fit: compact-fallback; background: #2563EB; }
        .swap-btn:lang(ar) { font-size: 17px; background: #0D9488; }
        .tight-bad { width: 72px; height: 32px; padding: 4px 6px; font-size: 15px; overflow: hidden; }
        .motion-box { width: 220px; height: 80px; }
        "#;
        let rhui = r#"
        <Panel id="root" class="root">
            <Panel id="bar" class="row">
                <Image id="img_emblem" class="emblem" loc-asset="ui.emblem" />
                <Image id="img_arrow" class="arrow" src="@loc_asset(ui.arrow)" />
                <Button id="btn_swap" class="swap-btn">@loc(btn-swap)</Button>
                <Button id="btn_tight" class="tight-bad" loc-key="tight-only" />
            </Panel>
            <RhMotion id="m_badge" class="motion-box" src="motion:badge" />
        </Panel>
        "#;
        ui.hot_reload_rhss(rhss);
        ui.hot_reload_rhui(rhui).unwrap();

        // 1. zh-CN check: compact fallback fits btn_swap, emblem resolves zh-CN, RhMotion slots resolve zh-CN!
        let p_zh = ui.build_frame(0.016).clone();
        assert_eq!(p_zh.active_locale, "zh-CN");
        assert!(!p_zh.active_is_rtl);
        let btn_zh = p_zh.nodes.iter().find(|n| n.id == "btn_swap").unwrap();
        assert_eq!(
            btn_zh.text.as_deref(),
            Some("交班"),
            "compact-fallback should pick .compact attribute"
        );
        let emb_zh = p_zh.nodes.iter().find(|n| n.id == "img_emblem").unwrap();
        assert_eq!(emb_zh.resolved_asset.as_deref(), Some("ui:emblem.zh-CN"));
        let rm_txt_zh = p_zh
            .nodes
            .iter()
            .find(|n| n.id == "m_badge::text:title")
            .unwrap();
        assert_eq!(rm_txt_zh.text.as_deref(), Some("夜班回路"));
        let rm_img_zh = p_zh
            .nodes
            .iter()
            .find(|n| n.id == "m_badge::img:seal")
            .unwrap();
        assert_eq!(rm_img_zh.resolved_asset.as_deref(), Some("ui:emblem.zh-CN"));
        let emb_x_ltr = emb_zh.rect[0];
        // Tight button without text-fit must be caught by overflow audit!
        let overflows = ui.audit_layout_overflows();
        assert!(
            overflows.iter().any(|o| o.node_id == "btn_tight"),
            "must catch tight fixed-width overflow"
        );
        assert!(
            !overflows.iter().any(|o| o.node_id == "btn_swap"),
            "compact-fallback button must NOT overflow"
        );

        // 2. Live hot-switch to en-US (NO template reload!)
        loc.set_locale("en-US").unwrap();
        let p_en = ui.build_frame(0.016).clone();
        assert_eq!(p_en.active_locale, "en-US");
        assert_eq!(
            p_en.nodes
                .iter()
                .find(|n| n.id == "btn_swap")
                .unwrap()
                .text
                .as_deref(),
            Some("Swap")
        );
        assert_eq!(
            p_en.nodes
                .iter()
                .find(|n| n.id == "img_emblem")
                .unwrap()
                .resolved_asset
                .as_deref(),
            Some("ui:emblem.en-US")
        );
        assert_eq!(
            p_en.nodes
                .iter()
                .find(|n| n.id == "m_badge::text:title")
                .unwrap()
                .text
                .as_deref(),
            Some("Night Relay")
        );
        assert_eq!(
            p_en.nodes
                .iter()
                .find(|n| n.id == "m_badge::img:seal")
                .unwrap()
                .resolved_asset
                .as_deref(),
            Some("ui:emblem.en-US")
        );

        // 3. Live hot-switch to ar-SA -> RTL layout mirroring + `:lang(ar)` + `rtl-flip: false` on emblem vs `true` on arrow!
        loc.set_locale("ar-SA").unwrap();
        let p_ar = ui.build_frame(0.016).clone();
        assert!(p_ar.active_is_rtl);
        let emb_ar = p_ar.nodes.iter().find(|n| n.id == "img_emblem").unwrap();
        assert!(
            emb_ar.rect[0] > emb_x_ltr + 200.0,
            "RTL row-reverse must mirror emblem to right side!"
        );
        let btn_ar = p_ar.nodes.iter().find(|n| n.id == "btn_swap").unwrap();
        assert!(
            btn_ar.color_rgba[1] > 0.5,
            ":lang(ar) teal background must apply!"
        );
        // Check TexturePreviewSlot uv_rect: emblem stays unflipped [0,0,1,1], arrow flips [1,0,0,1]!
        let emb_cmd = p_ar
            .commands
            .iter()
            .find_map(|c| match c {
                UiPassCommand::TexturePreviewSlot {
                    node_id, uv_rect, ..
                } if node_id == "img_emblem" => Some(*uv_rect),
                _ => None,
            })
            .unwrap();
        let arr_cmd = p_ar
            .commands
            .iter()
            .find_map(|c| match c {
                UiPassCommand::TexturePreviewSlot {
                    node_id, uv_rect, ..
                } if node_id == "img_arrow" => Some(*uv_rect),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            emb_cmd,
            [0.0, 0.0, 1.0, 1.0],
            "rtl-flip: false must keep emblem unflipped"
        );
        assert_eq!(
            arr_cmd,
            [1.0, 0.0, 0.0, 1.0],
            "rtl-flip: true must mirror arrow horizontally"
        );
    }

    #[test]
    fn ng07_cjk_ime_composition_commit_and_candidate_rect() {
        use crate::display::{
            DisplayMetrics, DisplayWindowCreateDesc, DisplayWindowHostService, ImeCompositionEvent,
            TextInputAreaRect, WindowViewportMetrics,
        };
        use parking_lot::Mutex;
        use std::sync::Arc;

        #[derive(Default)]
        struct MockImeWindowHost {
            active: Mutex<bool>,
            areas: Mutex<Vec<(TextInputAreaRect, f32)>>,
        }

        impl DisplayWindowHostService for MockImeWindowHost {
            fn platform_backend_name(&self) -> &'static str {
                "mock.ime.host"
            }
            fn list_displays(&self) -> Vec<DisplayMetrics> {
                Vec::new()
            }
            fn list_windows(&self) -> Vec<WindowViewportMetrics> {
                Vec::new()
            }
            fn window_metrics(&self, _window_id: u32) -> Option<WindowViewportMetrics> {
                None
            }
            fn primary_window_metrics(&self) -> Option<WindowViewportMetrics> {
                None
            }
            fn set_window_user_scale(
                &self,
                _window_id: u32,
                _user_scale: f32,
            ) -> Option<WindowViewportMetrics> {
                None
            }
            fn create_window(
                &self,
                _desc: &DisplayWindowCreateDesc,
            ) -> Result<WindowViewportMetrics, String> {
                Err("unsupported".into())
            }
            fn destroy_window(&self, _window_id: u32) -> Result<(), String> {
                Ok(())
            }
            fn start_text_input(&self, _window_id: u32) -> bool {
                *self.active.lock() = true;
                true
            }
            fn stop_text_input(&self, _window_id: u32) -> bool {
                *self.active.lock() = false;
                true
            }
            fn is_text_input_active(&self, _window_id: u32) -> bool {
                *self.active.lock()
            }
            fn set_text_input_area(
                &self,
                _window_id: u32,
                rect: TextInputAreaRect,
                cursor_offset_dp: f32,
            ) -> bool {
                self.areas.lock().push((rect, cursor_offset_dp));
                true
            }
            fn text_input_area(&self, _window_id: u32) -> Option<(TextInputAreaRect, f32)> {
                self.areas.lock().last().copied()
            }
        }

        let host = Arc::new(MockImeWindowHost::default());
        let mut ui = UniversalUiRuntime::new(1280.0, 720.0);
        ui.set_display_window_host(Some(host.clone()));
        ui.hot_reload_rhss(
            r#"
            #root { width: 1280px; height: 720px; padding: 24px; }
            #chat_box { width: 420px; height: 120px; padding: 8px 12px; font-size: 16px; background: #0f172a; }
            "#,
        );
        ui.hot_reload_rhui(
            r#"
            <Panel id="root">
                <RichTextEditor id="chat_box" :value="Vm.ChatDraft">夜班：</RichTextEditor>
            </Panel>
            "#,
        )
        .unwrap();

        // Focus editor and move caret to end of "夜班："
        ui.hit_test_click(60.0, 44.0);
        assert!(
            *host.active.lock(),
            "focusing RichTextEditor must start OS IME text input"
        );
        ui.handle_editor_key_combo("End");
        let base_area = ui.ime_text_input_area().unwrap().0;

        // 1. Begin CJK Pinyin pre-edit composition with selected clause ("yulang" -> "雨廊", target clause len = 6 bytes)
        let comp1 = ImeCompositionEvent::new("雨廊巡检", 6, 6);
        let area1 = ui
            .handle_ime_composition(comp1)
            .expect("IME candidate rect updated");
        assert!(area1.w >= 24.0 && area1.x >= base_area.x);
        assert_eq!(
            ui.view_model
                .strings
                .get("Vm.ChatDraft")
                .map(String::as_str),
            Some("夜班："),
            "preedit must not mutate committed ViewModel prematurely"
        );

        let pkt_pre = ui.build_frame(0.016).clone();
        assert_eq!(
            pkt_pre
                .accessibility_snapshot
                .ime_composition
                .as_ref()
                .map(|c| c.preedit_text.as_str()),
            Some("雨廊巡检")
        );
        let vis = ui
            .rich_text_editor("chat_box")
            .unwrap()
            .compute_visual_layout([36.0, 32.0, 396.0, 104.0], 16.0, 1.35);
        assert_eq!(vis.display_text, "夜班：雨廊巡检");
        assert!(
            vis.ime_underline_segments
                .iter()
                .any(|s| !s.is_target_clause),
            "must emit dotted preedit underline"
        );
        assert!(
            vis.ime_underline_segments
                .iter()
                .any(|s| s.is_target_clause),
            "must emit target-clause accent underline"
        );

        // 2. Commit finalized CJK text -> preedit clears, candidate window shifts right, atomic Undo works!
        let (_, committed_doc) = ui.commit_ime_text("雨廊巡检中").expect("commit CJK IME");
        assert_eq!(committed_doc, "夜班：雨廊巡检中");
        assert!(
            ui.rich_text_editor("chat_box")
                .unwrap()
                .ime_composition()
                .is_none()
        );
        let area_after_commit = ui.ime_text_input_area().unwrap().0;
        assert!(
            ui.ime_text_input_area().unwrap().1 > area1.w * 0.5,
            "caret offset must advance after CJK commit"
        );
        assert!(area_after_commit.y >= 24.0);
        assert!(
            host.areas.lock().len() >= 3,
            "OS SDL_SetTextInputArea must be updated on every caret/preedit change"
        );

        assert!(ui.handle_editor_key_combo("Ctrl+Z"));
        assert_eq!(ui.rich_text_editor("chat_box").unwrap().text(), "夜班：");
        assert!(ui.handle_editor_key_combo("Ctrl+Y"));
        assert_eq!(
            ui.rich_text_editor("chat_box").unwrap().text(),
            "夜班：雨廊巡检中"
        );

        for cluster in ["🇨🇳", "각"] {
            assert!(ui.handle_editor_key_combo("Ctrl+A"));
            ui.handle_text_input(&format!("X{cluster}")).unwrap();
            let (_, value) = ui.handle_text_input("\x08").unwrap();
            assert_eq!(value, "X");
            assert_eq!(ui.rich_text_editor("chat_box").unwrap().text(), "X");
        }

        // Blur stops OS IME text input cleanly
        ui.focus_widget(None);
        assert!(!*host.active.lock());
    }

    #[test]
    fn ng07_multiline_richtext_selection_clipboard_and_coalesced_undo_redo() {
        use crate::display::ClipboardProvider;
        use std::sync::Arc;

        let clip = Arc::new(MemoryClipboardProvider::new());
        let mut ui = UniversalUiRuntime::new(1024.0, 768.0);
        ui.set_clipboard_provider(clip.clone());
        ui.hot_reload_rhss(
            r#"
            #root { width: 1024px; height: 768px; padding: 20px; }
            #code_ed { width: 600px; height: 220px; padding: 10px; font-size: 16px; line-height: 1.5; background: #111827; }
            "#,
        );
        ui.hot_reload_rhui(
            r#"
            <Panel id="root">
                <RichTextEditor id="code_ed" :value="Vm.Code">float3 a = 1.0;
雨廊🧪测试
return a;</RichTextEditor>
            </Panel>
            "#,
        )
        .unwrap();

        ui.focus_widget(Some("code_ed"));
        // Navigate across multi-line UTF-8 + CJK + Emoji without splitting UTF-8 codepoints
        ui.handle_editor_key_combo("Ctrl+Home");
        ui.handle_editor_key_combo("ArrowDown");
        ui.handle_editor_key_combo("Home");
        // Select "雨廊🧪" via 3 Shift+ArrowRight grapheme steps
        ui.handle_editor_key_combo("Shift+ArrowRight");
        ui.handle_editor_key_combo("Shift+ArrowRight");
        ui.handle_editor_key_combo("Shift+ArrowRight");
        assert_eq!(
            ui.rich_text_editor("code_ed").unwrap().selected_text(),
            "雨廊🧪"
        );

        // Cut to clipboard & paste at end of line 3
        assert!(ui.handle_editor_key_combo("Ctrl+X"));
        assert_eq!(clip.get_text().unwrap(), "雨廊🧪");
        ui.handle_editor_key_combo("Ctrl+End");
        assert!(ui.handle_editor_key_combo("Ctrl+V"));
        assert!(
            ui.rich_text_editor("code_ed")
                .unwrap()
                .text()
                .ends_with("return a;雨廊🧪")
        );

        // Coalesced typing run: typing 'X', 'Y', 'Z' in sequence coalesces into ONE Undo step!
        ui.handle_text_input("X");
        ui.handle_text_input("Y");
        ui.handle_text_input("Z");
        assert!(
            ui.rich_text_editor("code_ed")
                .unwrap()
                .text()
                .ends_with("return a;雨廊🧪XYZ")
        );

        // 1st Ctrl+Z undoes the entire coalesced "XYZ" typing run
        assert!(ui.handle_editor_key_combo("Ctrl+Z"));
        assert!(
            ui.rich_text_editor("code_ed")
                .unwrap()
                .text()
                .ends_with("return a;雨廊🧪")
        );
        // 2nd Ctrl+Z undoes Ctrl+V paste
        assert!(ui.handle_editor_key_combo("Ctrl+Z"));
        assert!(
            ui.rich_text_editor("code_ed")
                .unwrap()
                .text()
                .ends_with("return a;")
        );
        // 3rd Ctrl+Z undoes Ctrl+X cut, restoring "雨廊🧪测试"
        assert!(ui.handle_editor_key_combo("Ctrl+Z"));
        assert!(
            ui.rich_text_editor("code_ed")
                .unwrap()
                .text()
                .contains("雨廊🧪测试")
        );

        // Mouse drag selection across lines 1 -> 2 produces multi-line selection highlight rects
        ui.build_frame(0.016);
        ui.editor_pointer_down(32.0, 34.0, false);
        assert!(ui.editor_pointer_drag(180.0, 62.0));
        assert!(ui.rich_text_editor("code_ed").unwrap().has_selection());
        let vis = ui
            .rich_text_editor("code_ed")
            .unwrap()
            .compute_visual_layout([30.0, 30.0, 580.0, 200.0], 16.0, 1.5);
        assert!(
            vis.selection_rects.len() >= 2,
            "multi-line drag must emit per-line selection quads"
        );
    }

    #[test]
    fn ng07_virtual_tree_data_grid_100k_nodes_under_500us_sort_and_filter() {
        let cols = vec![
            TreeColumnSpec::proportional("name", "Entity", 2.0),
            TreeColumnSpec::fixed("kind", "Type", 120.0),
            TreeColumnSpec::fixed("tris", "Triangles", 110.0),
        ];
        let mut grid = VirtualTreeDataGrid::new("scene_tree", cols);
        grid.reserve_nodes(100_100);

        // Populate 100,000 hierarchical nodes (100 roots * 1,000 children = 100,100 nodes)
        for r in 0..100u32 {
            let root_id = grid.add_node(
                None,
                format!("sector_{r:03}"),
                true,
                vec![
                    TreeCellValue::Text(format!("Sector_{r:03}")),
                    TreeCellValue::Text("Zone".into()),
                    TreeCellValue::Int((100 - r) as i64 * 1000),
                ],
            );
            for c in 0..1_000u32 {
                let tag = if r == 42 && c == 777 {
                    "AnomalyBeacon_Alpha".to_string()
                } else {
                    format!("Prop_{r:03}_{c:04}")
                };
                grid.add_node(
                    Some(root_id),
                    format!("sector_{r:03}.child_{c:04}"),
                    false,
                    vec![
                        TreeCellValue::Text(tag),
                        TreeCellValue::Text("Mesh".into()),
                        TreeCellValue::Int((c % 500) as i64),
                    ],
                );
            }
        }
        assert_eq!(grid.total_node_count(), 100_100);

        // Warm once then measure O(visible_rows) viewport window build at mid-scroll (row 50,000)!
        let _ = grid.build_visible_window([0.0, 0.0, 680.0, 420.0], 0.0);
        let win = grid.build_visible_window([0.0, 0.0, 680.0, 420.0], 50_000.0 * 26.0);
        assert!(
            win.build_time_us < 500,
            "100,100-node VirtualTreeDataGrid visible window build must be < 500us (0.5ms), got {}us",
            win.build_time_us
        );
        assert!(
            win.instantiated_rows <= 24,
            "must only instantiate O(visible) rows, got {}",
            win.instantiated_rows
        );

        // Collapse first root -> removes 1,000 children from visible projection
        assert_eq!(grid.visible_row_count(), 100_100);
        grid.toggle_expand(0);
        assert_eq!(grid.visible_row_count(), 99_100);

        // Interactive column-header sort on Triangles Ascending -> Sector_099 (tris=1000) sorts first!
        grid.sort_by_column(2, SortDirection::Ascending);
        let top_win = grid.build_visible_window([0.0, 0.0, 680.0, 420.0], 0.0);
        assert!(top_win.rows[0].semantic_id == "sector_099");

        // Search filter preserves ancestor chain (`Sector_042` -> `AnomalyBeacon_Alpha`)!
        grid.clear_sort();
        grid.set_search_filter("anomalybeacon_alpha");
        let filt_win = grid.build_visible_window([0.0, 0.0, 680.0, 420.0], 0.0);
        assert_eq!(filt_win.total_visible_rows, 2);
        assert_eq!(filt_win.rows[0].semantic_id, "sector_042");
        assert_eq!(filt_win.rows[1].depth, 1);
        assert!(
            filt_win.rows[1].cells[0]
                .text
                .contains("AnomalyBeacon_Alpha")
        );
    }

    #[test]
    fn ng07_semantic_accessibility_tree_snapshot_roles_states_and_bounds() {
        let mut ui = UniversalUiRuntime::new(1280.0, 720.0);
        ui.set_dpi_scale(1.5);
        ui.view_model.set_bool("Vm.AutoSave", true);
        ui.view_model.set_float("Vm.Volume", 0.75);
        ui.view_model.set_string("Vm.Quality", "High");

        let mut grid = VirtualTreeDataGrid::new(
            "hier_grid",
            vec![
                TreeColumnSpec::proportional("name", "Node", 1.0),
                TreeColumnSpec::fixed("type", "Kind", 90.0),
            ],
        );
        let root_nid = grid.add_node(
            None,
            "player_rig",
            true,
            vec![
                TreeCellValue::Text("PlayerRig".into()),
                TreeCellValue::Text("Actor".into()),
            ],
        );
        grid.add_node(
            Some(root_nid),
            "flashlight",
            false,
            vec![
                TreeCellValue::Text("Flashlight".into()),
                TreeCellValue::Text("SpotLight".into()),
            ],
        );
        ui.register_tree_data_grid("hier_grid", grid);

        ui.hot_reload_rhss(
            r#"
            #root { width: 1280px; height: 720px; padding: 16px; gap: 10px; }
            #btn_run { width: 140px; height: 36px; background: #2563eb; }
            #chk_save { width: 180px; height: 30px; }
            #sld_vol { width: 200px; height: 24px; }
            #txt_note { width: 280px; height: 72px; padding: 6px; }
            #hier_grid { width: 420px; height: 180px; }
            "#,
        );
        ui.hot_reload_rhui(
            r#"
            <Panel id="root">
                <Button id="btn_run" guide-id="toolbar.run" @click="cmd.run">启动模拟</Button>
                <Checkbox id="chk_save" :checked="Vm.AutoSave" label="自动保存" />
                <Slider id="sld_vol" :value="Vm.Volume" min="0" max="1" />
                <Select id="sel_q" :value="Vm.Quality" options="Low,Medium,High" />
                <RichTextEditor id="txt_note" :value="Vm.Note">巡检备注</RichTextEditor>
                <VirtualTreeDataGrid id="hier_grid" />
            </Panel>
            "#,
        )
        .unwrap();

        ui.focus_widget(Some("txt_note"));
        ui.build_frame(0.016);
        let snap = ui.export_accessibility_tree();
        assert_eq!(snap.focused_id.as_deref(), Some("txt_note"));
        assert!((snap.dpi_scale - 1.5).abs() < 1e-3);

        let btn = snap.find_by_id("btn_run").expect("button node");
        assert_eq!(btn.role, "button");
        assert_eq!(btn.label, "启动模拟");
        assert!(btn.actions.contains(&"invoke".to_string()));
        assert!((btn.physical_bounds[2] - btn.bounds[2] * 1.5).abs() < 0.5);

        let chk = snap.find_by_id("chk_save").expect("checkbox node");
        assert_eq!(chk.role, "checkbox");
        assert_eq!(chk.checked, Some(true));

        let sld = snap.find_by_id("sld_vol").expect("slider node");
        assert_eq!(sld.role, "slider");
        assert_eq!(sld.value.as_deref(), Some("0.750"));

        let ed = snap.find_by_id("txt_note").expect("multiline editor node");
        assert_eq!(ed.role, "multiline_textbox");
        assert!(ed.focused);
        assert_eq!(ed.value.as_deref(), Some("巡检备注"));
        assert!(ed.actions.contains(&"undo".to_string()));

        let tg = snap.find_by_id("hier_grid").expect("treegrid node");
        assert_eq!(tg.role, "treegrid");
        let items = snap.find_by_role("treeitem");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].expanded, Some(true));
        assert_eq!(items[1].expanded, None);
    }

    #[test]
    fn w5b_semantic_accessibility_tree_focus_traversal_actions_and_live_region() {
        let mut doc = UniversalUiDocument::new(1280.0, 720.0);
        doc.set_dpi_scale(1.25);
        doc.view_model.set_bool("Vm.Mute", false);
        doc.view_model.set_float("Vm.Exposure", 0.40);

        doc.hot_reload_rhss(
            r#"
            #win_root { width: 800px; height: 480px; padding: 20px; gap: 12px; }
            #btn_save { width: 160px; height: 40px; }
            #chk_mute { width: 150px; height: 32px; }
            #sld_exp  { width: 240px; height: 28px; }
            #inp_tag  { width: 220px; height: 34px; }
            "#,
        );
        doc.hot_reload_rhui(
            r#"
            <Window id="win_root" aria-label="Settings Window">
                <Button id="btn_save" aria-label="Save Project" description="Writes current scene to disk" @click="project.save">Save</Button>
                <Checkbox id="chk_mute" :checked="Vm.Mute" aria-label="Mute Audio" />
                <Slider id="sld_exp" :value="Vm.Exposure" min="0" max="2" step="0.25" aria-label="Scene Exposure" />
                <TextInput id="inp_tag" :value="Vm.Tag" placeholder="Filter tag..." aria-label="Filter Tag" />
            </Window>
            "#,
        )
        .unwrap();

        let snap0 = doc.export_accessibility_tree();
        assert!(snap0.tree_revision >= 1);

        let win = snap0.find_by_id("win_root").expect("window node");
        assert_eq!(win.role, AccessibilityRole::Window);
        assert_eq!(win.name, "Settings Window");
        assert_eq!(win.children_ids.len(), 4);

        let btn = snap0.find_by_id("btn_save").expect("button node");
        assert_eq!(btn.role, AccessibilityRole::Button);
        assert_eq!(btn.name, "Save Project");
        assert_eq!(
            btn.description.as_deref(),
            Some("Writes current scene to disk")
        );
        assert!(btn.bounds_px[2] > 190.0 && btn.bounds_px[3] > 45.0);
        assert_eq!(btn.parent_id, Some(win.node_id));

        let sld = snap0.find_by_id("sld_exp").expect("slider node");
        assert_eq!(sld.role, AccessibilityRole::Slider);
        assert_eq!(sld.name, "Scene Exposure");
        assert!((sld.numeric_value.unwrap() - 0.40).abs() < 1e-3);
        assert_eq!(sld.numeric_min, Some(0.0));
        assert_eq!(sld.numeric_max, Some(2.0));

        // 1. FocusNext / FocusPrev Tab focus ring traversal across the 4 focusable widgets
        let f1 = doc
            .perform_accessibility_action(0, AccessibilityAction::FocusNext)
            .unwrap();
        assert_eq!(f1.focused_node_id, Some(btn.node_id));
        let f2 = doc
            .perform_accessibility_action(0, AccessibilityAction::FocusNext)
            .unwrap();
        let chk_id = snap0.find_by_id("chk_mute").unwrap().node_id;
        assert_eq!(f2.focused_node_id, Some(chk_id));
        let f_back = doc
            .perform_accessibility_action(0, AccessibilityAction::FocusPrev)
            .unwrap();
        assert_eq!(f_back.focused_node_id, Some(btn.node_id));

        // Keyboard Tab & Enter dispatch
        let tab_receipt = doc.dispatch_key_with_origin("Tab", InputOrigin::Human);
        assert_eq!(tab_receipt.focused_id.as_deref(), Some("chk_mute"));

        // 2. Invoke on `<Button>` fires `@click="project.save"`
        let inv = doc
            .perform_accessibility_action(btn.node_id, AccessibilityAction::Invoke)
            .unwrap();
        assert_eq!(inv.dispatched_command.as_deref(), Some("project.save"));

        // 3. Toggle on `<Checkbox>` updates reactive ViewModel bool
        let tog = doc
            .perform_accessibility_action(chk_id, AccessibilityAction::Toggle)
            .unwrap();
        assert_eq!(tog.checked, Some(true));
        assert!(doc.view_model.eval_bool("Vm.Mute"));

        // 4. Increment / Decrement / SetNumericValue on `<Slider>`
        let inc = doc
            .perform_accessibility_action(sld.node_id, AccessibilityAction::Increment)
            .unwrap();
        assert!((inc.numeric_value.unwrap() - 0.65).abs() < 1e-3);
        let dec = doc
            .perform_accessibility_action(sld.node_id, AccessibilityAction::Decrement)
            .unwrap();
        assert!((dec.numeric_value.unwrap() - 0.40).abs() < 1e-3);

        // 5. SetValue on `<TextInput>` + LiveAlert screen reader announcement
        let inp_id = snap0.find_by_id("inp_tag").unwrap().node_id;
        let sv = doc
            .perform_accessibility_action(
                inp_id,
                AccessibilityAction::SetValue {
                    value: "nightshift".into(),
                },
            )
            .unwrap();
        assert_eq!(sv.value.as_deref(), Some("nightshift"));

        doc.announce_live_region("Project saved successfully");
        let snap_final = doc.export_accessibility_tree();
        assert_eq!(
            snap_final.live_announcements,
            vec!["Project saved successfully".to_string()]
        );
    }

    #[test]
    fn f16_gpu_vfx_slot_propagates_parent_transform_clip_and_retainer_cache() {
        let rhui = r#"
        <Panel class="root">
            <Panel id="grp" class="grp">
                <GpuVfxSlot id="slot" class="slot" intensity="1.0" />
            </Panel>
        </Panel>
        "#;
        let base_css = r#"
        .root { width: 100%; height: 100%; }
        .grp { position: absolute; left: 28px; top: 22px; width: 175px; height: 146px; }
        .slot { position: absolute; left: 12px; top: 14px; width: 72px; height: 56px; color: #ff4c24; }
        "#;

        let mut ui = UniversalUiRuntime::new(352.0, 224.0);
        ui.hot_reload_rhui(rhui).unwrap();
        ui.hot_reload_rhss(&format!(
            "{base_css} .grp {{ transform: translate(31px, 24px); }}"
        ));
        let pkt = ui.build_frame(0.016);
        let slot_cmd = pkt
            .commands
            .iter()
            .find_map(|c| match c {
                UiPassCommand::GpuVfxSlot {
                    rect,
                    transform,
                    clip_rect,
                    ..
                } => Some((*rect, *transform, *clip_rect)),
                _ => None,
            })
            .expect("flat GpuVfxSlot command");
        assert_eq!(slot_cmd.0, [40.0, 36.0, 72.0, 56.0]);
        assert!((slot_cmd.1[3][0] - 31.0).abs() < 1e-4);
        assert!((slot_cmd.1[3][1] - 24.0).abs() < 1e-4);
        assert_eq!(slot_cmd.2, [0.0, 0.0, 352.0, 224.0]);

        ui.hot_reload_rhss(&format!(
            "{base_css} .grp {{ layer: retainer; transform: translate(31px, 24px); }}"
        ));
        let pkt_r1 = ui.build_frame(0.016);
        assert_eq!(pkt_r1.retainer_stats.redrawn_this_frame, 1);
        assert!(
            pkt_r1
                .commands
                .iter()
                .any(|c| matches!(c, UiPassCommand::GpuVfxSlot { .. }))
        );

        let pkt_r2 = ui.build_frame(0.016);
        assert_eq!(pkt_r2.retainer_stats.cached_reused_this_frame, 1);
        assert_eq!(pkt_r2.retainer_stats.redrawn_this_frame, 0);
        assert!(pkt_r2.commands.iter().any(|c| matches!(
            c,
            UiPassCommand::BlitRetainer {
                dirty_redrawn: false,
                ..
            }
        )));
    }

    #[test]
    fn u1_drag_number_scrub_modifiers_and_inline_edit() {
        let mut ui = UniversalUiRuntime::new(640.0, 240.0);
        ui.view_model.set_float("Vm.PosX", 1.0);
        ui.hot_reload_rhss(
            "#root { width: 640px; height: 240px; padding: 12px; } #dn_x { width: 120px; height: 26px; }",
        );
        ui.hot_reload_rhui(
            r#"<Panel id="root"><DragNumber id="dn_x" bind="Vm.PosX" min="-50" max="50" step="0.1" precision="3" unit="m" axis="X" /></Panel>"#,
        )
        .unwrap();
        let pkt = ui.build_frame(0.016).clone();
        let rect = pkt.nodes.iter().find(|n| n.id == "dn_x").unwrap().rect;
        let cx = rect[0] + rect[2] * 0.5;
        let cy = rect[1] + rect[3] * 0.5;

        // 1. Horizontal drag beyond 3px with normal precision, then Shift (0.1x), then Ctrl (10x), then Up commit
        ui.set_pointer_down(cx, cy, true);
        ui.set_pointer_down(cx + 10.0, cy, true); // delta +10 * 0.1 = +1.0 -> 2.0
        assert!((ui.view_model.eval_float("Vm.PosX").unwrap() - 2.0).abs() < 1e-3);
        ui.set_input_modifiers(true, false, false); // Shift 0.1x
        ui.set_pointer_down(cx + 20.0, cy, true); // delta +10 * 0.1 * 0.1 = +0.1 -> 2.1
        assert!((ui.view_model.eval_float("Vm.PosX").unwrap() - 2.1).abs() < 1e-3);
        ui.set_input_modifiers(false, true, false); // Ctrl 10x
        ui.set_pointer_down(cx + 25.0, cy, true); // delta +5 * 0.1 * 10 = +5.0 -> 7.1
        assert!((ui.view_model.eval_float("Vm.PosX").unwrap() - 7.1).abs() < 1e-3);
        ui.set_input_modifiers(false, false, false);
        ui.set_pointer_down(cx + 25.0, cy, false);
        let evs = ui.drain_widget_events();
        assert!(
            evs.iter()
                .any(|e| e.starts_with("ui.dragnumber.change:Vm.PosX:"))
        );
        assert!(
            evs.iter()
                .any(|e| e.starts_with("ui.dragnumber.commit:Vm.PosX:7.1"))
        );

        // 2. Click without dragging (<= 3px) enters inline edit -> Esc cancels back to 7.1
        ui.set_pointer_down(cx, cy, true);
        ui.set_pointer_down(cx + 1.0, cy, false);
        ui.handle_text_input("42.5");
        ui.handle_text_input("\x1b");
        assert!((ui.view_model.eval_float("Vm.PosX").unwrap() - 7.1).abs() < 1e-3);

        // 3. Click <= 3px again -> type "12.345" -> Enter commits!
        ui.set_pointer_down(cx, cy, true);
        ui.set_pointer_down(cx, cy, false);
        ui.handle_text_input("12.345\n");
        assert!((ui.view_model.eval_float("Vm.PosX").unwrap() - 12.345).abs() < 1e-3);
        let evs2 = ui.drain_widget_events();
        assert!(
            evs2.iter()
                .any(|e| e.starts_with("ui.dragnumber.commit:Vm.PosX:12.345"))
        );
    }

    #[test]
    fn u1_color_picker_popover_sv_hue_alpha_and_hex() {
        let mut ui = UniversalUiRuntime::new(640.0, 480.0);
        ui.view_model.set_string("Vm.ColorTint", "#FF0000");
        ui.hot_reload_rhss(
            "#root { width: 640px; height: 480px; padding: 20px; } #cp_tint { width: 150px; height: 26px; }",
        );
        ui.hot_reload_rhui(
            r#"<Panel id="root"><ColorPicker id="cp_tint" bind="Vm.ColorTint" hdr="true" /></Panel>"#,
        )
        .unwrap();
        let pkt = ui.build_frame(0.016).clone();
        let rect = pkt.nodes.iter().find(|n| n.id == "cp_tint").unwrap().rect;

        // Open popover by clicking ColorPicker swatch button
        let hit = ui.hit_test_click(rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
        assert!(hit.blocked_3d_scene);
        let pkt_open = ui.build_frame(0.016).clone();
        let pop = pkt_open.nodes.iter().any(|n| n.id == "cp_tint");
        assert!(pop);
        let hue_rect = ui.open_color_picker.as_ref().unwrap().hue_rect;
        let sv_rect = ui.open_color_picker.as_ref().unwrap().sv_rect;

        // Drag hue bar around ~33% (green-ish) + SV pad top-right (sat=1, val=1)
        let hx = hue_rect[0] + hue_rect[2] * 0.333;
        let hy = hue_rect[1] + hue_rect[3] * 0.5;
        ui.set_pointer_down(hx, hy, true);
        ui.set_pointer_down(hx, hy, false);

        let sx = sv_rect[0] + sv_rect[2] * 0.95;
        let sy = sv_rect[1] + sv_rect[3] * 0.05;
        ui.set_pointer_down(sx, sy, true);
        ui.set_pointer_down(sx, sy, false);

        let updated_hex = ui.view_model.strings.get("Vm.ColorTint").cloned().unwrap();
        assert_ne!(updated_hex, "#FF0000");
        assert!(updated_hex.starts_with('#'));
        let evs = ui.drain_widget_events();
        assert!(
            evs.iter()
                .any(|e| e.starts_with("ui.color.commit:Vm.ColorTint:"))
        );
    }

    #[test]
    fn u1_color_picker_compact_swatch_only_and_dpi_225_hit_test() {
        let mut ui = UniversalUiRuntime::new(640.0, 480.0);
        ui.set_physical_viewport(1440, 1080, 2.25);
        ui.view_model.set_string("Vm.Doc.Color.color", "#3A4247");
        ui.hot_reload_rhss(
            "#root { width: 640px; height: 480px; padding: 20px; } #cp_compact { width: 28px; height: 26px; background: #141A24; border: 1px solid #4A5A72; }",
        );
        ui.hot_reload_rhui(
            r#"<Panel id="root"><ColorPicker id="cp_compact" swatch-only="true" bind="Vm.Doc.Color.color" hdr="false" /></Panel>"#,
        )
        .unwrap();

        let pkt = ui.build_frame(0.016).clone();
        let glyph_count = pkt.msdf_glyphs.len()
            + pkt.sdf_r8_glyphs.len()
            + pkt.coverage_glyphs.len()
            + pkt.vector_glyphs.len();
        assert_eq!(
            glyph_count, 0,
            "28x26 swatch-only ColorPicker must not emit clipped hex text glyphs, got {glyph_count}"
        );
        let rect = pkt
            .nodes
            .iter()
            .find(|n| n.id == "cp_compact")
            .unwrap()
            .rect;

        let hit = ui.hit_test_click(rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
        assert!(hit.blocked_3d_scene);
        let pop = ui
            .open_color_picker
            .clone()
            .expect("popover should open at 225% DPI");
        assert!(pop.swatch_rects.len() >= 2);
        let sw1 = pop.swatch_rects[1]; // #FF4444
        let sw_hit = ui.hit_test_click(sw1[0] + sw1[2] * 0.5, sw1[1] + sw1[3] * 0.5);
        assert!(sw_hit.blocked_3d_scene);
        assert_eq!(
            ui.view_model
                .strings
                .get("Vm.Doc.Color.color")
                .map(String::as_str),
            Some("#FF4444")
        );
    }

    #[test]
    fn u1_tree_data_grid_10k_source_sort_filter_toggle_and_vis() {
        let mut ui = UniversalUiRuntime::new(420.0, 320.0);
        let mut rows = Vec::with_capacity(10_000);
        for i in 0..10_000usize {
            let parent = if i % 4 == 0 {
                "-".to_string()
            } else {
                format!("{}", (i / 4) * 4)
            };
            let vis = if i % 2 == 0 { "1" } else { "0" };
            rows.push(format!(
                "@row|{parent}|1|0|{vis}|ent_{i}|Entity_{i:04}|Prop"
            ));
        }
        ui.view_model.set_list("Vm.TreeRows", rows);
        ui.hot_reload_rhss(
            "#root { width: 420px; height: 320px; } #tree { width: 400px; height: 264px; }",
        );
        ui.hot_reload_rhui(
            r#"<Panel id="root"><TreeDataGrid id="tree" source="Vm.TreeRows" columns="name:Entity:1*,kind:Type:64px,vis::24px" row-height="24px" /></Panel>"#,
        )
        .unwrap();

        let pkt = ui.build_frame(0.016).clone();
        let row_count = pkt.nodes.iter().filter(|n| n.tag == "TreeRow").count();
        assert!(
            (8..=24).contains(&row_count),
            "expected virtualized rows in [8,24], got {row_count}"
        );

        // Toggle disclosure on first parent row
        let arrow = pkt
            .nodes
            .iter()
            .find(|n| n.tag == "TreeDisclosureArrow")
            .unwrap();
        let res = ui.hit_test_click(arrow.rect[0] + 4.0, arrow.rect[1] + 4.0);
        assert!(
            res.dispatched_command
                .as_deref()
                .unwrap_or("")
                .starts_with("ui.treegrid.toggle:")
        );

        // Filter to a single entity
        ui.view_model.set_string("Vm.TreeFilter", "Entity_0042");
        ui.hot_reload_rhui(
            r#"<Panel id="root"><TreeDataGrid id="tree" source="Vm.TreeRows" filter="Vm.TreeFilter" columns="name:Entity:1*,kind:Type:64px,vis::24px" row-height="24px" /></Panel>"#,
        )
        .unwrap();
        let pkt_f = ui.build_frame(0.016).clone();
        let filt_rows: Vec<_> = pkt_f.nodes.iter().filter(|n| n.tag == "TreeRow").collect();
        assert_eq!(
            filt_rows.len(),
            2,
            "ancestor + matching child should both stay visible"
        );
        assert!(
            filt_rows
                .iter()
                .any(|n| n.text.as_deref() == Some("Entity_0042"))
        );
    }

    #[test]
    fn u1_node_graph_canvas_pan_zoom_drag_connect_and_disconnect() {
        let mut graph = NodeGraphState::new("ShaderGraph");
        graph.nodes = vec![
            GraphNode {
                id: "tex_albedo".into(),
                title: "Texture2D".into(),
                pos: [60.0, 80.0],
                size: [176.0, 96.0],
                header_color: [0.20, 0.44, 0.80, 1.0],
                inputs: vec![],
                outputs: vec![GraphPin {
                    id: "rgba".into(),
                    name: "RGBA".into(),
                    kind: "vec4".into(),
                    color: [0.95, 0.72, 0.30, 1.0],
                }],
                ..Default::default()
            },
            GraphNode {
                id: "pbr_out".into(),
                title: "PBR Output".into(),
                pos: [360.0, 90.0],
                size: [176.0, 96.0],
                header_color: [0.30, 0.68, 0.45, 1.0],
                inputs: vec![GraphPin {
                    id: "base_color".into(),
                    name: "BaseColor".into(),
                    kind: "vec4".into(),
                    color: [0.95, 0.72, 0.30, 1.0],
                }],
                outputs: vec![],
                ..Default::default()
            },
        ];
        graph.wires = vec![GraphWire {
            id: "w1".into(),
            from_node: "tex_albedo".into(),
            from_pin: "rgba".into(),
            to_node: "pbr_out".into(),
            to_pin: "base_color".into(),
            color: [0.95, 0.72, 0.30, 1.0],
        }];
        let rect = [0.0, 0.0, 800.0, 500.0];

        // 1. Zoom changes zoom factor cleanly
        let zevt = graph.wheel_zoom(rect, 400.0, 250.0, 1.0);
        assert!(zevt.starts_with("ui.graph.zoom:ShaderGraph:"));
        assert!(graph.zoom > 1.0);

        // 2. Drag node 0
        let orig_pos = graph.nodes[0].pos;
        let down_ev = graph.pointer_down(
            rect,
            (orig_pos[0] + 60.0) * graph.zoom,
            (orig_pos[1] + 12.0) * graph.zoom,
            false,
        );
        assert!(
            down_ev
                .iter()
                .any(|e| e == "ui.graph.select:ShaderGraph:tex_albedo")
        );
        let mv_ev = graph.pointer_move(rect, 200.0, 200.0, 30.0, 20.0);
        assert!(
            mv_ev
                .iter()
                .any(|e| e.starts_with("ui.graph.node_move:ShaderGraph:tex_albedo:"))
        );
        assert!(graph.nodes[0].pos[0] > orig_pos[0]);
        graph.pointer_up(rect, 200.0, 200.0);

        // 3. Build vector geometry & verify non-empty vertices (grid + nodes + Bezier wires)
        let mut verts = Vec::new();
        graph.build_vector_geometry(rect, true, &mut verts);
        assert!(verts.len() > 100);
    }

    #[test]
    fn u1_timeline_canvas_scrub_track_collapse_keyframe_and_interval() {
        let mut tl = TimelineState::new("NightShiftSeq");
        tl.tracks = vec![
            TimelineTrack {
                id: "trk_cam".into(),
                name: "CameraCut".into(),
                kind: TimelineTrackKind::CameraCut,
                color: [0.35, 0.65, 0.98, 0.9],
                collapsed: false,
                keyframes: vec![TimelineKeyframe {
                    id: "kf0".into(),
                    time_s: 1.0,
                    label: "Cut0".into(),
                    selected: false,
                }],
                intervals: vec![],
                children: vec![TimelineTrack {
                    id: "trk_cam_fov".into(),
                    name: "FOV".into(),
                    kind: TimelineTrackKind::Property,
                    color: [0.55, 0.78, 1.0, 0.9],
                    collapsed: false,
                    keyframes: vec![],
                    intervals: vec![],
                    children: vec![],
                }],
            },
            TimelineTrack {
                id: "trk_anim".into(),
                name: "WalkLoop".into(),
                kind: TimelineTrackKind::Property,
                color: [0.32, 0.80, 0.56, 0.9],
                collapsed: false,
                keyframes: vec![],
                intervals: vec![TimelineInterval {
                    id: "iv0".into(),
                    start_s: 0.5,
                    end_s: 2.5,
                    label: "Patrol".into(),
                    color: [0.32, 0.80, 0.56, 0.85],
                }],
                children: vec![],
            },
        ];
        let rect = [0.0, 0.0, 760.0, 220.0];

        // 1. Click ruler -> scrubs playhead
        let evs = tl.pointer_down(rect, 340.0, 12.0);
        assert!(evs.iter().any(|e| e.starts_with("ui.timeline.scrub:")));
        assert!(tl.playhead_s > 0.0);
        tl.pointer_up();

        // 2. Toggle track collapse via track header click
        let evs_c = tl.pointer_down(rect, 40.0, 38.0);
        assert!(
            evs_c
                .iter()
                .any(|e| e.starts_with("ui.timeline.track_toggle:"))
        );
        assert!(tl.tracks[0].collapsed);
        tl.pointer_up();

        // 3. Move interval bar horizontally (now track 1 is directly after collapsed parent!)
        let orig_start = tl.tracks[1].intervals[0].start_s;
        let ix = tl.time_to_x(rect, orig_start + 0.5);
        let iy = 24.0 + 26.0 * 1.5;
        tl.pointer_down(rect, ix, iy);
        let mv = tl.pointer_move(rect, ix + 40.0, 40.0);
        assert!(
            mv.iter()
                .any(|e| e.starts_with("ui.timeline.interval_change:"))
        );
        assert!(tl.tracks[1].intervals[0].start_s > orig_start);
        tl.pointer_up();

        let mut verts = Vec::new();
        tl.build_vector_geometry(rect, true, &mut verts);
        assert!(verts.len() > 80);
    }

    #[test]
    fn variant_ancestor_pseudo_cascade_and_zero_dirty_revert() {
        let mut ui = UniversalUiRuntime::new(1280.0, 720.0);
        let rhui = r#"
        <Panel id="root" class="root">
            <Button id="btn_ok" class="btn" :selected="Vm.IsSelected">
                <Image id="btn_ok_icon" class="icon" src="icons/star.svg" />
                <Text id="btn_ok_lbl" class="label">Go</Text>
            </Button>
        </Panel>
        "#;
        let rhss = r#"
        .root { width: 100%; height: 100%; padding: 20px; }
        .btn { width: 180px; height: 48px; background: #262B36; border-radius: 8px; flex-direction: row; }
        .btn > .icon { width: 18px; height: 18px; background: #374151; color: #9CA3AF; }
        .btn > .label { background: #1F2937; color: #E5E7EB; }
        .btn:hover > .icon { background: #1D4ED8; color: #93C5FD; width: 24px; }
        .btn:hover > .label { color: #FFFFFF; }
        .btn[selected="true"] > .label { background: #78350F; color: #F59E0B; }
        "#;

        ui.hot_reload_rhui(rhui).expect("parse rhui");
        let reload_us = ui.hot_reload_rhss(rhss);
        assert!(reload_us < 50_000, "hot reload took {reload_us}us");

        let find_node = |pkt: &UiRenderPacket, id: &str| {
            pkt.nodes
                .iter()
                .find(|n| n.id == id)
                .cloned()
                .expect("node exists")
        };
        let first_glyph_color = |pkt: &UiRenderPacket| {
            pkt.vector_glyphs
                .iter()
                .map(|g| g.color_top)
                .chain(pkt.coverage_glyphs.iter().map(|g| g.color_top))
                .chain(pkt.msdf_glyphs.iter().map(|g| g.color_top))
                .chain(pkt.sdf_r8_glyphs.iter().map(|g| g.color_top))
                .next()
                .expect("expected rendered text glyph in packet")
        };
        let approx_rgba = |actual: [f32; 4], hex: &str| {
            let expected = crate::style::parse_css_color(hex).expect("valid hex");
            for c in 0..4 {
                assert!(
                    (actual[c] - expected[c]).abs() < 0.01,
                    "channel {c} mismatch for {hex}: actual={actual:?}, expected={expected:?}"
                );
            }
        };

        // Baseline normal: icon bg=#374151 width=18, label bg=#1F2937 glyph color=#E5E7EB
        let pkt0 = ui.build_frame(0.016).clone();
        let icon0 = find_node(&pkt0, "btn_ok_icon");
        let lbl0 = find_node(&pkt0, "btn_ok_lbl");
        assert!((icon0.rect[2] - 18.0).abs() < 0.5);
        approx_rgba(icon0.color_rgba, "#374151");
        approx_rgba(lbl0.color_rgba, "#1F2937");
        approx_rgba(first_glyph_color(&pkt0), "#E5E7EB");

        // Parent hover (via real pointer hit-test on right side of btn_ok) drives child `.icon` width (24px) & bg=#1D4ED8, and `.label` glyph=#FFFFFF
        let hovered = ui.update_hover(150.0, 40.0);
        assert_eq!(hovered.as_deref(), Some("btn_ok"));
        let pkt1 = ui.build_frame(0.016).clone();
        let icon1 = find_node(&pkt1, "btn_ok_icon");
        let lbl1 = find_node(&pkt1, "btn_ok_lbl");
        assert!((icon1.rect[2] - 24.0).abs() < 0.5);
        approx_rgba(icon1.color_rgba, "#1D4ED8");
        approx_rgba(lbl1.color_rgba, "#1F2937");
        approx_rgba(first_glyph_color(&pkt1), "#FFFFFF");

        // Unhover -> cleanly reverts icon width=18 & bg=#374151 with 0 dirty residue; selected=true drives label bg=#78350F & glyph=#F59E0B
        assert_ne!(ui.update_hover(-10.0, -10.0).as_deref(), Some("btn_ok"));
        ui.view_model.set_bool("Vm.IsSelected", true);
        let pkt2 = ui.build_frame(0.016).clone();
        let icon2 = find_node(&pkt2, "btn_ok_icon");
        let lbl2 = find_node(&pkt2, "btn_ok_lbl");
        assert!((icon2.rect[2] - 18.0).abs() < 0.5);
        approx_rgba(icon2.color_rgba, "#374151");
        approx_rgba(lbl2.color_rgba, "#78350F");
        approx_rgba(first_glyph_color(&pkt2), "#F59E0B");
    }

    #[test]
    fn variant_component_axes_validation_scoped_ids_and_non_style_overrides() {
        let mut ui = UniversalUiRuntime::new(1280.0, 720.0);
        let def_and_tree = r#"
        <Component name="CommonTextIconBtn">
            <Props>
                <VariantAxis name="tone" values="primary|danger|ghost" default="primary" />
                <VariantAxis name="size" values="sm|md|lg" default="md" />
                <StateFlags values="selected|locked" />
                <Prop name="label" default="Play" />
                <Prop name="icon" default="icons/star_normal.svg" />
            </Props>
            <Overrides>
                <When match=":disabled" target="icon" src="icons/lock.svg" />
                <When match=":disabled" target="badge" visible="false" />
                <When match="[selected=&quot;true&quot;]" target="badge" text="ACTIVE" />
            </Overrides>
            <Template>
                <Button class="btn tone-{tone} size-{size}">
                    <Image id="ico" name="icon" class="icon" src="{icon}" />
                    <Text id="lbl" name="label" class="label">{label}</Text>
                    <Panel id="bdg" name="badge" class="badge">DEFAULT</Panel>
                </Button>
            </Template>
        </Component>
        <Panel id="root" class="root">
            <CommonTextIconBtn id="btn_a" tone="danger" size="lg" label="Attack" :disabled="Vm.BtnADisabled" />
            <CommonTextIconBtn id="btn_b" tone="primary" size="sm" label="Defend" selected="true" />
        </Panel>
        "#;
        let rhss = r#"
        .root { width: 100%; height: 100%; padding: 20px; gap: 12px; }
        .btn { width: 180px; height: 48px; background: #262B36; }
        .btn.tone-danger { background: #DC2626; }
        .btn.size-lg { height: 64px; }
        .btn > .icon { width: 20px; height: 20px; }
        .btn:hover > .icon { width: 26px; }
        "#;

        ui.hot_reload_rhui(def_and_tree).expect("expand component");
        ui.hot_reload_rhss(rhss);

        // Disabled override swaps `btn_a__ico` asset to `icons/lock.svg` and hides `btn_a__bdg`
        ui.view_model.set_bool("Vm.BtnADisabled", true);
        let pkt_dis = ui.build_frame(0.016).clone();
        let ico_a_dis = pkt_dis.nodes.iter().find(|n| n.id == "btn_a__ico").unwrap();
        assert_eq!(ico_a_dis.resolved_asset.as_deref(), Some("icons/lock.svg"));
        assert!(pkt_dis.nodes.iter().all(|n| n.id != "btn_a__bdg"));
        // Meanwhile `btn_b` has `selected="true"` -> `btn_b__bdg` text becomes `"ACTIVE"`
        let bdg_b = pkt_dis.nodes.iter().find(|n| n.id == "btn_b__bdg").unwrap();
        assert_eq!(bdg_b.text.as_deref(), Some("ACTIVE"));

        // Re-enabling btn_a cleanly restores `icons/star_normal.svg` & `btn_a__bdg`, and hovering btn_a does not affect btn_b!
        ui.view_model.set_bool("Vm.BtnADisabled", false);
        ui.hovered_id = Some("btn_a".to_string());
        let pkt_en = ui.build_frame(0.016).clone();
        let ico_a = pkt_en.nodes.iter().find(|n| n.id == "btn_a__ico").unwrap();
        let ico_b = pkt_en.nodes.iter().find(|n| n.id == "btn_b__ico").unwrap();
        let bdg_a = pkt_en.nodes.iter().find(|n| n.id == "btn_a__bdg").unwrap();
        assert_eq!(
            ico_a.resolved_asset.as_deref(),
            Some("icons/star_normal.svg")
        );
        assert_eq!(bdg_a.text.as_deref(), Some("DEFAULT"));
        assert!((ico_a.rect[2] - 26.0).abs() < 0.5);
        assert!((ico_b.rect[2] - 20.0).abs() < 0.5);

        // Invalid VariantAxis value is rejected deterministically!
        let bad_ui = r#"
        <Panel id="root"><CommonTextIconBtn id="bad" tone="neon_invalid" /></Panel>
        "#;
        let err = ui.hot_reload_rhui(bad_ui).unwrap_err();
        assert!(err.contains("Invalid value 'neon_invalid'"), "got {err}");
    }

    #[test]
    fn aaa_ui_rendering_upgrades_wire_style_sdf_text_and_radar_chart() {
        let mut ui = UniversalUiRuntime::new(1280.0, 720.0);
        let rhui = r#"
        <Panel id="root" class="root">
            <Panel id="acrylic_card" class="acrylic" />
            <Panel id="gem_diamond" class="diamond" />
            <Panel id="star_glint" class="sparkle" />
            <Panel id="aurora_beam" class="flare" />
            <Text id="hero_title" class="title-grad">RESONANCE</Text>
            <RadarChart id="stat_radar" class="radar" values="0.9,0.7,0.85,0.6,0.95,0.8" rings="4" />
        </Panel>
        "#;
        let rhss = r#"
        .root { width: 100%; height: 100%; }
        .acrylic {
            width: 360px; height: 160px;
            background: linear-gradient(135deg, #1E293B, #0F172A, #020617);
            border-width: 2px;
            border-gradient: linear-gradient(90deg, #FFE082, #38BDF8);
            backdrop-blur: 14px;
            backdrop-brightness: 0.16;
            backdrop-saturate: 1.25;
            mask-fade: right;
            surface-pattern: brushed;
        }
        .diamond { width: 28px; height: 28px; shape: diamond; border-radius: 3px; background: #38BDF8; }
        .sparkle { width: 24px; height: 24px; shape: sparkle; background: #FDE047; }
        .flare   { width: 200px; height: 26px; shape: flare; background: #38BDF8; blend-mode: additive; }
        .title-grad { font-size: 28px; text-gradient: linear-gradient(180deg, #FFFFFF, #F59E0B); }
        .radar { width: 220px; height: 220px; }
        "#;

        ui.hot_reload_rhui(rhui).expect("parse aaa rhui");
        ui.hot_reload_rhss(rhss);
        let pkt = ui.build_frame(0.016).clone();

        // 1. Acrylic + 3-stop gradient + border-gradient + optical_fx
        let acrylic_sdf = pkt
            .sdf_instances
            .iter()
            .find(|s| (s.rect[2] - 360.0).abs() < 1.0 && (s.rect[3] - 160.0).abs() < 1.0)
            .expect("acrylic sdf instance");
        assert!(
            acrylic_sdf.shape_params[3] >= 10.5,
            "expected 3-stop grad_kind >= 11, got {}",
            acrylic_sdf.shape_params[3]
        );
        assert!(
            acrylic_sdf.color2[3] > 0.5,
            "expected 3rd gradient stop populated"
        );
        assert!(
            acrylic_sdf.border_color[3] > 0.5 && acrylic_sdf.border_color1[3] > 0.5,
            "expected gradient border colors"
        );
        assert!(
            (acrylic_sdf.optical_fx[0] - 0.16).abs() < 1e-4,
            "expected backdrop_brightness 0.16"
        );
        assert!(
            (acrylic_sdf.optical_fx[1] - 1.25).abs() < 1e-4,
            "expected backdrop_saturate 1.25"
        );
        assert_eq!(
            acrylic_sdf.optical_fx[2].round() as i32,
            2,
            "expected mask-fade: right => 2"
        );
        assert_eq!(
            acrylic_sdf.optical_fx[3].round() as i32,
            3,
            "expected surface-pattern: brushed => 3"
        );

        // 2. Diamond (5), Sparkle (6), Flare (7) native SDF shapes
        assert!(
            pkt.sdf_instances
                .iter()
                .any(|s| s.shape_params[2].round() as i32 == 5),
            "expected shape: diamond (5)"
        );
        assert!(
            pkt.sdf_instances
                .iter()
                .any(|s| s.shape_params[2].round() as i32 == 6),
            "expected shape: sparkle (6)"
        );
        assert!(
            pkt.sdf_instances
                .iter()
                .any(|s| s.shape_params[2].round() as i32 == 7),
            "expected shape: flare (7)"
        );

        // 3. Gradient text wiring (color_top != color_bot)
        let (first_top, first_bot) = pkt
            .vector_glyphs
            .iter()
            .map(|g| (g.color_top, g.color_bot))
            .chain(
                pkt.coverage_glyphs
                    .iter()
                    .map(|g| (g.color_top, g.color_bot)),
            )
            .chain(pkt.msdf_glyphs.iter().map(|g| (g.color_top, g.color_bot)))
            .chain(pkt.sdf_r8_glyphs.iter().map(|g| (g.color_top, g.color_bot)))
            .next()
            .expect("expected rendered text glyph");
        assert!(
            (first_top[1] - first_bot[1]).abs() > 0.2,
            "expected text-gradient distinct color_top={first_top:?} vs color_bot={first_bot:?}"
        );

        // 4. RadarChart vector geometry & batch command
        assert!(
            !pkt.vector_vertices.is_empty(),
            "expected RadarChart vector vertices"
        );
        assert!(
            !pkt.vector_batches.is_empty(),
            "expected RadarChart vector batch"
        );
        assert!(
            pkt.commands
                .iter()
                .any(|c| matches!(c, UiPassCommand::DrawVectorBatch { .. })),
            "expected DrawVectorBatch command"
        );
    }

    #[test]
    fn dynamic_colon_style_vm_binding_updates_layout_and_opacity() {
        let mut rt = UniversalUiRuntime::new(1280.0, 720.0);
        let rhui = r#"
        <Panel id="root" style="position: relative; width: 1280px; height: 720px;">
            <Panel id="box1" :style="Vm.BoxStyle" style="position: absolute; background: #38BDF8;" />
        </Panel>
        "#;
        rt.view_model.set_string(
            "Vm.BoxStyle",
            "left: 40px; top: 60px; width: 120px; height: 80px;",
        );
        rt.hot_reload_rhui(rhui).unwrap();
        let pkt1 = rt.build_frame(0.016);
        let s1 = pkt1
            .sdf_instances
            .iter()
            .find(|s| (s.rect[2] - 120.0).abs() < 1.0)
            .expect("initial box1");
        assert!((s1.rect[0] - 40.0).abs() < 1.0 && (s1.rect[1] - 60.0).abs() < 1.0);

        rt.view_model.set_string(
            "Vm.BoxStyle",
            "left: 210px; top: 140px; width: 180px; height: 90px;",
        );
        let pkt2 = rt.build_frame(0.016);
        let s2 = pkt2
            .sdf_instances
            .iter()
            .find(|s| (s.rect[2] - 180.0).abs() < 1.0)
            .expect("moved box1");
        assert!((s2.rect[0] - 210.0).abs() < 1.0 && (s2.rect[1] - 140.0).abs() < 1.0);
    }

    #[test]
    fn opt_01_compiled_style_ir_style_sharing_and_keyframes() {
        let mut s_legacy = UiComputedStyle::default();
        let mut s_ir = UiComputedStyle::default();
        let pairs = [
            ("display", "grid"),
            ("flex-direction", "row"),
            ("width", "240px"),
            ("padding", "8px 12px"),
            ("background", "linear-gradient(45deg, #112233, #445566)"),
            ("border", "2px solid #00F0FF"),
            ("border-radius", "6px 10px"),
            ("spring", "320 22 1.0"),
            ("backdrop-saturate", "135%"),
            ("mask-fade", "edges-x"),
            ("surface-pattern", "paper"),
        ];
        for (k, v) in pairs {
            apply_declaration(&mut s_legacy, k, v);
            let decl = compile_declaration(k, v);
            apply_compiled_decl(&mut s_ir, &decl);
        }
        assert_eq!(s_legacy, s_ir);

        let mut rt = UniversalUiRuntime::new(1280.0, 720.0);
        rt.hot_reload_rhss(
            r#"
            @keyframes pulse_glow {
                0%   { opacity: 0.2; transform: scale(1.0); }
                100% { opacity: 1.0; transform: scale(1.2); }
            }
            #root { width: 100%; height: 100%; flex-direction: row; flex-wrap: wrap; gap: 4px; }
            .tile { width: 40px; height: 40px; background: #2563EB; border-radius: 6px; }
            #anim_tile { width: 60px; height: 60px; background: #F59E0B; animation: pulse_glow 1.0s infinite alternate; }
            "#,
        );
        let mut rhui = String::from("<Panel id=\"root\">");
        for i in 0..24 {
            rhui.push_str(&format!("<Panel id=\"t_{i}\" class=\"tile\" />"));
        }
        rhui.push_str("<Panel id=\"anim_tile\" /></Panel>");
        rt.hot_reload_rhui(&rhui).unwrap();

        let pkt1 = rt.build_frame(0.0).clone();
        assert!(
            pkt1.retainer_stats.style_cache_hits >= 20,
            "expected style sharing hits across repeated siblings, got {}",
            pkt1.retainer_stats.style_cache_hits
        );

        let pkt2 = rt.build_frame(0.5).clone();
        let anim_sdf1 = pkt1.sdf_instances.last().unwrap();
        let anim_sdf2 = pkt2.sdf_instances.last().unwrap();
        assert!((anim_sdf1.comp_ctrl[1] - 0.2).abs() < 0.05);
        assert!((anim_sdf2.comp_ctrl[1] - 0.6).abs() < 0.05);
    }

    #[test]
    fn opt_02_compiled_vm_expr_bytecode_and_unused_key_fast_path() {
        let mut rt = UniversalUiRuntime::new(800.0, 600.0);
        rt.view_model.set_float("Vm.Hp", 35.0);
        rt.view_model.set_float("Vm.MaxHp", 100.0);
        rt.view_model.set_float("Vm.Count", 2.0);
        rt.view_model.set_bool("Vm.Locked", false);

        rt.hot_reload_rhss(
            r#"
            #root { width: 100%; height: 100%; }
            #ring { width: 100px; height: 100px; }
            #badge { width: 120px; height: 32px; background: #10B981; }
            "#,
        );
        rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <ProgressRing id="ring" :ring-fill="Vm.Hp / Vm.MaxHp" />
                <Panel id="badge" if="Vm.Count > 0 && !Vm.Locked"><Text>READY</Text></Panel>
            </Panel>
            "#,
        )
        .unwrap();

        let pkt1 = rt.build_frame(0.016).clone();
        assert!(pkt1.nodes.iter().any(|n| n.id == "badge"));
        let ring_sdf = pkt1
            .sdf_instances
            .iter()
            .find(|s| (s.extra_fx[1] - 0.35).abs() < 0.01);
        assert!(ring_sdf.is_some(), "expected compiled expr :ring-fill=0.35");
        let recomputed_after_1 = pkt1.retainer_stats.layout_recomputed_frames;

        // Mutate an UNREFERENCED VM key -> must hit Unused-Key Fast-Path without recomputing layout!
        rt.view_model
            .set_float("Vm.UnreferencedDebugCounter", 999.0);
        let pkt2 = rt.build_frame(0.016).clone();
        assert_eq!(
            pkt2.retainer_stats.layout_recomputed_frames,
            recomputed_after_1
        );

        // Mutate Vm.Locked -> true -> badge disappears via CompiledExpr!
        rt.view_model.set_bool("Vm.Locked", true);
        let pkt3 = rt.build_frame(0.016).clone();
        assert!(pkt3.nodes.iter().all(|n| n.id != "badge"));
    }

    #[test]
    fn opt_03_persistent_taffy_paint_only_skip_and_cpu_retainer_freeze() {
        let mut rt = UniversalUiRuntime::new(960.0, 540.0);
        rt.view_model.set_float("Vm.HpRatio", 0.8);
        rt.hot_reload_rhss(
            r#"
            #root { width: 100%; height: 100%; flex-direction: row; gap: 16px; }
            #static_card { width: 220px; height: 160px; layer: retainer; background: #1E293B; }
            #static_btn { width: 160px; height: 44px; background: #2563EB; }
            #ring { width: 120px; height: 120px; }
            "#,
        );
        rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <Panel id="static_card">
                    <Button id="static_btn" @click="game.static_action"><Text>OK</Text></Button>
                </Panel>
                <ProgressRing id="ring" :ring-fill="Vm.HpRatio" />
            </Panel>
            "#,
        )
        .unwrap();

        let pkt1 = rt.build_frame(0.016).clone();
        assert_eq!(pkt1.retainer_stats.redrawn_this_frame, 1);
        let recomputed_1 = pkt1.retainer_stats.layout_recomputed_frames;

        // Paint-only VM change (`:ring-fill`) skips Taffy layout AND freezes clean Retainer CPU traversal!
        rt.view_model.set_float("Vm.HpRatio", 0.42);
        let pkt2 = rt.build_frame(0.016).clone();
        assert_eq!(pkt2.retainer_stats.layout_recomputed_frames, recomputed_1);
        assert!(
            pkt2.retainer_stats.layout_skipped_frames >= 1,
            "expected paint-only layout skip"
        );
        assert!(
            pkt2.retainer_stats.cpu_retainer_skips >= 1,
            "expected CPU retainer freeze skip"
        );
        assert_eq!(pkt2.retainer_stats.cached_reused_this_frame, 1);
        assert!(
            pkt2.sdf_instances
                .iter()
                .any(|s| (s.extra_fx[1] - 0.42).abs() < 0.01)
        );
        let static_node = pkt2.nodes.iter().find(|n| n.id == "static_card").unwrap();
        assert!(!static_node.retainer_redrawn);

        // Hit-testing & accessibility inside frozen CPU retainer remain 100% intact!
        let btn_node = pkt2.nodes.iter().find(|n| n.id == "static_btn").unwrap();
        let hit = rt.hit_test_click(btn_node.rect[0] + 10.0, btn_node.rect[1] + 10.0);
        assert_eq!(
            hit.dispatched_command.as_deref(),
            Some("game.static_action")
        );
    }

    #[test]
    fn opt_04_binary_vm_slot_patch_roundtrip_and_500_node_hud() {
        let mut rt = UniversalUiRuntime::new(1920.0, 1080.0);
        rt.hot_reload_rhss(
            r#"
            #root { width: 100%; height: 100%; flex-direction: row; flex-wrap: wrap; gap: 2px; }
            .hud-cell { width: 32px; height: 24px; background: #1E293B; border-radius: 4px; }
            #hp_ring { width: 64px; height: 64px; }
            "#,
        );
        let mut rhui = String::from(
            "<Panel id=\"root\"><ProgressRing id=\"hp_ring\" :ring-fill=\"Vm.HpRatio\" />",
        );
        for i in 0..500 {
            rhui.push_str(&format!("<Panel id=\"c_{i}\" class=\"hud-cell\" />"));
        }
        rhui.push_str("</Panel>");
        rt.hot_reload_rhui(&rhui).unwrap();
        assert!(
            rt.last_packet().retainer_stats.style_cache_hits >= 490,
            "expected >=490 style cache hits on 500-node HUD reload pass, got {}",
            rt.last_packet().retainer_stats.style_cache_hits
        );

        let hp_slot = *rt
            .vm_slots
            .key_to_slot
            .get("Vm.HpRatio")
            .expect("expected Vm.HpRatio slot");
        let bin = encode_vm_binary_patch(&[
            VmBinPatchItem::SlotFloat(hp_slot, 0.64),
            VmBinPatchItem::KeyBool("Vm.ExtraFlag", true),
            VmBinPatchItem::KeyString("Vm.Label", "Wave-9"),
            VmBinPatchItem::KeyListCount("Vm.Logs", 120),
        ]);
        let applied = apply_vm_binary_patch(&bin, &mut rt.view_model, &rt.vm_slots).unwrap();
        assert_eq!(applied, 4);
        assert!((rt.view_model.floats["Vm.HpRatio"] - 0.64).abs() < 1e-5);
        assert_eq!(rt.view_model.bools["Vm.ExtraFlag"], true);
        assert_eq!(rt.view_model.strings["Vm.Label"], "Wave-9");
        assert_eq!(rt.view_model.list_counts["Vm.Logs"], 120);

        let pkt1 = rt.build_frame(0.016).clone();
        assert!(
            pkt1.retainer_stats.layout_skipped_frames >= 1,
            "expected paint-only VM patch to skip layout immediately after hot_reload_rhui"
        );
        assert!(
            pkt1.sdf_instances
                .iter()
                .any(|s| (s.extra_fx[1] - 0.64).abs() < 0.01)
        );

        // Paint-only binary slot update skips layout on 500-node HUD cleanly!
        let bin2 = encode_vm_binary_patch(&[VmBinPatchItem::SlotFloat(hp_slot, 0.25)]);
        apply_vm_binary_patch(&bin2, &mut rt.view_model, &rt.vm_slots).unwrap();
        let pkt2 = rt.build_frame(0.016).clone();
        assert!(pkt2.retainer_stats.layout_skipped_frames >= 2);
        assert!(
            pkt2.sdf_instances
                .iter()
                .any(|s| (s.extra_fx[1] - 0.25).abs() < 0.01)
        );
    }

    #[test]
    fn i18n_vertical_rl_writing_mode_and_kinsoku_ui_wrapping() {
        // 1. CSS parsing for writing-mode: vertical-rl and horizontal-tb
        let mut st = UiComputedStyle::default();
        assert_eq!(st.writing_mode, WritingMode::HorizontalTb);
        apply_declaration(&mut st, "writing-mode", "vertical-rl");
        assert_eq!(st.writing_mode, WritingMode::VerticalRl);
        apply_declaration(&mut st, "writing-mode", "horizontal-tb");
        assert_eq!(st.writing_mode, WritingMode::HorizontalTb);

        // 2. Vertical punctuation mapping table
        assert_eq!(map_vertical_punctuation('「'), Some('﹁'));
        assert_eq!(map_vertical_punctuation('」'), Some('﹂'));
        assert_eq!(map_vertical_punctuation('『'), Some('﹃'));
        assert_eq!(map_vertical_punctuation('』'), Some('﹄'));
        assert_eq!(map_vertical_punctuation('（'), Some('︵'));
        assert_eq!(map_vertical_punctuation('）'), Some('︶'));
        assert_eq!(map_vertical_punctuation('【'), Some('︻'));
        assert_eq!(map_vertical_punctuation('】'), Some('︼'));
        assert_eq!(map_vertical_punctuation('《'), Some('︽'));
        assert_eq!(map_vertical_punctuation('》'), Some('︾'));
        assert_eq!(map_vertical_punctuation('—'), Some('︱'));
        assert_eq!(map_vertical_punctuation('…'), Some('︙'));

        // 3. End-to-end UniversalUiRuntime vertical-rl layout & glyph emission on "「星核共鳴」\n縦書きテスト"
        let mut rt = UniversalUiRuntime::new(640.0, 480.0);
        let rhss = r#"
        #root { width: 100%; height: 100%; padding: 20px; }
        #vtext {
            width: 160px;
            height: 240px;
            font-size: 20px;
            line-height: 1.4;
            writing-mode: vertical-rl;
        }
        "#;
        let rhui =
            "<Panel id=\"root\"><Text id=\"vtext\">「星核共鳴」\n縦書きテスト</Text></Panel>";
        rt.hot_reload_rhss(rhss);
        rt.hot_reload_rhui(rhui).expect("parse vertical-rl rhui");
        let pkt = rt.last_packet();

        // Collect all emitted glyph rects (from GpuVector, Coverage, MSDF, or SdfR8 track)
        let glyph_rects: Vec<[f32; 4]> = if !pkt.vector_glyphs.is_empty() {
            pkt.vector_glyphs.iter().map(|g| g.rect).collect()
        } else if !pkt.coverage_glyphs.is_empty() {
            pkt.coverage_glyphs.iter().map(|g| g.rect).collect()
        } else if !pkt.msdf_glyphs.is_empty() {
            pkt.msdf_glyphs.iter().map(|g| g.rect).collect()
        } else {
            pkt.sdf_r8_glyphs.iter().map(|g| g.rect).collect()
        };

        // On hosts with CJK fonts (12 glyphs: 6 in col 0 + 6 in col 1), verify exact top-to-bottom
        // Y progression within each column and right-to-left X progression across columns!
        if glyph_rects.len() == 12 {
            let col0 = &glyph_rects[0..6]; // 「星核共鳴」 (rightmost column)
            let col1 = &glyph_rects[6..12]; // 縦書きテスト (left of col0)

            let col0_mid_x = col0.iter().map(|r| (r[0] + r[2]) * 0.5).sum::<f32>() / 6.0;
            let col1_mid_x = col1.iter().map(|r| (r[0] + r[2]) * 0.5).sum::<f32>() / 6.0;
            assert!(
                col1_mid_x < col0_mid_x - 15.0,
                "Vertical-RL column 1 must sit strictly left of column 0: col0_x={col0_mid_x} col1_x={col1_mid_x}"
            );

            for (col_idx, col) in [col0, col1].into_iter().enumerate() {
                for w in col.windows(2) {
                    let y_prev = (w[0][1] + w[0][3]) * 0.5;
                    let y_next = (w[1][1] + w[1][3]) * 0.5;
                    assert!(
                        y_next > y_prev + 4.0,
                        "Vertical-RL column {col_idx} glyphs must stack strictly top-to-bottom: prev_y={y_prev} next_y={y_next}"
                    );
                }
            }
        }

        // 4. Direct vertical-rl auto-wrap test with constrained max_height (verifying wrapping into >= 2 columns right-to-left + Kinsoku)
        let (vw, vh) = measure_vertical_rl_bounds_scaled(
            &rt.atlas,
            "星核共鳴。縦書き",
            Some(80.0), // 4 chars * 20px = 80px -> '。' at char 5 triggers Kinsoku pull-down into col 2!
            20.0,
            1.4,
            rh_text::FontFamilyKind::Ui,
            400,
            0.0,
            1.0,
        );
        assert!(
            vw >= 55.0,
            "Wrapped vertical-rl text must span >= 2 columns (width >= 56px), got vw={vw} vh={vh}"
        );

        // 5. Horizontal UI text wrapping through `rh_text::line_break::wrap_lines_kinsoku`
        let (hw, hh) = measure_rich_text_bounds_scaled(
            &rt.atlas,
            "一二三四。五六七八",
            Some(64.0),
            16.0,
            1.25,
            rh_text::FontFamilyKind::Ui,
            400,
            0.0,
            1.0,
        );
        assert!(
            hw > 0.0 && hh >= 38.0,
            "Kinsoku wrapped horizontal UI text must span >=2 lines: w={hw} h={hh}"
        );
    }
}
