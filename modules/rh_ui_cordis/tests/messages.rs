use rh_ui_cordis::Screens;
use serde_json::{Value, json};
fn send(ui: &mut Screens, request: Value) -> Value {
    let bytes = ui.request(&serde_json::to_vec(&request).unwrap()).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}
#[test]
fn ime_draft_and_commit_are_separate_across_the_service_boundary() {
    let mut screens = Screens::default();
    send(
        &mut screens,
        json!({"op":"create","view":1,"width":640,"height":200}),
    );
    send(
        &mut screens,
        json!({"op":"load","view":1,
        "rhui":r#"<Panel id="root"><RichTextEditor id="edit" :value="Vm.Search" /></Panel>"#,
        "rhss":"#root {width:100%;height:100%;} #edit {width:320px;height:100px;}"}),
    );
    send(&mut screens, json!({"op":"focus","view":1,"id":"edit"}));
    let area = send(
        &mut screens,
        json!({"op":"compose","view":1,"text":"zhong","cursor":5,"selection":0}),
    );
    assert!(area["w"].as_f64().unwrap() > 0.);
    let committed = send(
        &mut screens,
        json!({"op":"commit","view":1,"text":"中金黄金"}),
    );
    assert_eq!(committed, json!(["Vm.Search", "中金黄金"]));
}

#[test]
fn rejects_invalid_messages_and_unavailable_windows() {
    let mut s = Screens::default();
    for input in [
        b"FONT".as_slice(),
        br#"{"op":"frame","view":9}"#,
        br#"{"op":"create","view":9,"width":0,"height":200}"#,
        br#"{"op":"create","view":9,"width":30,"height":20,"unknown":true}"#,
    ] {
        assert!(s.request(input).is_err());
    }
}
