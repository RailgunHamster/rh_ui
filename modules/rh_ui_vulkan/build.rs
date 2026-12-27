use naga::{
    back::spv,
    valid::{Capabilities, ValidationFlags, Validator},
};
use std::{env, fs, path::PathBuf};

fn main() {
    if env::var("CARGO_CFG_TARGET_FAMILY").unwrap() == "wasm" {
        return;
    }
    let shader = naga::front::wgsl::parse_str(rh_ui_frame::WGSL).expect("UI shader");
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&shader)
        .expect("UI validation");
    let dest = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("shaders.rs");
    let mut output = String::new();
    for entry in &shader.entry_points {
        let pipeline = spv::PipelineOptions {
            shader_stage: entry.stage,
            entry_point: entry.name.clone(),
        };
        let words = spv::write_vec(&shader, &info, &Default::default(), Some(&pipeline))
            .expect("UI SPIR-V");
        output.push_str(&format!(
            "const {}: &[u32] = &{:?};\n",
            entry.name.to_ascii_uppercase(),
            words
        ));
    }
    fs::write(dest, output).unwrap();
}
