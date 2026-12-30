use super::*;
use crate::guide_primitives::overlap_area;

#[test]
fn plain_captions_decode_entities_once_in_snapshots_and_accessible_names() {
    let mut ui = UniversalUiRuntime::new(640.0, 320.0);
    ui.hot_reload_rhui(
        r#"<Panel id="panel" style="width:640px; height:320px; flex-direction:column;">
            <Text id="title">Directories &amp; Files:</Text>
            <Label id="literal">Show &amp;amp; and &lt;b&gt;</Label>
            <Button id="help" @click="help"><Text id="caption">Tips &amp; FAQ</Text></Button>
            <Text id="quoted">&quot;A&quot; &amp; &apos;B&apos;</Text>
            <Text id="named" aria-label="Use &amp;amp; literally">A &amp; B</Text>
            <Button id="plain" @click="copy">Copy &amp;amp;</Button>
        </Panel>"#,
    )
    .unwrap();

    for _ in 0..2 {
        let frame = ui.build_frame(0.016);
        for (id, expected) in [
            ("title", "Directories & Files:"),
            ("literal", "Show &amp; and <b>"),
            ("caption", "Tips & FAQ"),
            ("help", "Tips & FAQ"),
            ("quoted", "\"A\" & 'B'"),
            ("named", "A & B"),
            ("plain", "Copy &amp;"),
        ] {
            let node = frame.nodes.iter().find(|n| n.id == id).unwrap();
            assert_eq!(node.text.as_deref(), Some(expected), "snapshot {id}");
            let name = &frame
                .accessibility_snapshot
                .nodes
                .iter()
                .find(|n| n.id == id)
                .unwrap()
                .label;
            let spoken = if id == "named" {
                "Use &amp; literally"
            } else {
                expected
            };
            assert_eq!(name.as_str(), spoken, "accessible name {id}");
        }
    }
}

#[test]
fn a_localized_button_uses_one_visible_caption_without_changing_hit_bounds() {
    let mut ui = UniversalUiRuntime::new(600.0, 320.0);
    ui.hot_reload_rhui(
        r#"<Panel style="width:600px; height:320px; flex-direction:column;">
            <Button id="play" style="width:240px; height:50px;" @click="run">
                <Text id="action" style="width:120px; height:24px;">@loc(action.play)</Text>
            </Button>
            <Button id="empty" @click="empty"><Image id="icon" /></Button>
            <Button id="many" style="width:240px; height:64px;" @click="more">
                <Text id="one" style="width:120px; height:22px;">@loc(first)</Text>
                <Text id="two" style="width:120px; height:22px;">@loc(second)</Text>
            </Button>
            <Button id="pair" style="width:240px; height:64px;" @click="pair">
                <Text style="width:120px; height:22px;">First</Text>
                <Label style="width:120px; height:22px;">Second</Label>
            </Button>
            <Button id="hidden" style="width:240px; height:50px;" @click="icon">
                <Text style="width:120px; height:22px; opacity:0;">Hidden</Text>
            </Button>
            <Text id="rich"><b>A &amp; B</b></Text>
        </Panel>"#,
    )
    .unwrap();
    for _ in 0..2 {
        let frame = ui.build_frame(0.016);
        let get = |id: &str| frame.nodes.iter().find(|n| n.id == id).unwrap();
        let button = get("play");
        assert!(get("action").text.as_deref().is_some_and(|t| !t.is_empty()));
        assert_eq!(button.text.as_deref(), get("action").text.as_deref());
        assert!(button.hot_rect[2] > get("action").rect[2]);
        assert_eq!(button.on_click.as_deref(), Some("run"));
        for id in ["empty", "many", "pair", "hidden"] {
            assert!(get(id).text.as_deref().is_none_or(str::is_empty), "{id}");
        }
        assert_eq!(get("rich").text.as_deref(), Some("<b>A &amp; B</b>"));
    }
}

