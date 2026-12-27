use super::*;
use crate::{UiComponentRegistry, UniversalUiRuntime, parse_rhui_document};
use serde_json::json;

fn expand(src: &str) -> Result<UiTemplateNode, String> {
    let (defs, root) = parse_rhui_document(src)?;
    let mut components = UiComponentRegistry::default();
    for def in defs {
        components.register_def(def);
    }
    components.expand_tree(&root.unwrap())
}

const CARD: &str = r#"<Component name="Card"><Template><Panel id="base">
   <Text id="renamed" uid="stable" text="Initial" style="color: red"/>
   <Slot name="title"><Text id="fallback" text="Default"/></Slot>
   <Slot name="foot"/>
   <Panel id="rule"/>
</Panel></Template></Component>"#;

#[test]
fn instances_target_stable_ids_and_keep_unmodified_siblings() {
    let tree = expand(&format!(
        r#"{CARD}<Panel>
        <Card id="a">
          <Button id="act" slot="foot" on-click="go"/>
          <Text id="label" slot="title" text="Hello"/>
          <InstanceOverride target="stable" style="opacity: 0.45" text="Only A"/>
          <InstanceInsert target="base" before="rule"><Panel id="badge"/></InstanceInsert>
          <InstanceRemove target="rule"/>
        </Card>
        <Card id="b"/>
    </Panel>"#
    ))
    .unwrap();
    let a = &tree.children[0].children;
    let b = &tree.children[1].children;
    assert_eq!(
        a.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        ["a__renamed", "label", "act", "a__badge"]
    );
    assert_eq!(
        a[0].inline_style.as_deref(),
        Some("color: red;opacity: 0.45")
    );
    assert_eq!(a[0].text.as_deref(), Some("Only A"));
    assert_eq!(a[2].on_click.as_deref(), Some("go"));
    assert_eq!(b[0].text.as_deref(), Some("Initial"));
    assert_eq!(b[1].id, "b__fallback");
    assert_eq!(b[2].id, "b__rule");
}

#[test]
fn missing_or_ambiguous_targets_and_unknown_slots_fail_loudly() {
    for op in [
        r#"<InstanceOverride target="old"/>"#,
        r#"<Panel slot="old"/>"#,
        r#"<InstanceInsert target="base" before="old"><Text/></InstanceInsert>"#,
    ] {
        let message = expand(&format!(r#"{CARD}<Card id="active">{op}</Card>"#)).unwrap_err();
        assert!(
            message.contains("active") && message.contains("old"),
            "{message}"
        );
    }
    assert!(
        expand(&format!(
            r#"{}<Card><InstanceRemove target="stable"/></Card>"#,
            CARD.replace("id=\"rule\"", "id=\"rule\" uid=\"stable\"")
        ))
        .is_err()
    );
}

#[test]
fn malformed_update_preserves_prior_components() {
    let mut ui = UniversalUiRuntime::new(200., 200.);
    ui.hot_reload_rhui(&format!(r#"{CARD}<Card id="c"/>"#))
        .unwrap();
    let bad = format!(
        r#"{}<Card id="c"><InstanceRemove target="gone"/></Card>"#,
        CARD.replace("Initial", "Wrong")
    );
    assert!(ui.hot_reload_rhui(&bad).is_err());
    assert_eq!(
        ui.components.components["Card"].template.children[0]
            .text
            .as_deref(),
        Some("Initial")
    );
}

#[test]
fn aliases_rebind_without_rounding_large_integers_or_interpolating_user_text() {
    let root = expand(r#"<Text id="name" text="{{Vm.Old}} {{Vm.Value}}"/>"#).unwrap();
    let contract:ViewContract=serde_json::from_value(json!({
        "type_id":"test", "version":1,
        "fields":[{"id":40,"name":"Vm.New","aliases":["Vm.Old"],"kind":"text"},{"id":90,"name":"Vm.Value","kind":"int64"}]
    })).unwrap();
    let mut snapshot: ViewSnapshot = serde_json::from_value(json!({
        "type_id":"test","version":1,"values":{"40":"{{Vm.Old}}","90":9223372036854775807i64}
    }))
    .unwrap();
    let bind = contract.compile(&root).unwrap();
    let mut vm = UiViewModel::default();
    bind.apply(&snapshot, &mut vm).unwrap();
    assert_eq!(
        vm.interpolate_text(root.text.as_ref().unwrap()),
        "{{Vm.Old}} 9223372036854775807"
    );
    vm.take_dirty_keys();
    bind.apply(&snapshot, &mut vm).unwrap();
    assert!(vm.take_dirty_keys().is_empty());
    snapshot.values.insert(40, json!("Incorrect"));
    snapshot.values.insert(90, json!(false));
    assert!(bind.apply(&snapshot, &mut vm).is_err());
    assert_eq!(vm.strings["Vm.Old"], "{{Vm.Old}}");
    assert!(vm.take_dirty_keys().is_empty());
    snapshot.version += 1;
    assert!(bind.apply(&snapshot, &mut vm).is_err());
    assert!(
        contract
            .compile(&expand(r#"<Text text="{{Vm.Deleted}}"/>"#).unwrap())
            .is_err()
    );
}

#[test]
fn unnamed_slot_and_nested_children_still_work() {
    let tree = expand(
        r#"<Component name="Wrapper"><Template><Panel><Slot/></Panel></Template></Component>
    <Component name="Chip"><Template><Button text="{label}"/></Template></Component>
    <Wrapper id="a"><Chip id="b" label="Click"/></Wrapper>"#,
    )
    .unwrap();
    assert_eq!(tree.children[0].id, "b");
    assert_eq!(tree.children[0].text.as_deref(), Some("Click"));
}

#[test]
fn reactive_pixel_bounds_can_move_and_resize_without_a_template_reload() {
    let mut ui = UniversalUiRuntime::new(800., 600.);
    ui.set_template(
        expand(
            r#"<Panel id="root" style="width:100%;height:100%;">
        <Image id="canvas" style="position:absolute;" :left-px="Vm.X" :top-px="Vm.Y"
         :width-px="Vm.W" :height-px="Vm.H"/></Panel>"#,
        )
        .unwrap(),
    );
    for rect in [[4., 8., 720., 405.], [-75., -30., 880., 495.]] {
        for (name, value) in ["Vm.X", "Vm.Y", "Vm.W", "Vm.H"].into_iter().zip(rect) {
            ui.view_model.set_float(name, value);
        }
        let packet = ui.build_frame(0.);
        assert_eq!(
            packet.nodes.iter().find(|n| n.id == "canvas").unwrap().rect,
            rect
        );
    }
}

#[test]
fn offscreen_zoom_tracks_sub_percent_changes_without_resizing_the_design() {
    let mut ui = UniversalUiRuntime::new(1200., 768.);
    ui.set_template(expand(r#"<Panel id="root" style="width: 100%; height: 100%;"/>"#).unwrap());
    ui.set_dpi_scale(0.995);
    assert_eq!(ui.dpi_scale, 1.);
    ui.set_exact_dpi_scale(0.995);
    let packet = ui.build_frame(0.);
    assert_eq!(packet.dpi_scale, 0.995);
    assert_eq!(ui.logical_viewport(), (1200., 768.));
    ui.set_exact_dpi_scale(1.);
    assert_eq!(ui.build_frame(0.).dpi_scale, 1.);
}
