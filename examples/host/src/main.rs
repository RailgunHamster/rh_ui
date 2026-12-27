//! Host side only. No dependency on the UI or font implementations.
#[cfg(target_family = "wasm")]
fn main() {}

#[cfg(not(target_family = "wasm"))]
fn main() -> Result<(), String> {
    use rh_cordis::{BytesService, Runtime, State, VersionReq};
    use rh_cordis_native::NativePlugin;
    use rh_ui_frame::DecodedFrame;
    use serde_json::{Value, json};
    use std::{path::PathBuf, sync::Arc};

    let path = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("supply a trusted rh_ui_cordis library"),
    );
    let mut runtime = Runtime::new([]);
    // SAFETY: the operator supplies the path of the trusted DLL built by this workspace.
    let plugin = unsafe { NativePlugin::load(&path) }?;
    assert_eq!(runtime.mount(Arc::new(plugin))?, State::Active);
    let channel = runtime.client().bind("ui.screen.v1", VersionReq::STAR);
    let send = |msg: Value| {
        channel.with::<BytesService, _>(|s| s.call(&serde_json::to_vec(&msg).unwrap()))
    };
    let request = |msg: Value| -> Result<Value, String> {
        let reply = send(msg)?;
        let reply: Value = serde_json::from_slice(&reply).map_err(|e| e.to_string())?;
        if let Some(e) = reply.get("error") {
            return Err(e.to_string());
        }
        Ok(reply)
    };
    for view in [1, 2] {
        request(json!({"op":"create","view":view,"width":420,"height":200}))?;
        request(json!({"op":"vm","view":view,"values":{"Vm.Title":"中金黄金 600489"}}))?;
        request(json!({"op":"load","view":view,
            "rhui":format!(r#"<Panel class="page"><Button id="go" class="button" @click="open.{view}"><Text>{{{{Vm.Title}}}}</Text></Button></Panel>"#),
            "rhss":".page { width:100%; height:100%; background:#fafafa; } .button { width:220px; height:72px; background:#317f69; }"
        }))?;
    }
    assert!(request(json!({"op":"create","view":1,"width":9,"height":9})).is_err());
    let mut decoder = DecodedFrame::default();
    let mut prev = 0;
    for i in 0..2 {
        let packet = send(json!({"op":"frame","view":1,"dt":0.016,"atlas":decoder.atlas()}))?;
        if !packet.starts_with(b"RHF1") {
            return Err(String::from_utf8_lossy(&packet).into_owned());
        }
        let frame = decoder.decode(&packet)?;
        assert!(!frame.panels.is_empty() && !frame.glyphs.is_empty());
        if i == 1 {
            assert!(packet.len() < prev, "expected atlas delta");
        }
        println!(
            "frame {i}: {} draws, {} bytes",
            frame.commands.len(),
            packet.len()
        );
        prev = packet.len();
    }
    for view in [1, 2] {
        let click = request(json!({"op":"click","view":view,"x":30,"y":30}))?;
        assert_eq!(click["dispatched_command"], format!("open.{view}"));
        assert_eq!(request(json!({"op":"close","view":view}))?, true);
        assert!(request(json!({"op":"click","view":view,"x":30,"y":30})).is_err());
    }
    runtime.unmount("rh.ui")?;
    assert!(send(json!({"op":"close","view":1})).is_err());
    println!("Cordis v2: successfully loaded and unloaded two independent views.");
    Ok(())
}
