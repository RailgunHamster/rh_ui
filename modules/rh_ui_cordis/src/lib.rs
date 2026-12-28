//! One service instance can host several isolated windows. No windowing or device API required.
use rh_ui::{InputOrigin, UniversalUiRuntime as Ui, display::ImeCompositionEvent};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[cfg(not(target_family = "wasm"))]
mod native;

pub const SERVICE: &str = "ui.screen.v1";
pub const MAX_INPUT: usize = 32 * 1024 * 1024;

#[derive(Deserialize)]
struct Request {
    view: u32,
    #[serde(flatten)]
    action: Action,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Create {
        width: f32,
        height: f32,
    },
    Close,
    Inspect,
    Accessibility,
    Assist {
        node: String,
        action: rh_ui::AccessibilityAction,
    },
    Resize {
        width: f32,
        height: f32,
        dpi: f32,
    },
    Load {
        rhui: String,
        #[serde(default)]
        rhss: String,
    },
    Vm {
        values: BTreeMap<String, Value>,
    },
    Click {
        x: f32,
        y: f32,
    },
    Hover {
        x: f32,
        y: f32,
    },
    Pointer {
        x: f32,
        y: f32,
        down: bool,
    },
    Scroll {
        id: String,
        offset: f32,
    },
    Wheel {
        x: f32,
        y: f32,
        delta: f32,
    },
    Key {
        combo: String,
    },
    Focus {
        id: Option<String>,
    },
    Compose {
        text: String,
        cursor: usize,
        selection: usize,
    },
    Commit {
        text: String,
    },
    Frame {
        #[serde(default)]
        dt: f32,
        atlas: Option<(u64, usize)>,
    },
}

#[derive(Default)]
#[cfg_attr(target_family = "wasm", wasm_bindgen::prelude::wasm_bindgen)]
pub struct Screens {
    views: BTreeMap<u32, Box<Ui>>,
}

fn number(n: f32) -> Result<f32, String> {
    if n.is_finite() {
        Ok(n)
    } else {
        Err("non-finite input".into())
    }
}

fn viewport(w: f32, h: f32) -> Result<(), String> {
    if w > 0. && h > 0. && w <= 65536. && h <= 65536. {
        Ok(())
    } else {
        Err("invalid viewport".into())
    }
}

impl Screens {
    fn view(&mut self, id: u32) -> Result<&mut Ui, String> {
        self.views
            .get_mut(&id)
            .map(Box::as_mut)
            .ok_or_else(|| "unknown view".into())
    }