#[test]
fn transparent_targets_use_the_presented_hit_list_after_a_nearly_opaque_overlay() {
    use crate::display::pointer_coverage::{
        ColorAttachment, ColorBlend, CoverageOp, FragmentColors, PointerCoverage,
    };
    let mut ui = UniversalUiRuntime::new(100.0, 40.0);
    ui.use_presented_pointer_frames();
    ui.hot_reload_rhss(r#"
            #board { width:100%; height:100%; pointer-events:none; layer:retainer; }
            #decor { position:absolute; width:100%; height:100%; background:#505050; pointer-events:none; }
            Button { position:absolute; width:50%; height:100%; pointer-events:auto; }
            #region { border-width:3px; border-color:#505050; }
            #painted { left:50%; background:#404040; }
        "#);
    ui.hot_reload_rhui(
        r#"<Panel id="board"><Panel id="decor"/>
            <Button id="region" on-click="signal">Signal</Button>
            <Button id="painted" on-click="painted"/></Panel>"#,
    )
    .unwrap();
    let mut coverage = PointerCoverage {
        size: [2, 1],
        operations: vec![
            CoverageOp::SourceColors {
                size: [2, 1],
                before: vec![[0.0; 3]; 2].into(),
                after: vec![[0.3; 3]; 2].into(),
            },
            CoverageOp::Blend {
                colors: FragmentColors::Constant([0.36, 0.36, 0.36, 0.996]),
                mode: ColorBlend::Straight,
                attachment: ColorAttachment::Unorm8,
            },
            CoverageOp::PresentedDifference {
                size: [2, 1],
                visible: vec![false; 2].into(),
            },
        ],
    };
    let submit = |ui: &mut UniversalUiRuntime, coverage: &PointerCoverage| {
        ui.build_frame(0.0);
        let frame = ui.take_pointer_frame(true);
        ui.publish_pointer_coverage(frame, coverage, None).unwrap();
    };
    submit(&mut ui, &coverage);
    submit(&mut ui, &coverage);
    assert_eq!(ui.last_packet().retainer_stats.cached_reused_this_frame, 1);
    assert_eq!(ui.update_hover(15.0, 15.0).as_deref(), Some("region"));
    assert_eq!(
        ui.set_pointer_down(15.0, 15.0, true).as_deref(),
        Some("region")
    );
    assert_eq!(
        ui.hit_test_click_with_origin(15.0, 15.0, InputOrigin::Human)
            .dispatched_command
            .as_deref(),
        Some("signal")
    );
    assert!(ui.update_hover(75.0, 15.0).is_none());
    assert!(ui.update_hover(1.0, 15.0).is_none());
    coverage.operations.push(CoverageOp::Overwrite {
        origin: [0, 0],
        end: [1, 1],
    });
    submit(&mut ui, &coverage);
    assert!(ui.set_pointer_down(15.0, 15.0, true).is_none());
    assert!(
        ui.hit_test_click_with_origin(15.0, 15.0, InputOrigin::Human)
            .dispatched_command
            .is_none()
    );
}

#[test]
fn text_input_drag_uses_original_press_with_custom_command() {
    let mut ui = UniversalUiRuntime::new(240.0, 80.0);
    ui.hot_reload_rhui(r#"<Screen><TextInput id="test" bind="Vm.Value" select-on-focus="true" @click="edit" style="width:220px;height:34px;padding:6px;font-size:14px;"/></Screen>"#).unwrap();
    ui.view_model.set_string("Vm.Value", "AB♡测试C");
    ui.build_frame(0.0);
    let start = ui
        .atlas
        .engine
        .shape_text_styled("AB", 14.0, rh_text::FontFamilyKind::Ui, 400)
        .total_advance_x
        + 6.0;
    ui.set_pointer_down(start, 14.0, true);
    ui.hit_test_click(start, 14.0);
    assert_eq!(
        ui.text_editors["test"].selection_range(),
        (0, "AB♡测试C".len())
    );
    ui.set_pointer_down(120.0, 14.0, true);
    ui.set_pointer_down(228.0, 14.0, true);
    ui.set_pointer_down(228.0, 14.0, false);
    assert_eq!(
        ui.text_editors["test"].selection_range(),
        (2, "AB♡测试C".len())
    );
    ui.handle_text_input("测");
    assert_eq!(ui.text_editors["test"].text(), "AB测");
    ui.set_pointer_down(116.0, 14.0, true);
    ui.hit_test_click(116.0, 14.0);
    ui.set_pointer_down(4.0, 14.0, false);
    assert_eq!(ui.text_editors["test"].selection_range(), (0, "AB测".len()));
}

#[test]
fn input_caret_matches_shaped_grapheme_width() {
    let engine = rh_text::TextShapingEngine::with_system_defaults();
    let family = rh_text::FontFamilyKind::Ui;
    for text in ["♡", "测试", "A♡B", "e\u{301}", "🧑‍🎨"] {
        let mut ed = RichTextEditor::with_text("icon", false, text);
        ed.set_selection(text.len(), text.len());
        let shaped = engine.shape_text_styled(text, 15.0, family, 400);
        if shaped.glyphs.is_empty() {
            continue;
        }
        ed.shape_for_input(&engine, text, 15.0, family, 400, 0.0);
        let vis = ed.compute_visual_layout([0.0, 0.0, 200.0, 32.0], 15.0, 1.2);
        let width: f32 = shaped.glyphs.iter().map(|g| g.x_advance).sum();
        assert!((vis.caret_rect[0] - width).abs() < 0.01, "{text}");
        assert_eq!(ed.hit_test_offset(width + 1.0, 1.0), text.len());
        ed.select_all();
        let vis = ed.compute_visual_layout([0.0, 0.0, 200.0, 32.0], 15.0, 1.2);
        assert!((vis.selection_rects[0][2] - width).abs() < 0.01);
    }
}

#[test]
fn cached_frame_preserves_presented_pointer_hits() {
    use crate::display::pointer_coverage::PointerCoverage;
    let mut ui = UniversalUiRuntime::new(200.0, 80.0);
    ui.use_presented_pointer_frames();
    ui.hot_reload_rhss(
        r#"
            .root { width: 100%; height: 100%; pointer-events: none; }
            #tab_anat { width: 80px; height: 32px; background: #1e293b; pointer-events: auto; }
        "#,
    );
    ui.hot_reload_rhui(r#"<Screen class="root"><Button id="tab_anat" @click="ns.mob.tab|anatomy">解剖</Button></Screen>"#).unwrap();

    let coverage = PointerCoverage::default();
    let submit = |ui: &mut UniversalUiRuntime| {
        ui.build_frame(0.0);
        let frame = ui.take_pointer_frame(true);
        ui.publish_pointer_coverage(frame, &coverage, None).unwrap();
    };
    // Frame 1 builds layout; Frame 2 hits fast-path cache without clearing hit_entries from presented_pointer_frame.
    submit(&mut ui);
    submit(&mut ui);
    let hit = ui.hit_test_click_with_origin(20.0, 12.0, InputOrigin::Human);
    assert!(hit.blocked_3d_scene);
    assert_eq!(
        hit.dispatched_command.as_deref(),
        Some("ns.mob.tab|anatomy")
    );
}

#[test]
fn exact_pointer_collection_follows_submitted_input_consumers() {
    let mut ui = UniversalUiRuntime::new(240.0, 120.0);
    ui.use_presented_pointer_frames();
    ui.collect_pointer_paints(true);
    ui.hot_reload_rhss(r#"
            .root { width:100%; height:100%; pointer-events:none; }
            .zone { position:absolute; left:10px; top:10px; width:100px; height:52px; background:#456789; }
            .caption { width:80px; height:30px; color:#ffffff; pointer-events:auto; }
            .off { pointer-events:none; }
        "#);
    for (markup, target, command) in [
        (r#"<Text id="zone" class="zone">Weather</Text>"#, None, None),
        (
            r#"<Text id="zone" class="zone caption">Weather</Text>"#,
            None,
            None,
        ),
        (r#"<Panel id="zone" class="zone off"/>"#, None, None),
        (r#"<Panel id="zone" class="zone"/>"#, Some("zone"), None),
        (
            r#"<Text id="zone" class="zone" on-click="report">Weather</Text>"#,
            Some("zone"),
            Some("report"),
        ),
        (
            r#"<Button id="zone" class="zone" on-click="report"><Text id="label" class="caption">Weather</Text></Button>"#,
            Some("zone"),
            Some("report"),
        ),
    ] {
        ui.hot_reload_rhui(&format!(r#"<Panel class="root">{markup}</Panel>"#))
            .unwrap();
        let packet = ui.build_frame(0.0);
        assert!(!packet.commands.is_empty(), "{markup}");
        let paints: Vec<_> = packet
            .pointer_paints
            .iter()
            .map(|paint| paint.id.as_str())
            .collect();
        assert_eq!(paints, target.into_iter().collect::<Vec<_>>(), "{markup}");
        let frame = ui.take_pointer_frame(true).unwrap();
        assert_eq!(frame.has_pointer_targets(), target.is_some(), "{markup}");
        ui.publish_pointer_frame(Some(frame));
        let hit = ui.hit_test_click(20.0, 20.0);
        assert_eq!(hit.blocked_3d_scene, target.is_some(), "{markup}");
        assert_eq!(hit.hit_element_id.as_deref(), target, "{markup}");
        assert_eq!(hit.dispatched_command.as_deref(), command, "{markup}");
    }
}

#[test]
fn opt_in_pointer_draw_ranges_split_a_shared_batch_and_preserve_transparent_gradients() {
    let mut ui = UniversalUiRuntime::new(110.0, 40.0);
    ui.hot_reload_rhui(
        r#"<Panel id="board"><Panel id="paper"/><Button id="key"/><Panel id="decoration"/>
            <Button id="clear" on-click="open"/></Panel>"#,
    )
    .unwrap();
    ui.hot_reload_rhss(r#"#board { width:100%;height:100%;pointer-events:none; }
            Panel, Button {width:20px;height:24px;} #paper {background:#ffffff;pointer-events:none;}
            #key {background:#e8e8e8;pointer-events:auto;} #decoration {background:#f04322;pointer-events:none;}
            #clear {background:linear-gradient(43deg,#ef303000,#4fa35000);pointer-events:auto;}"#);
    assert!(ui.build_frame(0.0).pointer_paints.is_empty());
    ui.collect_pointer_paints(true);
    let p = ui.build_frame(0.0);
    let target = p.pointer_paints.iter().find(|v| v.id == "key").unwrap();
    let kept: Vec<_> = target
        .without(&p.commands)
        .into_iter()
        .filter_map(|(_, c)| c.instance_range())
        .flat_map(|(first, n)| first..first + n)
        .collect();
    let colors: Vec<_> = kept
        .into_iter()
        .map(|i| p.sdf_instances[i as usize].color0)
        .collect();
    assert!(colors.iter().any(|c| c[0] == 1.0 && c[1] == 1.0));
    assert!(colors.iter().any(|c| c[0] > c[1] && c[3] == 1.0));
    assert!(
        !colors
            .iter()
            .any(|c| c[0] > 0.89 && c[0] < 0.93 && c[3] == 1.0)
    );
    assert!(p.pointer_paints.iter().all(|v| v.id != "clear"));
}

#[test]
fn dual_channel_hover_and_zero_cursor_move() {
    let mut rt = UniversalUiRuntime::new(800.0, 600.0);
    rt.hot_reload_rhss(
        r#"
            #root { width: 800px; height: 600px; flex-direction: row; gap: 20px; padding: 20px; }
            Button { width: 160px; height: 48px; background: #1e293b; }
            Button:hover { background: #38bdf8; }
        "#,
    );
    rt.hot_reload_rhui(
        r#"
            <Panel id="root">
                <Button id="btn_a" guide-id="toolbar.btn_a" on-click="cmd.a">保存</Button>
                <Button id="btn_b" guide-id="toolbar.btn_b" on-click="cmd.b">导出</Button>
            </Panel>
        "#,
    )
    .unwrap();

    let h_hit = rt.update_hover_with_origin(60.0, 40.0, InputOrigin::Human);
    let a_hit = rt.update_hover_with_origin(240.0, 40.0, InputOrigin::Agent);
    assert_eq!(h_hit.as_deref(), Some("btn_a"));
    assert_eq!(a_hit.as_deref(), Some("btn_b"));
    assert_eq!(rt.human_hover_id.as_deref(), Some("btn_a"));
    assert_eq!(rt.agent_hover_id.as_deref(), Some("btn_b"));

    let click = rt.hit_test_click_with_origin(240.0, 40.0, InputOrigin::Agent);
    assert_eq!(click.origin, InputOrigin::Agent);
    assert!(!click.cursor_moved);
    assert_eq!(click.hit_guide_id.as_deref(), Some("toolbar.btn_b"));
    assert_eq!(click.dispatched_command.as_deref(), Some("cmd.b"));

    let key = rt.dispatch_key_with_origin("Ctrl+S", InputOrigin::Agent);
    assert_eq!(key.origin, InputOrigin::Agent);
    assert!(!key.cursor_moved);
    assert_eq!(key.matched_command.as_deref(), Some("file.save"));
}

#[test]
fn reveal_plan_for_hidden_tab_and_10k_virtual_list() {
    let mut rt = UniversalUiRuntime::new(800.0, 600.0);
    rt.view_model.set_bool("Vm.ShowPerfTab", false);
    rt.view_model.set_bool("Vm.ExpandLogGroup", false);
    rt.view_model.set_list_count("Vm.LogRows", 10_000);
    rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <Panel id="perf_tab" if="Vm.ShowPerfTab" guide-reveal="click:tab.perf">
                    <Panel id="log_grp" if="Vm.ExpandLogGroup" guide-reveal="click:grp.logs">
                        <VirtualList id="log_list" guide-id="perf.log_list" source="Vm.LogRows" item-height="28" />
                    </Panel>
                </Panel>
            </Panel>
        "#,
        )
        .unwrap();

    let plan = rt.plan_reveal_for_target("perf.log_list.row_5000");
    assert_eq!(plan.len(), 3);
    assert_eq!(plan[0].target_guide_id, "tab.perf");
    assert_eq!(plan[1].target_guide_id, "grp.logs");
    assert_eq!(plan[2].action, "scroll_to_row");
    assert_eq!(plan[2].row_index, Some(5000));
    assert!((plan[2].scroll_y.unwrap() - 140_000.0).abs() < 0.01);
}

#[test]
fn spotlight_tooltip_avoids_popup_menu_and_blocks_off_target_human_click() {
    let mut rt = UniversalUiRuntime::new(1280.0, 720.0);
    rt.hot_reload_rhss(
            r#"
            #root { width: 1280px; height: 720px; }
            #popup_menu { position: absolute; left: 200px; top: 120px; width: 240px; height: 220px; background: #111827; }
            #menu_item { width: 220px; height: 36px; background: #1f2937; }
        "#,
        );
    rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <Panel id="popup_menu" class="popup-menu">
                    <Button id="menu_item" guide-id="menu.ai_guide" on-click="guide.open">AI 引导教程</Button>
                </Panel>
            </Panel>
        "#,
        )
        .unwrap();

    rt.set_guide_spotlight(GuideSpotlightOverlay {
        active: true,
        target_guide_id: "menu.ai_guide".into(),
        dim_alpha: 0.68,
        tooltip_title: "打开引导教程".into(),
        tooltip_body: "点击菜单中的 AI 引导教程".into(),
        step_index: 0,
        step_total: 3,
        ..Default::default()
    });
    let pkt = rt.build_frame(0.016).clone();
    let popup_rect = pkt
        .nodes
        .iter()
        .find(|n| n.id == "popup_menu")
        .unwrap()
        .rect;
    assert!(overlap_area(pkt.guide_overlay.tooltip_rect, popup_rect) < 0.01);

    // Human clicks outside cutout -> deviated + event pushed!
    let dev = rt.hit_test_click_with_origin(10.0, 10.0, InputOrigin::Human);
    assert!(dev.user_deviated);
    let evs = rt.poll_guide_events(0);
    assert!(evs.iter().any(|e| e.topic == "guide.user_deviated"));

    // Human clicks inside cutout -> passes straight through!
    let cr = pkt.guide_overlay.cutout_rect;
    let ok =
        rt.hit_test_click_with_origin(cr[0] + cr[2] * 0.5, cr[1] + cr[3] * 0.5, InputOrigin::Human);
    assert!(!ok.user_deviated);
    assert_eq!(ok.hit_guide_id.as_deref(), Some("menu.ai_guide"));
    assert_eq!(ok.dispatched_command.as_deref(), Some("guide.open"));
}

#[test]
fn toggle_and_checkbox_emit_sdf_pill_and_vector_checkmark() {
    let mut rt = UniversalUiRuntime::new(640.0, 360.0);
    rt.view_model.set_bool("Vm.CastShadow", false);
    rt.view_model.set_bool("Vm.Mipmaps", true);
    rt.hot_reload_rhss(
        r#"
            #root { width: 640px; height: 360px; padding: 12px; gap: 8px; }
            .prop-toggle { height: 22px; color: #141820; }
            .prop-check { height: 22px; color: #141820; }
        "#,
    );
    rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <Toggle id="tog_shadow" class="prop-toggle" bind="Vm.CastShadow" />
                <Checkbox id="chk_mips" class="prop-check" bind="Vm.Mipmaps" label="Generate Mipmaps" />
            </Panel>
        "#,
        )
        .unwrap();

    let pkt0 = rt.build_frame(0.016).clone();
    // Toggle emits 2 SDF instances (pill track + thumb knob) and NO Unicode "○ " text!
    let tog_node = pkt0.nodes.iter().find(|n| n.id == "tog_shadow").unwrap();
    assert!(tog_node.text.is_none());
    assert!(tog_node.rect[2] >= 33.0);
    // Find pill track + thumb knob SDFs (radii[0] == 9.0 for 18px pill, 7.0 for 14px knob)
    let knob_off = pkt0
        .sdf_instances
        .iter()
        .find(|s| (s.radii[0] - 7.0).abs() < 0.2)
        .expect("OFF thumb knob SDF");
    let track_off = pkt0
        .sdf_instances
        .iter()
        .find(|s| (s.radii[0] - 9.0).abs() < 0.2)
        .expect("OFF pill track SDF");
    assert!(knob_off.rect[0] < track_off.rect[0] + track_off.rect[2] * 0.5);

    // Checkbox (checked) emits rounded box SDF + vector checkmark batch (no Unicode "☑ " prefix!)
    let chk_node = pkt0.nodes.iter().find(|n| n.id == "chk_mips").unwrap();
    assert_eq!(chk_node.text.as_deref(), Some("Generate Mipmaps"));
    assert!(!pkt0.vector_vertices.is_empty());

    // Click Toggle -> flips Vm.CastShadow to true and moves thumb knob right!
    let cx = tog_node.rect[0] + tog_node.rect[2] * 0.5;
    let cy = tog_node.rect[1] + tog_node.rect[3] * 0.5;
    let click = rt.hit_test_click_with_origin(cx, cy, InputOrigin::Human);
    assert_eq!(
        click.dispatched_command.as_deref(),
        Some("ui.checkbox.toggle:Vm.CastShadow")
    );
    assert!(rt.view_model.eval_bool("Vm.CastShadow"));

    let pkt1 = rt.build_frame(0.016).clone();
    let knob_on = pkt1
        .sdf_instances
        .iter()
        .find(|s| (s.radii[0] - 7.0).abs() < 0.2)
        .expect("ON thumb knob SDF");
    let track_on = pkt1
        .sdf_instances
        .iter()
        .find(|s| (s.radii[0] - 9.0).abs() < 0.2)
        .expect("ON pill track SDF");
    assert!(knob_on.rect[0] > track_on.rect[0] + track_on.rect[2] * 0.5);
}

#[test]
fn vector_mesh_particles_and_curve_emit_vector_batches() {
    let mut rt = UniversalUiRuntime::new(640.0, 360.0);
    rt.view_model.set_string(
        "Vm.Particles",
        "0.25,0.35,4.0,#38BDF8,0.9;0.60,0.52,5.5,#F59E0B,0.85",
    );
    rt.view_model
        .set_string("Vm.Curve", "0.0,0.1;0.4,0.95;0.8,0.55;1.0,0.0");
    rt.hot_reload_rhss(
        r#"
            #root { width: 640px; height: 360px; padding: 10px; gap: 8px; }
            .vfx-box { width: 300px; height: 150px; }
        "#,
    );
    rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <VectorMesh id="vm_particles" class="vfx-box" kind="particles" source="Vm.Particles" floor-y="0.86" emitter="0.5,0.2" />
                <VectorMesh id="vm_curve" class="vfx-box" kind="curve" source="Vm.Curve" />
            </Panel>
        "#,
        )
        .unwrap();
    let pkt = rt.build_frame(0.016);
    assert_eq!(pkt.vector_batches.len(), 2);
    assert!(pkt.vector_vertices.len() > 100);
}

#[test]
fn vector_mesh_retainer_invalidates_on_vm_particles_and_curve_update() {
    let mut rt = UniversalUiRuntime::new(640.0, 360.0);
    rt.view_model
        .set_string("Vm.Particles", "0.25,0.35,4.0,#38BDF8,0.9");
    rt.view_model
        .set_string("Vm.Curve", "0.0,0.1;0.5,0.9;1.0,0.0");
    rt.hot_reload_rhss(
        r#"
            #root { width: 640px; height: 360px; }
            #ret_card { width: 320px; height: 320px; layer: retainer; }
            .vfx-box { width: 300px; height: 140px; }
        "#,
    );
    rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <Panel id="ret_card">
                    <VectorMesh id="vm_particles" class="vfx-box" kind="particles" source="Vm.Particles" floor-y="0.86" emitter="0.5,0.2" />
                    <VectorMesh id="vm_curve" class="vfx-box" kind="curve" source="Vm.Curve" />
                </Panel>
            </Panel>
        "#,
        )
        .unwrap();

    let verts_1 = {
        let pkt1 = rt.build_frame(0.016);
        assert_eq!(pkt1.retainer_stats.redrawn_this_frame, 1);
        assert_eq!(pkt1.retainer_stats.cached_reused_this_frame, 0);
        assert_eq!(pkt1.vector_batches.len(), 2);
        pkt1.vector_vertices.len()
    };
    let hashes_1: Vec<u64> = rt.retainer_hashes.values().map(|v| v.0).collect();

    {
        let pkt2 = rt.build_frame(0.016);
        assert_eq!(pkt2.retainer_stats.cached_reused_this_frame, 1);
        assert_eq!(pkt2.retainer_stats.redrawn_this_frame, 0);
    }

    rt.view_model.set_string(
        "Vm.Particles",
        "0.25,0.35,4.0,#38BDF8,0.9;0.70,0.60,6.0,#F59E0B,0.85",
    );
    let verts_3 = {
        let pkt3 = rt.build_frame(0.016);
        assert_eq!(pkt3.retainer_stats.redrawn_this_frame, 1);
        assert_eq!(pkt3.retainer_stats.cached_reused_this_frame, 0);
        assert_eq!(pkt3.vector_batches.len(), 2);
        assert!(pkt3.vector_vertices.len() > verts_1);
        pkt3.vector_vertices.len()
    };
    let hashes_3: Vec<u64> = rt.retainer_hashes.values().map(|v| v.0).collect();
    assert_ne!(hashes_1, hashes_3);

    {
        let pkt4 = rt.build_frame(0.016);
        assert_eq!(pkt4.retainer_stats.cached_reused_this_frame, 1);
    }

    rt.view_model
        .set_string("Vm.Curve", "0.0,0.2;0.25,0.8;0.75,0.4;1.0,1.0");
    {
        let pkt5 = rt.build_frame(0.016);
        assert_eq!(pkt5.retainer_stats.redrawn_this_frame, 1);
        assert_eq!(pkt5.retainer_stats.cached_reused_this_frame, 0);
        assert_eq!(pkt5.vector_batches.len(), 2);
        assert_ne!(pkt5.vector_vertices.len(), verts_3);
    }
    let hashes_5: Vec<u64> = rt.retainer_hashes.values().map(|v| v.0).collect();
    assert_ne!(hashes_3, hashes_5);
}

#[test]
fn vector_mesh_nan_inf_inputs_and_clip_rect() {
    let mut rt = UniversalUiRuntime::new(640.0, 360.0);
    rt.view_model.set_string(
        "Vm.BadParticles",
        "0.5,0.5,NaN,#38BDF8,Infinity;NaN,0.5,4.0,#38BDF8,0.8;0.25,0.25,5.0,#F59E0B,0.9",
    );
    rt.view_model
        .set_string("Vm.BadCurve", "0.0,0.2;NaN,0.5;0.5,Infinity;1.0,0.8");
    rt.hot_reload_rhss(
        r#"
            #root { width: 640px; height: 360px; }
            .vm-box { position: absolute; left: 40px; top: 30px; width: 200px; height: 120px; }
            .vm-box2 { position: absolute; left: 260px; top: 30px; width: 180px; height: 100px; }
            .vm-box3 { position: absolute; left: 40px; top: 180px; width: 160px; height: 120px; }
        "#,
    );
    rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <VectorMesh id="vm_p" class="vm-box" kind="particles" source="Vm.BadParticles" floor-y="NaN" emitter="NaN,Infinity" stroke-width="NaN" vertex-dot-radius="Infinity" emissive="NaN" />
                <VectorMesh id="vm_c" class="vm-box2" kind="curve" source="Vm.BadCurve" />
                <VectorMesh id="vm_r" class="vm-box3" kind="radar" values="NaN,Infinity,0.8,0.6,0.7" />
            </Panel>
        "#,
        )
        .unwrap();

    let pkt = rt.build_frame(0.016);
    assert_eq!(pkt.vector_batches.len(), 3);
    assert!(!pkt.vector_vertices.is_empty());

    for v in &pkt.vector_vertices {
        assert!(
            v.pos[0].is_finite() && v.pos[1].is_finite(),
            "non-finite pos: {:?}",
            v.pos
        );
        assert!(
            v.uv[0].is_finite() && v.uv[1].is_finite(),
            "non-finite uv: {:?}",
            v.uv
        );
        assert!(
            v.color.iter().all(|c| c.is_finite()),
            "non-finite color: {:?}",
            v.color
        );
        assert!(
            v.edge_alpha.is_finite(),
            "non-finite edge_alpha: {}",
            v.edge_alpha
        );
        assert!(
            v.emissive.is_finite(),
            "non-finite emissive: {}",
            v.emissive
        );
    }

    // Each VectorMesh must clip tightly to its own widget bounds even without parent overflow: hidden
    assert_eq!(pkt.vector_batches[0].clip_rect, [40.0, 30.0, 240.0, 150.0]);
    assert_eq!(pkt.vector_batches[1].clip_rect, [260.0, 30.0, 440.0, 130.0]);
    assert_eq!(pkt.vector_batches[2].clip_rect, [40.0, 180.0, 200.0, 300.0]);
}

#[test]
fn vector_mesh_draws_above_own_background_sdf() {
    let mut rt = UniversalUiRuntime::new(640.0, 360.0);
    rt.view_model
        .set_string("Vm.Curve", "0.0,0.1;0.5,0.9;1.0,0.2");
    rt.hot_reload_rhss(
        r#"
            #root { width: 640px; height: 360px; }
            .u7-curve-box {
                width: 300px;
                height: 150px;
                background: rgba(229, 233, 240, 0.86);
            }
        "#,
    );
    rt.hot_reload_rhui(
        r#"
            <Panel id="root">
                <VectorMesh id="vm_curve" class="u7-curve-box" kind="curve" source="Vm.Curve" />
            </Panel>
        "#,
    )
    .unwrap();

    let pkt = rt.build_frame(0.016);
    let sdf_idx = pkt
        .commands
        .iter()
        .position(|c| matches!(c, UiPassCommand::DrawSdfRange { .. }))
        .expect("expected DrawSdfRange for VectorMesh background");
    let vec_idx = pkt
        .commands
        .iter()
        .position(|c| matches!(c, UiPassCommand::DrawVectorBatch { .. }))
        .expect("expected DrawVectorBatch for VectorMesh");
    assert!(
        sdf_idx < vec_idx,
        "VectorMesh background DrawSdfRange ({sdf_idx}) must be emitted before DrawVectorBatch ({vec_idx})"
    );
}

#[test]
fn vector_mesh_canvas_kind_nan_guards_and_retainer_hash() {
    let mut rt = UniversalUiRuntime::new(640.0, 360.0);
    rt.view_model.set_string(
        "Vm.CanvasTris",
        "0.2,0.2,0.8,0.2,0.5,0.8,#2563EB,0.25;NaN,0.2,0.5,0.5,0.8,0.8,#EF4444,0.5",
    );
    rt.view_model.set_string(
        "Vm.CanvasSegs",
        "0.2,0.2,0.8,0.8,2.5,#10B981,0.9;0.1,Infinity,0.9,0.9,2.0,#F59E0B",
    );
    rt.view_model.set_string(
        "Vm.CanvasDots",
        "0.5,0.5,4.5,#2563EB,1.0;0.2,NaN,3.0,#EF4444",
    );
    rt.hot_reload_rhss(
        r#"
            #root { width: 640px; height: 360px; }
            .canvas-box { position: absolute; left: 24px; top: 24px; width: 280px; height: 220px; }
        "#,
    );
    rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <VectorMesh id="vm_canvas" class="canvas-box" kind="canvas" tris-source="Vm.CanvasTris" segs-source="Vm.CanvasSegs" dots-source="Vm.CanvasDots" />
            </Panel>
        "#,
        )
        .unwrap();

    let pkt1 = rt.build_frame(0.016);
    assert_eq!(pkt1.vector_batches.len(), 1);
    assert_eq!(pkt1.vector_batches[0].clip_rect, [24.0, 24.0, 304.0, 244.0]);
    for v in &pkt1.vector_vertices {
        assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
        assert!(v.color.iter().all(|c| c.is_finite()));
    }

    let count_before = pkt1.vector_vertices.len();
    rt.view_model.set_string(
        "Vm.CanvasDots",
        "0.5,0.5,4.5,#2563EB,1.0;0.2,0.3,4.0,#10B981,0.9",
    );
    let pkt2 = rt.build_frame(0.016);
    assert!(pkt2.vector_vertices.len() > count_before);
}

#[test]
fn h1_tabbar_emits_tab_nodes_and_h2_retainer_cache_preserves_synthesized_snapshot_nodes() {
    let mut rt = UniversalUiRuntime::new(640.0, 360.0);
    rt.view_model.set_list(
        "Vm.SceneTree",
        vec![
            "@row|-|1|0|1|ent_player|Player|Node3D".into(),
            "@row|0|0|0|1|ent_body|Body|MeshInstance3D".into(),
            "@row|0|0|0|1|ent_cam|Camera3D|Camera3D".into(),
        ],
    );
    rt.view_model.set_string("Dock.Active", "Scene");

    rt.hot_reload_rhss(
            r#"
            #root { width: 640px; height: 360px; flex-direction: column; }
            #dock { width: 260px; height: 320px; flex-direction: column; layer: retainer; background-color: #292929; }
            #tabs { width: 100%; height: 28px; }
            #tree { width: 100%; height: 240px; }
        "#,
        );
    rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <Panel id="dock">
                    <TabBar id="tabs" tabs="Scene,Import" active="{Dock.Active}" />
                    <TreeDataGrid id="tree" source="Vm.SceneTree" columns="name:Name:1*,vis::24px" row-height="24px" />
                </Panel>
            </Panel>
        "#,
        )
        .unwrap();

    // Frame 1: retainer redraws, must emit Tab ("Scene", "Import") and TreeRow ("Player", "Body", "Camera3D")
    let snap1: Vec<(String, String, [f32; 4])> = {
        let pkt1 = rt.build_frame(0.016);
        assert_eq!(pkt1.retainer_stats.redrawn_this_frame, 1);
        assert_eq!(pkt1.retainer_stats.cached_reused_this_frame, 0);
        pkt1.nodes
            .iter()
            .filter(|n| n.tag == "Tab" || n.tag == "TreeRow")
            .map(|n| (n.tag.clone(), n.text.clone().unwrap_or_default(), n.rect))
            .collect()
    };
    assert!(
        snap1
            .iter()
            .any(|(tag, txt, r)| tag == "Tab" && txt == "Scene" && r[2] > 20.0),
        "snap1={snap1:?}"
    );
    assert!(
        snap1
            .iter()
            .any(|(tag, txt, r)| tag == "Tab" && txt == "Import" && r[2] > 20.0),
        "snap1={snap1:?}"
    );
    assert!(
        snap1
            .iter()
            .any(|(tag, txt, _)| tag == "TreeRow" && txt.contains("Player")),
        "snap1={snap1:?}"
    );
    assert!(
        snap1
            .iter()
            .any(|(tag, txt, _)| tag == "TreeRow" && txt == "Body")
    );
    assert!(
        snap1
            .iter()
            .any(|(tag, txt, _)| tag == "TreeRow" && txt == "Camera3D")
    );

    // Frame 2: force a rebuild outside the retainer so build_frame enters the retainer cache-hit path
    rt.view_model.set_string("Unrelated.Tick", "1");
    let snap2: Vec<(String, String, [f32; 4])> = {
        let pkt2 = rt.build_frame(0.016);
        assert_eq!(pkt2.retainer_stats.cached_reused_this_frame, 1);
        assert_eq!(pkt2.retainer_stats.redrawn_this_frame, 0);
        pkt2.nodes
            .iter()
            .filter(|n| n.tag == "Tab" || n.tag == "TreeRow")
            .map(|n| (n.tag.clone(), n.text.clone().unwrap_or_default(), n.rect))
            .collect()
    };
    assert_eq!(
        snap1, snap2,
        "H2: retainer cache-hit frame must preserve identical Tab and TreeRow snapshot nodes"
    );
}

#[test]
fn white_space_nowrap_overflow_hidden_clips_single_line_without_wrapping() {
    let mut rt = UniversalUiRuntime::new(400.0, 200.0);
    rt.hot_reload_rhss(
            r#"
            .root { width: 400px; height: 200px; flex-direction: column; }
            .clip-lbl { width: 64px; height: 28px; padding: 0px 4px 0px 8px; font-size: 14px; white-space: nowrap; overflow: hidden; }
            "#,
        );
    rt.hot_reload_rhui(
            r#"<Panel class="root"><Text id="lbl" class="clip-lbl">Ignore Occlusion Culling</Text></Panel>"#,
        )
        .unwrap();
    let pkt = rt.build_frame(0.016);
    let all_glyphs: Vec<([f32; 4], [f32; 4])> = pkt
        .vector_glyphs
        .iter()
        .map(|g| (g.rect, g.clip_rect))
        .chain(pkt.msdf_glyphs.iter().map(|g| (g.rect, g.clip_rect)))
        .chain(pkt.sdf_r8_glyphs.iter().map(|g| (g.rect, g.clip_rect)))
        .chain(pkt.coverage_glyphs.iter().map(|g| (g.rect, g.clip_rect)))
        .collect();
    assert!(!all_glyphs.is_empty(), "expected glyphs for nowrap label");
    let ys: Vec<f32> = all_glyphs.iter().map(|(r, _)| r[1]).collect();
    let min_y = ys.iter().copied().fold(f32::INFINITY, f32::min);
    let max_y = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_y - min_y < 8.0,
        "nowrap label must stay single-line, got y span {min_y}..{max_y}"
    );
    for (_, clip_rect) in &all_glyphs {
        assert!(
            clip_rect[2] <= 60.5,
            "nowrap+overflow:hidden must clip to width-padding_right (60px), got {:?}",
            clip_rect
        );
    }
}

#[test]
fn tab_strip_overflow_tabs_emit_semantic_tab_nodes() {
    let mut rt = UniversalUiRuntime::new(400.0, 120.0);
    rt.hot_reload_rhss(
        r#"
            .root { width: 400px; height: 120px; flex-direction: row; }
            .tabs { width: 200px; height: 32px; flex-direction: row; }
            .tab { width: 96px; height: 32px; }
            "#,
    );
    rt.hot_reload_rhui(
            r#"<Panel class="root"><Panel id="dock_tabbar_right" class="tabs" overflow-tabs="Groups:80"><Button id="t1" class="tab">Inspector</Button><Button id="t2" class="tab">Signals</Button></Panel></Panel>"#,
        )
        .unwrap();
    let pkt = rt.build_frame(0.016);
    let insp_idx = pkt
        .nodes
        .iter()
        .position(|n| n.text.as_deref() == Some("Inspector"))
        .expect("Inspector tab");
    let sig_idx = pkt
        .nodes
        .iter()
        .position(|n| n.text.as_deref() == Some("Signals"))
        .expect("Signals tab");
    let grp_idx = pkt
        .nodes
        .iter()
        .position(|n| n.tag == "Tab" && n.text.as_deref() == Some("Groups"))
        .expect("overflowed Groups tab must be emitted in snapshot");
    assert!(
        insp_idx < sig_idx && sig_idx < grp_idx,
        "overflowed tabs must appear after visible tabs in reading order: insp={insp_idx} sig={sig_idx} grp={grp_idx}"
    );
    let grp = &pkt.nodes[grp_idx];
    assert!(
        !grp.pointer_events,
        "overflowed tab must not intercept pointer hits over visible tabs"
    );
    assert!(
        (grp.rect[2] - 80.0).abs() < 0.5,
        "expected width 80, got {:?}",
        grp.rect
    );
}

#[cfg(feature = "dev-tools")]
#[test]
fn test_harness_origin_requires_arming_and_emits_rmb_context_menu_when_armed() {
    let mut rt = UniversalUiRuntime::new(800.0, 600.0);
    rt.set_test_harness_armed(false);
    rt.view_model.set_list(
        "Vm.FileTree",
        vec!["@row|-|1|0|1|parity_b.svg|parity_b.svg".to_string()],
    );
    rt.hot_reload_rhss(
        r#"
            #root { width: 800px; height: 600px; flex-direction: column; padding: 12px; gap: 8px; }
            #btn_go { width: 140px; height: 32px; }
            #fs_dock_tree { width: 260px; height: 120px; }
            "#,
    );
    rt.hot_reload_rhui(
            r#"
            <Panel id="root">
                <Button id="btn_go" on-click="cmd.go">Go</Button>
                <TreeDataGrid id="fs_dock_tree" source="Vm.FileTree" columns="name:Name:1*" row-height="24px" header-height="0px" />
            </Panel>
            "#,
        )
        .unwrap();

    let (btn_cx, btn_cy, row_cx, row_cy) = {
        let pkt = rt.build_frame(0.016);
        let btn = pkt.nodes.iter().find(|n| n.id == "btn_go").expect("btn_go");
        let row = pkt
            .nodes
            .iter()
            .find(|n| n.tag == "TreeRow")
            .expect("TreeRow");
        (
            btn.rect[0] + btn.rect[2] * 0.5,
            btn.rect[1] + btn.rect[3] * 0.5,
            row.rect[0] + row.rect[2] * 0.5,
            row.rect[1] + row.rect[3] * 0.5,
        )
    };

    // 1. Unarmed TestHarness must be strictly rejected / no-op for hover, LMB, RMB, key, and helper!
    assert_eq!(
        rt.update_hover_with_origin(btn_cx, btn_cy, InputOrigin::TestHarness),
        None
    );
    assert_eq!(rt.human_hover_id, None);
    rt.pointer_button = 3;
    rt.view_model
        .set_string("__rh.pointer_button".to_string(), "3".to_string());
    let unarmed_rmb = rt.hit_test_click_with_origin(row_cx, row_cy, InputOrigin::TestHarness);
    assert!(unarmed_rmb.hit_element_id.is_none());
    assert!(unarmed_rmb.dispatched_command.is_none());
    assert!(rt.drain_widget_events().is_empty());
    assert!(rt.focused_id.is_none());
    assert!(
        !rt.dispatch_key_with_origin("Esc", InputOrigin::TestHarness)
            .accepted
    );
    assert_eq!(
        rt.dispatch_test_harness_pointer("click", row_cx, row_cy, 3)
            .unwrap_err(),
        "test_harness_not_armed"
    );

    // 2. Armed TestHarness traverses exact hover, LMB focus/dispatch, and RMB context menu emission!
    rt.set_test_harness_armed(true);
    let hovered = rt.update_hover_with_origin(btn_cx, btn_cy, InputOrigin::TestHarness);
    assert_eq!(hovered.as_deref(), Some("btn_go"));
    assert_eq!(rt.human_hover_id.as_deref(), Some("btn_go"));

    let lmb = rt
        .dispatch_test_harness_pointer("click", btn_cx, btn_cy, 1)
        .unwrap();
    assert_eq!(lmb.origin, InputOrigin::TestHarness);
    assert!(!lmb.cursor_moved);
    assert_eq!(lmb.hit_element_id.as_deref(), Some("btn_go"));
    assert_eq!(lmb.dispatched_command.as_deref(), Some("cmd.go"));
    assert_eq!(rt.focused_id.as_deref(), Some("btn_go"));
    let _ = rt.drain_widget_events();

    let rmb = rt
        .dispatch_test_harness_pointer("click", row_cx, row_cy, 3)
        .unwrap();
    assert_eq!(rmb.origin, InputOrigin::TestHarness);
    assert!(!rmb.cursor_moved);
    let cmd = rmb.dispatched_command.as_deref().unwrap_or("");
    assert!(
        cmd.starts_with("ui.context_menu.open:fs_dock_tree_node_0:"),
        "got {cmd}"
    );
    let events = rt.drain_widget_events();
    assert!(
        events
            .iter()
            .any(|e| e.starts_with("ui.treegrid.select:Vm.FileTree:0:parity_b.svg")),
        "expected treegrid select event, got {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| e.starts_with("ui.context_menu.open:fs_dock_tree_node_0:")),
        "expected context menu open event, got {events:?}"
    );
}

#[test]
fn retainer_cached_panel_preserves_scrollbar_drag_and_blocks_click_passthrough() {
    let mut rt = UniversalUiRuntime::new(640.0, 480.0);
    rt.hot_reload_rhss(
        r#"
            .ret-scroll {
                layer: retainer;
                width: 240px;
                height: 160px;
                overflow: scroll;
                flex-direction: column;
            }
            .row-btn {
                width: 240px;
                height: 60px;
                flex-shrink: 0;
            }
            "#,
    );
    rt.hot_reload_rhui(
        r#"
            <Panel id="dock_scroll" class="ret-scroll">
                <Button id="b0" class="row-btn" on-click="row.0">R0</Button>
                <Button id="b1" class="row-btn" on-click="row.1">R1</Button>
                <Button id="b2" class="row-btn" on-click="row.2">R2</Button>
                <Button id="b3" class="row-btn" on-click="row.3">R3</Button>
                <Button id="b4" class="row-btn" on-click="row.4">R4</Button>
            </Panel>
            "#,
    )
    .unwrap();

    let _pkt1 = rt.build_frame(0.016);
    let pkt2 = rt.build_frame(0.016);
    assert!(
        pkt2.retainer_stats.cpu_retainer_skips >= 1,
        "expected retainer skip on frame 2"
    );
    let sb = rt
        .scrollbar_hits
        .iter()
        .find(|s| s.node_id == "dock_scroll" && s.vertical)
        .cloned()
        .expect("scrollbar hit preserved across retainer cache skip");

    let sx = sb.thumb_rect[0] + sb.thumb_rect[2] * 0.5;
    let sy = sb.thumb_rect[1] + sb.thumb_rect[3] * 0.5;
    assert_eq!(
        rt.set_pointer_down(sx, sy, true).as_deref(),
        Some("dock_scroll")
    );
    let click_on_sb = rt.hit_test_click(sx, sy);
    assert_eq!(
        click_on_sb.dispatched_command, None,
        "scrollbar must block click passthrough"
    );
    assert!(click_on_sb.blocked_3d_scene);

    let _ = rt.set_pointer_down(sx, sy + 45.0, true);
    let _ = rt.set_pointer_down(sx, sy + 45.0, false);
    let scrolled = *rt.scroll_offsets.get("dock_scroll").unwrap_or(&0.0);
    assert!(
        scrolled > 10.0,
        "expected scroll_offsets to increase after drag, got {scrolled}"
    );
}

#[test]
fn probe_all_at_hits_non_interactive_text_while_probe_pointer_skips_it() {
    let mut rt = UniversalUiRuntime::new(640.0, 480.0);
    rt.hot_reload_rhui(
            r#"
            <Panel id="root" style="width: 640px; height: 480px;">
                <Panel id="card" style="position: absolute; left: 20px; top: 20px; width: 200px; height: 80px;">
                    <Text id="static_title" style="position: absolute; left: 8px; top: 8px; width: 140px; height: 28px; pointer-events: none;">Title</Text>
                </Panel>
            </Panel>
            "#,
        )
        .unwrap();
    let _ = rt.build_frame(0.016);
    assert_eq!(
        rt.probe_pointer(40.0, 34.0).map(|n| n.id.as_str()),
        Some("card")
    );
    let stack = rt.probe_all_at(40.0, 34.0);
    assert_eq!(stack.first().map(|n| n.id.as_str()), Some("static_title"));
    assert!(stack.iter().any(|n| n.id == "card"));
}

#[test]
fn scrollable_treegrid_eye_button_does_not_overlap_vertical_scrollbar() {
    let mut rt = UniversalUiRuntime::new(320.0, 260.0);
    let rows: Vec<String> = (0..30)
        .map(|i| format!("@row|-|1|0|1|00000000-0000-0000-0000-{i:012x}|Mesh_{i:03}||@vis:1"))
        .collect();
    rt.view_model.set_list("Vm.OutlinerTree", rows);
    rt.hot_reload_rhui(
            r#"
            <Panel id="root" style="width: 320px; height: 260px;">
                <TreeDataGrid id="outliner_vlist" style="position: absolute; left: 0px; top: 0px; width: 240px; height: 180px;" source="Vm.OutlinerTree" columns="name:Node:1*,scr::14px,vis::22px" row-height="24px" header-height="0px" />
            </Panel>
            "#,
        )
        .unwrap();

    let vis_node = {
        let pkt = rt.build_frame(0.016);
        pkt.nodes
            .iter()
            .find(|n| n.id == "outliner_vlist_vis_0")
            .cloned()
            .expect("treegrid visibility toggle node must be emitted")
    };
    let sb = rt
        .scrollbar_hits
        .iter()
        .find(|s| s.node_id == "outliner_vlist" && s.vertical)
        .cloned()
        .expect("scrollable treegrid must emit vertical scrollbar");

    assert!(
        vis_node.rect[0] + vis_node.rect[2] <= sb.track_rect[0] - 2.5,
        "eye column right edge ({}) must stay strictly left of scrollbar hit zone ({})",
        vis_node.rect[0] + vis_node.rect[2],
        sb.track_rect[0] - 2.5,
    );

    let ex = vis_node.rect[0] + vis_node.rect[2] * 0.5;
    let ey = vis_node.rect[1] + vis_node.rect[3] * 0.5;
    assert!(
        !sb.contains_point(ex, ey),
        "scrollbar must not swallow clicks on eye icon"
    );

    let _ = rt.set_pointer_down(ex, ey, true);
    let hit = rt.hit_test_click(ex, ey);
    let _ = rt.set_pointer_down(ex, ey, false);
    assert!(
        hit.dispatched_command
            .as_deref()
            .unwrap_or("")
            .starts_with("ui.treegrid.vis:Vm.OutlinerTree:0:"),
        "clicking eye icon must dispatch ui.treegrid.vis, got {:?}",
        hit.dispatched_command
    );
    let evs = rt.drain_widget_events();
    assert!(
        evs.iter()
            .any(|e| e.starts_with("ui.treegrid.vis:Vm.OutlinerTree:0:")),
        "widget events must contain ui.treegrid.vis, got {:?}",
        evs
    );
}

#[test]
fn retainer_cached_treegrid_redraws_when_row_visibility_changes() {
    let mut rt = UniversalUiRuntime::new(320.0, 260.0);
    rt.hot_reload_rhss(".dock-ret { layer: retainer; width: 260px; height: 220px; }");
    rt.view_model.set_list(
        "Vm.OutlinerTree",
        vec!["@row|-|1|0|1|00000000-0000-0000-0000-000000000001|Mesh_001||@vis:1".into()],
    );
    rt.hot_reload_rhui(
            r#"
            <Panel id="dock_ret" class="dock-ret">
                <TreeDataGrid id="outliner_vlist" style="width: 240px; height: 180px;" source="Vm.OutlinerTree" columns="name:Node:1*,scr::14px,vis::22px" row-height="24px" header-height="0px" />
            </Panel>
            "#,
        )
        .unwrap();

    let _ = rt.build_frame(0.016);
    let pkt_cached = rt.build_frame(0.016);
    assert!(pkt_cached.retainer_stats.cached_reused_this_frame >= 1);

    // Toggle row visibility from @vis:1 -> @vis:0 with identical row count and selection!
    rt.view_model.set_list(
        "Vm.OutlinerTree",
        vec!["@row|-|1|0|0|00000000-0000-0000-0000-000000000001|Mesh_001||@vis:0".into()],
    );
    let pkt_after = rt.build_frame(0.016);
    assert_eq!(
        pkt_after.retainer_stats.cached_reused_this_frame, 0,
        "retainer cache must invalidate and redraw when TreeDataGrid cell visibility changes"
    );
}

#[test]
fn treegrid_reveal_bind_expands_centers_and_focuses_row() {
    let mut rt = UniversalUiRuntime::new(320.0, 260.0);
    rt.hot_reload_rhss(".dock-ret { layer: retainer; width: 260px; height: 220px; }");
    // Root (index 0, collapsed=0) + 40 child rows (indices 1..=40); row height 20px, viewport 120px (6 visible rows).
    let mut rows = vec!["@row|-|0|0|1|root-0|RootGroup||@vis:1".to_string()];
    for i in 1..=40 {
        rows.push(format!("@row|0|1|0|1|mesh-{i:03}|Mesh_{i:03}||@vis:1"));
    }
    rt.view_model.set_list("Vm.OutlinerTree", rows);
    rt.view_model.set_string("Vm.OutlinerRevealToken", "");
    rt.hot_reload_rhui(
            r#"
            <Panel id="dock_ret" class="dock-ret">
                <TreeDataGrid id="outliner_vlist" style="width: 240px; height: 120px;" source="Vm.OutlinerTree" reveal-bind="Vm.OutlinerRevealToken" columns="name:Node:1*,scr::14px,vis::22px" row-height="20px" header-height="0px" />
            </Panel>
            "#,
        )
        .unwrap();

    let _ = rt.build_frame(0.016);
    let pkt_cached = rt.build_frame(0.016);
    assert!(pkt_cached.retainer_stats.cached_reused_this_frame >= 1);
    assert_eq!(
        *rt.scroll_offsets.get("outliner_vlist").unwrap_or(&0.0),
        0.0
    );
    assert!(rt.focused_id.is_none());

    // Trigger reveal for collapsed child #25 (visible row index 25 once root expands: center_y = 25.5 * 20 = 510, scroll = 510 - 60 = 450).
    rt.view_model
        .set_string("Vm.OutlinerRevealToken", "1:mesh-025");
    let (cached_reused, row_center_y, grid_center_y) = {
        let pkt_reveal = rt.build_frame(0.016);
        let revealed_node = pkt_reveal
            .nodes
            .iter()
            .find(|n| n.id == "outliner_vlist_node_25")
            .expect("revealed row must be instantiated in visible window");
        let grid_node = pkt_reveal
            .nodes
            .iter()
            .find(|n| n.id == "outliner_vlist")
            .expect("outliner_vlist node");
        (
            pkt_reveal.retainer_stats.cached_reused_this_frame,
            revealed_node.rect[1] + revealed_node.rect[3] * 0.5,
            grid_node.rect[1] + grid_node.rect[3] * 0.5,
        )
    };
    assert_eq!(
        cached_reused, 0,
        "retainer must redraw immediately when reveal-bind fires"
    );
    let scroll_y = *rt.scroll_offsets.get("outliner_vlist").unwrap_or(&-1.0);
    assert!(
        (scroll_y - 450.0).abs() < 1.0,
        "expected centered scroll_y ~= 450.0, got {scroll_y}"
    );
    assert_eq!(
        rt.focused_id.as_deref(),
        Some("outliner_vlist_node_25"),
        "reveal-bind must focus the revealed TreeDataGrid row"
    );
    assert!(
        (row_center_y - grid_center_y).abs() <= 1.0,
        "revealed row center ({row_center_y}) must match grid center ({grid_center_y})"
    );
}

#[test]
fn drag_number_edit_preserves_prefix_and_unit_and_commits_on_3d_scene_click() {
    let mut rt = UniversalUiRuntime::new(600.0, 400.0);
    rt.hot_reload_rhss(
            ".dn { width: 110px; height: 26px; font-size: 12px; } .panel { width: 130px; height: 60px; padding: 8px; }",
        );
    rt.view_model.set_float("Vm.PosX", 0.0);
    rt.hot_reload_rhui(
            r#"
            <Panel id="insp" class="panel">
                <DragNumber id="dn_pos_x" class="dn" variant="godot" axis="X" bind="Vm.PosX" precision="1" unit="m" />
            </Panel>
            "#,
        )
        .unwrap();

    let dn_rect = {
        let pkt = rt.build_frame(0.016);
        pkt.nodes
            .iter()
            .find(|n| n.id == "dn_pos_x")
            .expect("dn_pos_x node")
            .rect
    };
    let cx = dn_rect[0] + dn_rect[2] * 0.5;
    let cy = dn_rect[1] + dn_rect[3] * 0.5;

    // 1. Click without dragging -> enters inline DragNumber text edit mode with Ctrl+A selection
    rt.pointer_button = 1;
    let _ = rt.set_pointer_down(cx, cy, true);
    let _ = rt.hit_test_click(cx, cy);
    let _ = rt.set_pointer_down(cx, cy, false);
    assert_eq!(rt.focused_id.as_deref(), Some("dn_pos_x"));
    assert!(rt.drag_number_edit.is_some());

    // Verify selection highlight + caret stay strictly right of the 'x' prefix (>= 24px) and left of unit 'm'!
    {
        let pkt_edit = rt.build_frame(0.016);
        let sel_quad = pkt_edit
            .sdf_instances
            .iter()
            .find(|q| (q.color0[0] - 0.18).abs() < 0.02 && (q.color0[2] - 0.92).abs() < 0.02)
            .expect("selection highlight quad must be emitted in edit mode");
        assert!(
            sel_quad.rect[0] >= dn_rect[0] + 23.0,
            "selection box x={} must sit strictly right of axis prefix (dn_x={})",
            sel_quad.rect[0],
            dn_rect[0]
        );
        assert!(
            sel_quad.clip_rect[2] <= dn_rect[0] + dn_rect[2] - 12.0,
            "selection clip right={} must reserve room for right unit suffix (dn_right={})",
            sel_quad.clip_rect[2],
            dn_rect[0] + dn_rect[2]
        );
    }

    // Type "4.25" while editing
    let _ = rt.handle_text_input("4.25");

    // 2. Right-click in open 3D viewport (x=420, y=220, outside insp panel) -> MUST commit & blur!
    rt.pointer_button = 3;
    let _ = rt.set_pointer_down(420.0, 220.0, true);
    let hit_rmb = rt.hit_test_click(420.0, 220.0);
    let _ = rt.set_pointer_down(420.0, 220.0, false);
    assert!(!hit_rmb.blocked_3d_scene);
    assert!(
        rt.drag_number_edit.is_none(),
        "RMB in 3D scene must commit DragNumber edit"
    );
    assert!(
        rt.focused_id.is_none(),
        "RMB in 3D scene must clear focused_id so WASD works"
    );
    assert!(
        (rt.view_model.eval_float("Vm.PosX").unwrap_or(0.0) - 4.25).abs() < 1e-4,
        "committed DragNumber value must be written to ViewModel"
    );
    let evs = rt.drain_widget_events();
    assert!(
        evs.iter()
            .any(|e| e.starts_with("ui.dragnumber.commit:Vm.PosX:4.25")),
        "RMB in 3D scene must emit ui.dragnumber.commit, got {:?}",
        evs
    );

    // 3. Re-enter edit mode, type "9.5", then Left-click in open 3D viewport -> MUST commit & blur!
    rt.pointer_button = 1;
    let _ = rt.set_pointer_down(cx, cy, true);
    let _ = rt.hit_test_click(cx, cy);
    let _ = rt.set_pointer_down(cx, cy, false);
    assert!(rt.drag_number_edit.is_some());
    let _ = rt.handle_text_input("9.5");

    let _ = rt.set_pointer_down(420.0, 220.0, true);
    let hit_lmb = rt.hit_test_click(420.0, 220.0);
    let _ = rt.set_pointer_down(420.0, 220.0, false);
    assert!(!hit_lmb.blocked_3d_scene);
    assert!(
        rt.drag_number_edit.is_none(),
        "LMB in 3D scene must commit DragNumber edit"
    );
    assert!(
        rt.focused_id.is_none(),
        "LMB in 3D scene must clear focused_id"
    );
    assert!(
        (rt.view_model.eval_float("Vm.PosX").unwrap_or(0.0) - 9.5).abs() < 1e-4,
        "LMB in 3D scene must commit 9.5 to ViewModel"
    );
}

#[test]
fn layout_context_budget_for_plain_nodes() {
    use std::mem::size_of;
    let bytes = size_of::<LayoutNodeContext>();
    let style = size_of::<UiComputedStyle>();
    let overhead = bytes - style;
    eprintln!("optional details={}", size_of::<LayoutDetails>());
    assert!(size_of::<LayoutDetails>() <= 18 * size_of::<usize>());
    eprintln!(
        "slots context={bytes} style={style} overhead={overhead} taffy_style={} hit={} info={} handle={} accessible={} text={}",
        size_of::<tf::Style>(),
        size_of::<HitStyle>(),
        size_of::<ComputedNodeInfo>(),
        size_of::<UiNodeSnapshot>(),
        size_of::<AccessibilityNode>(),
        size_of::<crate::UiSnapshotText>()
    );
    // Ignore growth in the style itself and allow for word size and alignment.
    assert!(
        overhead <= 36 * size_of::<usize>(),
        "plain layout slot retains uncommon metadata: {overhead}"
    );
}

#[test]
fn long_accessible_aliases_reuse_the_published_node_without_mutable_views() {
    let mut ui = UniversalUiRuntime::new(500., 260.);
    let owner = "父级".repeat(12);
    let child = "子节点".repeat(12);
    let guide = "长引导键".repeat(15);
    let page = format!(
        r#"<Panel id="{owner}" style="width:480px;height:240px;"><Button id="{child}" guide-id="{guide}" on-click="original" style="width:200px;height:90px;"/></Panel>"#
    );
    ui.hot_reload_rhui(&page).unwrap();
    let mut held = ui.last_packet().clone();
    let n = &held.nodes[1];
    let live = ui.hit_entries.iter().find(|(h, _)| h.id == child).unwrap();
    assert!(Arc::ptr_eq(&n.0, &live.0.0));
    let access = held.accessibility_snapshot.clone();
    let a = &access.nodes[1];
    assert_eq!(a.id.as_str(), child);
    assert_eq!(a.guide_id.as_str(), guide);
    assert_eq!(a.label.as_str(), child);
    assert_eq!(a.parent_dom_id.as_deref(), Some(owner.as_str()));
    assert!(
        std::ptr::eq(a.id.as_str(), n.id.as_str()),
        "accessibility duplicated the node ID"
    );
    assert!(
        std::ptr::eq(a.guide_id.as_str(), n.guide_id.as_str()),
        "accessibility duplicated the guide ID"
    );
    assert!(std::ptr::eq(a.label.as_str(), n.id.as_str()));
    assert!(std::ptr::eq(
        a.parent_dom_id.as_deref().unwrap(),
        held.nodes[0].id.as_str()
    ));
    let saved = serde_json::to_vec(&access).unwrap();
    let exported = ui.export_accessibility_tree();
    assert_eq!(exported, access);
    assert!(!std::ptr::eq(exported.nodes[1].id.as_str(), n.id.as_str()));
    let weak = Arc::downgrade(&n.0);
    let private = held.nodes[1].make_mut();
    private.id.clear();
    private.guide_id.clear();
    assert_eq!(live.0.id, child);
    assert_eq!(held.accessibility_snapshot, access);
    ui.hot_reload_rhui(r#"<Panel id="next"/>"#).unwrap();
    drop(held);
    drop(ui);
    assert_eq!(serde_json::to_vec(&access).unwrap(), saved);
    let restored: crate::AccessibilityTreeSnapshot = serde_json::from_slice(&saved).unwrap();
    assert_eq!(restored, access);
    drop(access);
    assert!(
        weak.upgrade().is_none(),
        "standalone export retained the render node"
    );
    assert_eq!(serde_json::to_vec(&exported).unwrap(), saved);
}

#[test]
fn shared_guide_hit_rect_and_text_survive_replacement() {
    let mut ui = UniversalUiRuntime::new(600., 300.);
    let label = "已发布的较长文本内容";
    let view = |left| {
        format!(
            r#"<Panel id="root" style="width:580px;height:250px;">
            <Button id="source" guide-hot-target="dest" on-click="go" style="width:90px;height:50px;"/>
            <Text id="dest" style="position:absolute;left:{left}px;top:90px;width:250px;height:60px;">{label}</Text>
        </Panel>"#
        )
    };
    let verify = |ui: &UniversalUiRuntime| {
        let p = ui.last_packet();
        let owner = p.nodes.iter().find(|n| n.id == "source").unwrap();
        let text = p.nodes.iter().find(|n| n.id == "dest").unwrap();
        let hit = ui
            .hit_entries
            .iter()
            .find(|(n, _)| n.id == "source")
            .unwrap();
        assert_ne!(owner.rect, text.rect);
        assert_eq!(owner.hot_rect, text.rect);
        assert_eq!(hit.0.hot_rect, text.rect);
        assert!(
            Arc::ptr_eq(&owner.0, &hit.0.0),
            "guide hit copied render data"
        );
        let a = p
            .accessibility_snapshot
            .nodes
            .iter()
            .find(|n| n.id == "dest")
            .unwrap();
        assert_eq!(a.label.as_str(), label);
        assert!(std::ptr::eq(
            a.label.as_str(),
            text.text.as_deref().unwrap()
        ));
        owner.hot_rect
    };
    ui.hot_reload_rhui(&view(100)).unwrap();
    let before = verify(&ui);
    let saved = ui.last_packet().clone();
    ui.hot_reload_rhui(&view(280)).unwrap();
    assert_ne!(before, verify(&ui));
    assert_eq!(
        saved
            .nodes
            .iter()
            .find(|n| n.id == "source")
            .unwrap()
            .hot_rect,
        before
    );
}

fn overflowing_menu(scale: f32) -> UniversalUiRuntime {
    let mut ui = UniversalUiRuntime::new(640.0, 320.0);
    ui.dpi_scale = scale;
    let mut rows: Vec<_> = (0..36).map(|i| serde_json::json!({
        "id":format!("item{i}"),"label":format!("Option {i}"),"command":format!("choose.{i}")
    })).collect();
    rows[34]["disabled"] = true.into();
    rows[33]["separator"] = true.into();
    show_wire_menu(&mut ui, serde_json::json!({"x":16,"y":80,"items":rows}));
    ui
}

#[test]
fn overflowing_menu_wheel_reveals_a_whole_clickable_last_row() {
    for scale in [1.0, 1.25, 1.5, 2.5] {
        let mut ui = overflowing_menu(scale);
        let mut frame = UiRenderPacket::default();
        ui.emit_context_menu_popover(&mut frame);
        assert!(!frame.nodes.iter().any(|n| n.id == "item35"));
        let [x, y, w, h] = ui.open_context_menu.as_ref().unwrap().levels[0].rect;
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        assert!(ui.handle_wheel(cx, cy, -100.0));
        assert!(ui.handle_wheel(cx, cy, -1.0), "wheel at limit must not zoom the scene");
        let mut frame = UiRenderPacket::default();
        ui.emit_context_menu_popover(&mut frame);
        assert!(!frame.nodes.iter().any(|n| n.id == "item0"));
        let last = frame.nodes.iter().find(|n| n.id == "item35").unwrap();
        let [_, top, _, row_height] = last.hot_rect;
        let clip = frame.sdf_instances.last().unwrap().clip_rect;
        assert!(clip[0] <= x && clip[2] >= x + w - 0.01);
        assert!(clip[1] <= top && clip[3] >= top + row_height - 0.01);
        assert!(top > y && top + row_height <= y + h && top + row_height <= 320.0);
        let hit = ui.hit_test_click(cx, top + row_height * 0.5);
        assert!(hit.blocked_3d_scene);
        assert_eq!(hit.dispatched_command.as_deref(), Some("choose.35"));
        assert!(ui.open_context_menu.is_none());
    }
}

#[test]
fn overflowing_menu_navigation_skips_disabled_and_headings() {
    let mut ui = overflowing_menu(1.25);
    for (key, index) in [("End",35),("Up",32),("Home",0),("ArrowUp",35)] {
        assert!(ui.dispatch_key_with_origin(key, InputOrigin::Human).accepted);
        let level = &ui.open_context_menu.as_ref().unwrap().levels[0];
        assert_eq!(level.hovered_index, Some(index));
        let r = level.item_rects[index];
        assert!(r[1] >= level.rect[1] && r[1] + r[3] <= level.rect[1] + level.rect[3]);
    }
    let receipt = ui.dispatch_key_with_origin("Enter", InputOrigin::Human);
    assert_eq!(receipt.matched_command.as_deref(), Some("choose.35"));
    assert!(ui.open_context_menu.is_none());
}

#[test]
fn menu_only_keys_preserve_selection_until_real_pointer_motion() {
    let mut ui = overflowing_menu(1.25);
    ui.update_hover(45.0, 70.0);
    let key = |ui: &mut UniversalUiRuntime, name: &str| {
        ui.handle_text_input(&format!("__rh_key:Menu.{name}:false:false:false"))
    };
    assert!(key(&mut ui, "End").is_some());
    ui.update_hover(45.0, 70.0);
    assert_eq!(ui.open_context_menu.as_ref().unwrap().levels[0].hovered_index, Some(35));
    assert!(key(&mut ui, "Active").is_some());
    assert!(key(&mut ui, "Delete").is_some());
    assert!(ui.drain_widget_events().is_empty());
    assert_eq!(key(&mut ui, "Return").unwrap().1, "choose.35");
    assert_eq!(ui.drain_widget_events(), ["choose.35"]);
    assert!(key(&mut ui, "Active").is_none());
    assert!(key(&mut ui, "End").is_none());
    assert!(key(&mut ui, "Return").is_none());
    assert!(ui.drain_widget_events().is_empty());
}

#[test]
fn menu_only_keys_follow_submenus_without_dispatching_the_parent() {
    let mut ui = bottom_edge_menu();
    for (key, depth) in [("Down", 1), ("Right", 2), ("Left", 1), ("Enter", 2)] {
        assert!(ui.handle_text_input(&format!("__rh_key:Menu.{key}:0:0:0")).is_some());
        assert_eq!(ui.open_context_menu.as_ref().unwrap().levels.len(), depth);
        assert!(ui.drain_widget_events().is_empty());
    }
    assert!(ui.handle_text_input("__rh_key:Menu.Enter:0:0:0").is_some());
    assert_eq!(ui.drain_widget_events(), ["show.details"]);
}

fn bottom_edge_menu() -> UniversalUiRuntime {
    let mut ui = UniversalUiRuntime::new(800.0, 640.0);
    ui.dpi_scale = 1.0;
    ui.open_context_menu(
        96.0,
        610.0,
        None,
        serde_json::from_str(
            r#"[{"id":"parent","label":"More","submenu":[
            {"id":"leaf","label":"Details","command":"show.details"}
        ]}]"#,
        )
        .unwrap(),
    );
    let popup = ui.open_context_menu.as_ref().unwrap();
    assert_eq!(popup.hit_test_item(96.0, 610.0).unwrap().id, "parent");
    ui
}

#[test]
fn opening_release_does_not_hover_a_clamped_submenu() {
    let mut ui = bottom_edge_menu();
    for x in [96.0, 96.0, 96.125] {
        ui.update_hover(x, 610.0);
        assert_eq!(ui.open_context_menu.as_ref().unwrap().levels.len(), 1);
    }
    ui.update_hover(98.0, 610.0);
    assert_eq!(ui.open_context_menu.as_ref().unwrap().levels.len(), 2);
    ui.update_hover(96.0, 610.0);
    assert_eq!(
        ui.open_context_menu.as_ref().unwrap().levels[0].hovered_index,
        Some(0)
    );
}

#[test]
fn direct_click_opens_the_parent_and_only_the_leaf_dispatches() {
    let mut ui = bottom_edge_menu();
    let hit = ui.hit_test_click(96.0, 610.0);
    assert!(hit.blocked_3d_scene);
    assert_eq!(hit.hit_element_id.as_deref(), Some("parent"));
    assert!(hit.dispatched_command.is_none());
    let [x, y, w, h] = ui.open_context_menu.as_ref().unwrap().levels[1].item_rects[0];
    let leaf = ui.hit_test_click(x + w * 0.5, y + h * 0.5);
    assert!(leaf.blocked_3d_scene);
    assert_eq!(leaf.hit_element_id.as_deref(), Some("leaf"));
    assert_eq!(leaf.dispatched_command.as_deref(), Some("show.details"));
    assert!(ui.open_context_menu.is_none());
}

#[test]
fn a_scrollbar_outside_its_parent_cannot_capture_an_adjacent_button() {
    let mut ui = UniversalUiRuntime::new(400.0, 240.0);
    ui.hot_reload_rhui(r#"
        <Panel style="width:400px; height:240px;">
          <Button id="next" @click="tab.next" style="position:absolute; left:248px; top:144px; width:32px; height:40px;">Next</Button>
        </Panel>"#).unwrap();
    ui.build_frame(0.016);
    let mut frame = UiRenderPacket::default();
    ui.emit_scrollbars_for_node(
        "list",
        [10.0, 10.0, 260.0, 180.0],
        260.0,
        360.0,
        [4.0, 4.0, 188.0, 200.0],
        &Mat4::IDENTITY,
        UiStencilState::default(),
        &mut frame,
    );
    assert_eq!(
        ui.set_pointer_down(264.0, 164.0, true).as_deref(),
        Some("next")
    );
    assert_eq!(
        ui.scroll_offsets.get("list").copied().unwrap_or_default(),
        0.0
    );
    assert_eq!(
        ui.hit_test_click(264.0, 164.0)
            .dispatched_command
            .as_deref(),
        Some("tab.next")
    );
}

#[test]
fn scrollbar_and_thumb_padding_respect_the_visible_track_on_both_axes() {
    let mut ui = UniversalUiRuntime::new(320.0, 200.0);
    let mut frame = UiRenderPacket::default();
    let rect = [0.0, 0.0, 140.0, 100.0];
    ui.emit_scrollbars_for_node(
        "both",
        rect,
        280.0,
        200.0,
        [0.0, 0.0, 134.0, 95.0],
        &Mat4::IDENTITY,
        UiStencilState::default(),
        &mut frame,
    );
    for (vertical, x, y, edge_x, edge_y, end_x, end_y) in [
        (true, 132.0, 20.0, 134.0, 20.0, 132.0, 88.0),
        (false, 40.0, 93.0, 40.0, 95.0, 85.0, 93.0),
    ] {
        let track = ui
            .scrollbar_hits
            .iter()
            .find(|s| s.vertical == vertical)
            .unwrap();
        assert!(track.contains_point(x, y) && track.contains_thumb(x, y));
        assert!(!track.contains_point(edge_x, edge_y) && !track.contains_thumb(edge_x, edge_y));
        assert!(track.contains_point(end_x, end_y) && !track.contains_thumb(end_x, end_y));
    }
    ui.emit_scrollbars_for_node(
        "hidden",
        rect,
        140.0,
        200.0,
        [0.0, 0.0, 130.0, 100.0],
        &Mat4::IDENTITY,
        UiStencilState::default(),
        &mut frame,
    );
    assert!(!ui.scrollbar_hits.iter().any(|s| s.node_id == "hidden"
        && (s.contains_point(129.0, 30.0) || s.contains_thumb(129.0, 30.0))));
}

#[test]
fn nested_popup_is_revealed_on_mount_without_overriding_later_scroll() {
    let mut ui = UniversalUiRuntime::new(320.0, 260.0);
    let panel = |child: &str| {
        format!(
            r#"
        <Panel id="list" style="width:240px; height:120px; overflow:scroll; flex-direction:column;">
          <Panel style="height:60px; flex-shrink:0;"/>
          <Panel style="height:240px; flex-shrink:0; flex-direction:column;">
            <Panel style="height:40px; flex-shrink:0;"/>
            {child}
          </Panel>
        </Panel>"#
        )
    };
    let open =
        panel(r#"<Panel id="popup" reveal-on-mount="true" style="height:80px; flex-shrink:0;"/>"#);
    for _ in 0..2 {
        ui.hot_reload_rhui(&panel("")).unwrap();
        ui.build_frame(0.016);
        ui.hot_reload_rhui(&open).unwrap();
        let frame = ui.build_frame(0.016);
        let popup = frame.nodes.iter().find(|n| n.id == "popup").unwrap().rect;
        let list = frame.nodes.iter().find(|n| n.id == "list").unwrap().rect;
        assert!((popup[3] - 80.0).abs() < 0.01);
        assert!(
            (popup[1] + popup[3] - list[1] - list[3]).abs() < 0.01,
            "{popup:?} vs {list:?}"
        );
        ui.set_scroll("list", 0.0, 0.0);
        let after = ui.build_frame(0.016);
        let top = after.nodes.iter().find(|n| n.id == "popup").unwrap().rect[1];
        assert!((top - list[1] - 100.0).abs() < 0.01);
    }
}

fn show_wire_menu(ui: &mut UniversalUiRuntime, payload: serde_json::Value) -> UiRenderPacket {
    ui.view_model
        .set_string("__rh.context_menu_json", payload.to_string());
    ui.sync_vm_input_channels();
    let mut frame = UiRenderPacket::default();
    ui.emit_context_menu_popover(&mut frame);
    frame
}

#[test]
fn titled_menu_separator_paints_text_without_a_command() {
    let mut ui = UniversalUiRuntime::new(1280.0, 720.0);
    ui.register_dynamic_atlas_icon_rgba("group", 8, 8, &[255; 256])
        .unwrap();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        ui.dpi_scale = scale;
        let frame = show_wire_menu(
            &mut ui,
            serde_json::json!({"x": 24.0 * scale, "items": [
                {"id":"rule","separator":true,"label":""},
                {"id":"section","separator":true,"icon":"group","label":"Mesh settings",
                 "command":"must.not.fire"},
                {"id":"pick","label":"","command":"select"}
            ]}),
        );
        let menu = ui.open_context_menu.as_ref().unwrap();
        let rows = &menu.levels[0].item_rects;
        assert!(rows[1][3] > rows[0][3]);
        let center = |i: usize| (rows[i][0] + rows[i][2] / 2.0, rows[i][1] + rows[i][3] / 2.0);
        for i in [0, 1] {
            let (x, y) = center(i);
            assert!(menu.hit_test_item(x, y).is_none());
        }
        let (x, y) = center(2);
        assert_eq!(menu.hit_test_item(x, y).unwrap().id, "pick");
        assert_eq!(frame.atlas_quads.len(), 1);
        let glyphs = frame.msdf_glyphs.len() + frame.sdf_r8_glyphs.len()
            + frame.coverage_glyphs.len() + frame.vector_glyphs.len();
        assert!(glyphs > 0, "no section text at {scale}x");
        let heading = frame.nodes.iter().find(|n| n.id == "section").unwrap();
        assert_eq!(heading.text.as_deref(), Some("Mesh settings"));
        assert_eq!(heading.tag, "MenuHeading");
        assert!(!heading.pointer_events && heading.on_click.is_none());
        assert!(!frame.nodes.iter().any(|n| n.id == "rule"));
    }
}

#[test]
fn menu_icon_rows_split_physical_spacing_before_centering() {
    let mut ui = UniversalUiRuntime::new(1600.0, 900.0);
    for name in ["marker", "gd_ico_tree_arrow_down"] {
        ui.register_dynamic_atlas_icon_rgba(name, 8, 8, &[255; 256])
            .unwrap();
    }
    for (s, big, small) in [
        (1.0, 4, 6),
        (1.25, 5, 7),
        (1.5, 5, 8),
        (2.0, 7, 11),
        (2.5, 9, 13),
    ] {
        ui.dpi_scale = s;
        let frame = show_wire_menu(
            &mut ui,
            serde_json::json!({"x": 40.0*s,"items":[
                {"label":"Full", "icon":"marker"}, {"label":"Small","icon":"gd_ico_tree_arrow_down"}
            ]}),
        );
        let rows = &ui.open_context_menu.as_ref().unwrap().levels[0].item_rects;
        assert_eq!(frame.atlas_quads.len(), 2);
        for (i, expected) in [big, small].into_iter().enumerate() {
            let top = (frame.atlas_quads[i].rect[1] - rows[i][1]) * s;
            assert!(
                (top - expected as f32).abs() < 0.001,
                "scale {s}, icon {i}, top {top}, expected {expected}"
            );
        }
    }
}

#[test]
fn menu_check_and_radio_share_the_centred_icon_slot() {
    let mut ui = UniversalUiRuntime::new(1600.0, 900.0);
    for s in [1.0, 1.25, 1.5, 2.0, 2.5] {
        ui.dpi_scale = s;
        let frame = show_wire_menu(
            &mut ui,
            serde_json::json!({"x": 40.0*s,"items":[
                {"label":"Check","checkable":true},{"label":"Radio","checkable":true,"radio":true}
            ]}),
        );
        let rows = &ui.open_context_menu.as_ref().unwrap().levels[0].item_rects;
        let boxes: Vec<_> = frame
            .sdf_instances
            .iter()
            .filter(|q| q.rect[2] == q.rect[3])
            .collect();
        assert_eq!(boxes.len(), 2);
        let m = crate::editor_widgets::ContextMenuMetrics::for_dpi(s);
        for (q, r) in boxes.iter().zip(rows) {
            let [x, y, w, _] = q.rect;
            let inset = ((16.0 * s).round() - (14.0 * s).round()) * 0.5;
            let left = ((r[0] + m.margin_x) * s).round() + inset;
            let top = (r[1] * s).round()
                + (((r[3] * s).round() - (16.0 * s).round()) * 0.5).floor()
                + inset;
            assert!(
                (w * s - (14.0 * s).round()).abs() < 0.001
                    && (x * s - left).abs() < 0.001
                    && (y * s - top).abs() < 0.001,
                "scale {s}, rect {:?}, expected physical origin {left}, {top}",
                q.rect
            );
        }
    }
}

#[test]
fn submenu_width_matches_measured_layout_for_pointer_and_keyboard() {
    let mut ui = UniversalUiRuntime::new(1320.0, 840.0);
    for scale in [1.0, 1.25, 1.5, 2.0, 2.5] {
        ui.dpi_scale = scale;
        for label in ["WWWWWWWWWWWWWWWWWW", "iiiiiiiiiiiiiiiiiiiiiiii", "选择要打开的资源文件夹"] {
            let mut layouts = Vec::new();
            for mode in ["preopen", "hover", "keyboard"] {
                let open = if mode == "preopen" { vec!["group"] } else { vec![] };
                show_wire_menu(
                    &mut ui,
                    serde_json::json!({"x":1120,"y":180,"openSubmenuPath":open,"items":[
                        {"id":"group","label":"More","submenu":[
                            {"id":"actual","label":label,"shortcut":"Ctrl+Shift+I","command":"action"}
                        ]}
                    ]}),
                );
                if mode == "hover" {
                    let [x, y, w, h] = ui.open_context_menu.as_ref().unwrap().levels[0].item_rects[0];
                    ui.update_hover(x + w * 0.5, y + h * 0.5);
                } else if mode == "keyboard" {
                    for key in ["Down", "Right"] {
                        assert!(ui.handle_text_input(&format!("__rh_key:Menu.{key}:0:0:0")).is_some());
                    }
                }
                let menu = ui.open_context_menu.as_ref().unwrap();
                assert_eq!(menu.levels.len(), 2);
                let child = &menu.levels[1];
                assert!(child.rect[0] < menu.levels[0].rect[0], "must flip at right edge");
                let [x, y, w, h] = child.item_rects[0];
                assert_eq!(menu.hit_test_item(x + w * 0.5, y + h * 0.5).unwrap().id, "actual");
                layouts.push((child.rect, child.item_rects.clone()));
            }
            assert_eq!(layouts[0], layouts[1], "pointer at {scale}: {label}");
            assert_eq!(layouts[0], layouts[2], "keyboard at {scale}: {label}");
        }
    }
}

#[test]
fn compact_menu_fits_its_content_without_a_fixed_minimum() {
    let mut ui = UniversalUiRuntime::new(900.0, 600.0);
    for scale in [1.0, 1.25, 1.5, 2.0, 2.5] {
        ui.dpi_scale = scale;
        show_wire_menu(
            &mut ui,
            serde_json::json!({"x":50,"y":50,"items":[
                {"id":"ok","label":"OK","command":"select"}
            ]}),
        );
        let menu = ui.open_context_menu.as_ref().unwrap();
        let [x, y, w, h] = menu.levels[0].item_rects[0];
        assert!(w > 40.0 && w < 150.0, "short label measured {w} dp at {scale}");
        assert_eq!(menu.hit_test_item(x + w - 1.0, y + h * 0.5).unwrap().id, "ok");
        assert!(menu.hit_test_item(x + w + 1.0, y + h * 0.5).is_none());
    }
}

#[test]
fn submenu_indentation_moves_only_content_and_is_scoped_to_each_row() {
    let mut ui = UniversalUiRuntime::new(1600.0, 900.0);
    ui.register_dynamic_atlas_icon_rgba("marker", 8, 8, &[255; 256])
        .unwrap();
    for s in [1.0, 1.25, 1.5, 2.0, 2.5] {
        ui.dpi_scale = s;
        for preopen in [false, true] {
            let mut widths = Vec::new();
            for depth in [0, 2, 0] {
                let leaf = serde_json::json!({"id":"same","icon":"marker","label":"A deliberately wide menu entry for measuring content","command":"select"});
                let mut nested = leaf.clone();
                nested["indent"] = depth.into();
                let path = if preopen { vec!["group"] } else { vec![] };
                show_wire_menu(
                    &mut ui,
                    serde_json::json!({"x":20,"y":20,"openSubmenuPath":path,"items":[
                        {"id":"group","label":"Group","submenu":[leaf,nested]}
                    ]}),
                );
                if !preopen {
                    let row = ui.open_context_menu.as_ref().unwrap().levels[0].item_rects[0];
                    ui.update_hover(row[0] + 20.0, row[1] + row[3] * 0.5);
                }
                let mut frame = UiRenderPacket::default();
                ui.emit_context_menu_popover(&mut frame);
                let sub = &ui.open_context_menu.as_ref().unwrap().levels[1];
                widths.push((sub.rect[2] * s).round() as i32);
                let icons: Vec<_> = frame
                    .atlas_quads
                    .iter()
                    .filter(|q| (q.rect[0] - sub.rect[0]) > 0.0)
                    .collect();
                assert_eq!(icons.len(), 2);
                assert_eq!(
                    ((icons[1].rect[0] - icons[0].rect[0]) * s).round() as i32,
                    depth * 10
                );
                let [x, y, _, h] = sub.item_rects[1];
                assert_eq!(
                    ui.hit_test_click(x + 1.0, y + h * 0.5)
                        .dispatched_command
                        .as_deref(),
                    Some("select")
                );
            }
            assert_eq!(widths[1] - widths[0], 20);
            assert_eq!(widths[2], widths[0]);
        }
    }
}

#[test]
fn submenu_hover_forgets_the_child_action_when_pointer_returns_to_parent() {
    let mut ui = UniversalUiRuntime::new(900.0, 600.0);
    show_wire_menu(
        &mut ui,
        serde_json::json!({"x":50,"y":50,"items":[
            {"id":"more","label":"More","submenu":[
                {"id":"remove","label":"Remove","command":"delete"}
            ]},
            {"id":"next","label":"Next","submenu":[
                {"id":"edit","label":"Edit","command":"edit"}
            ]}
        ]}),
    );
    let hover = |ui: &mut UniversalUiRuntime, depth: usize, index: usize| {
        let [x, y, w, h] = ui.open_context_menu.as_ref().unwrap().levels[depth].item_rects[index];
        ui.update_hover(x + w * 0.5, y + h * 0.5);
    };
    hover(&mut ui, 0, 0);
    hover(&mut ui, 1, 0);
    assert_eq!(ui.open_context_menu.as_ref().unwrap().levels[1].hovered_index, Some(0));
    hover(&mut ui, 0, 0);
    assert_eq!(ui.open_context_menu.as_ref().unwrap().levels[1].hovered_index, None);
    ui.handle_text_input("__rh_key:Menu.Enter:0:0:0");
    assert!(ui.open_context_menu.is_some());
    hover(&mut ui, 0, 1);
    let menu = ui.open_context_menu.as_ref().unwrap();
    assert_eq!(menu.levels[1].items[0].id, "edit");
}