    /// JSON messages return JSON except for frame (RHF1). A FONT prefix allows
    /// browsers and headless hosts to supply a font without a filesystem.
    pub fn request(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        if bytes.len() > MAX_INPUT {
            return Err("input too large".into());
        }
        if bytes.starts_with(b"FONT") {
            if bytes.len() < 13 {
                return Err("truncated font message".into());
            }
            let id = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
            let index = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
            let ui = self.view(id)?;
            let name = format!("Embedded-{}", ui.atlas.engine.font_names().len());
            ui.add_font_bytes(name, bytes[12..].to_vec(), index)?;
            return Ok(b"true".to_vec());
        }
        let Request { view, action } = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        use Action::*;
        match action {
            Create { width, height } => {
                viewport(width, height)?;
                if self.views.contains_key(&view) {
                    return Err("duplicate view".into());
                }
                let mut ui = Box::new(Ui::new(width, height));
                ui.set_prefer_gpu_vector(true);
                self.views.insert(view, ui);
                return Ok(b"true".to_vec());
            }
            Close => {
                return Ok(if self.views.remove(&view).is_some() {
                    b"true".to_vec()
                } else {
                    b"false".to_vec()
                });
            }
            _ => {}
        }
        let ui = self.view(view)?;
        let output = match action {
            Resize { width, height, dpi } => {
                viewport(width, height)?;
                if !(0.1..=16.).contains(&dpi) {
                    return Err("invalid dpi".into());
                }
                ui.set_exact_dpi_scale(dpi);
                ui.set_viewport(width, height);
                json!(true)
            }
            Load { rhui, rhss } => {
                ui.hot_reload_rhui(&rhui)?;
                ui.hot_reload_rhss(&rhss);
                json!(ui.template_generation())
            }
            Vm { values } => {
                for value in values.values() {
                    match value {
                        Value::Bool(_) | Value::String(_) => {}
                        Value::Number(n) if n.as_f64().is_some_and(|v| (v as f32).is_finite()) => {}
                        Value::Array(a) if a.iter().all(Value::is_string) => {}
                        _ => {
                            return Err(
                                "expected boolean, string, finite float, or list of strings".into(),
                            );
                        }
                    }
                }
                for (key, value) in values {
                    match value {
                        Value::Bool(v) => ui.view_model.set_bool(key, v),
                        Value::String(v) => ui.view_model.set_string(key, v),
                        Value::Number(v) => {
                            ui.view_model.set_float(key, v.as_f64().unwrap() as f32)
                        }
                        Value::Array(v) => ui.view_model.set_list(
                            key,
                            v.into_iter()
                                .map(|s| s.as_str().unwrap().to_owned())
                                .collect(),
                        ),
                        _ => unreachable!(),
                    }
                }
                ui.build_frame(0.);
                json!(true)
            }
            Click { x, y } => json!(ui.hit_test_click(number(x)?, number(y)?)),
            Hover { x, y } => json!(ui.update_hover(number(x)?, number(y)?)),
            Pointer { x, y, down } => json!(ui.set_pointer_down(number(x)?, number(y)?, down)),
            Scroll { id, offset } => {
                ui.set_scroll(&id, number(offset)?, 0.);
                json!(true)
            }
            Wheel { x, y, delta } => json!(ui.handle_wheel(number(x)?, number(y)?, number(delta)?)),
            Focus { id } => {
                ui.focus_widget(id.as_deref());
                json!(ui.ime_text_input_area())
            }
            Inspect => {
                let snapshot = ui.export_accessibility_tree();
                let issues = snapshot
                    .audit()
                    .into_iter()
                    .map(|issue| json!({"node":issue.node_id.to_string(),"code":issue.code}))
                    .collect::<Vec<_>>();
                json!({"memory":ui.atlas.engine.memory_stats(),"issues":issues,
                    "generation":ui.atlas.engine.font_revision().to_string(),"protocol":"RHF1"})
            }
            Accessibility => {
                let tree = ui.export_accessibility_tree();
                // JS numbers cannot round-trip all stable 64-bit identifiers.
                let nodes = tree
                    .nodes
                    .iter()
                    .map(|n| {
                        json!({
                            "node":n.node_id.to_string(),"parent":n.parent_id.map(|p|p.to_string()),
                            "role":n.role,"name":n.name,"bounds":n.bounds_px,"checked":n.checked,
                            "disabled":n.disabled,"focused":n.focused,"focusable":n.focusable,
                            "expanded":n.expanded,"selected":n.selected,"actions":n.actions
                        })
                    })
                    .collect::<Vec<_>>();
                json!({"revision":tree.tree_revision.to_string(),"nodes":nodes})
            }
            Assist { node, action } => {
                let node = node
                    .parse::<u64>()
                    .map_err(|_| "expected decimal node id")?;
                let result = ui.perform_accessibility_action(node, action)?;
                json!({"handled":result.handled,"node":result.node_id.to_string(),
                    "focused":result.focused_node_id.map(|id|id.to_string())})
            }
            Key { combo } => json!(ui.dispatch_key_with_origin(&combo, InputOrigin::Human)),
            Compose {
                text,
                cursor,
                selection,
            } => {
                json!(ui.handle_ime_composition(ImeCompositionEvent::new(text, cursor, selection)))
            }
            Commit { text } => json!(ui.commit_ime_text(&text)),
            Frame { dt, atlas } => {
                if !(0.0..=60.).contains(&dt) {
                    return Err("invalid frame delta".into());
                }
                ui.build_frame(dt);
                let mut draws = vec![];
                return rh_ui::screen::screen_frame(ui, &mut draws)?.encode(atlas);
            }
            Create { .. } | Close => unreachable!(),
        };
        serde_json::to_vec(&output).map_err(|e| e.to_string())
    }
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen]
impl Screens {
    #[wasm_bindgen::prelude::wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }
    pub fn call(&mut self, input: &[u8]) -> Result<Vec<u8>, String> {
        self.request(input)
    }
}
