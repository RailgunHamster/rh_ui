//! A screen marker centers an ordinary RHUI subtree on an instance-local position in the
//! current view. Its children retain their logical pixel sizes, styles and command bindings.
//!
//! ```xml
//! <Panel display-space="screen-marker" anchor-entity="007c1fa6-2630-4278-b2b7-34e18aeff6eb"
//!        anchor-offset="0,0.7,0" anchor-generation="0" compose-stage="post-tonemap">
//!   <Button class="switch" @click="power.toggle">Power</Button>
//! </Panel>
//! ```
//!
//! In a managed game, give the submitted draw a nonzero `PickId` and associate it with
//! the entity and generation via `frame.BindDrawInstance` during each render extraction.
//! The native scene loader obtains these from `EntityId` and optional `Generation`.
//! Missing or ambiguous models hide the subtree by default. `anchor-fallback="layout"`
//! restores normal HUD layout when these inputs are unavailable.

use crate::{
    PersistentEntityId,
    math::{Mat4, Vec4},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Borrowed inputs for the view being laid out. Implementations resolve the model
/// used by this submission, including instance rotation and scale.
pub trait UiViewInputs {
    fn color_extent(&self, _semantic: &str) -> Option<(u32, u32)> {
        None
    }
    fn instance_model(
        &self,
        entity: PersistentEntityId,
        generation: u32,
    ) -> Result<Mat4, &'static str>;
    /// Sidecar rows and scene draws visited by this frame's lazy instance index.
    fn indexed_instance_inputs(&self) -> (usize, usize) {
        (0, 0)
    }
    fn view_projection(&self, aspect: f32) -> Mat4;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiScreenMarker {
    pub entity: PersistentEntityId,
    pub generation: u32,
    pub local_offset: [f32; 3],
    pub fallback_to_layout: bool,
}

impl UiScreenMarker {
    pub(crate) fn parse(
        attrs: &HashMap<String, String>,
        node_id: &str,
    ) -> Result<Option<Self>, String> {
        let attr = |key: &str| attrs.get(key).map(String::as_str);
        match attr("display-space") {
            Some("screen-marker") => {}
            None | Some("screen") => return Ok(None),
            Some(value) => return Err(format!("{node_id}: unknown display-space '{value}'")),
        }
        if let Some(stage) = attr("compose-stage")
            && stage != "post-tonemap"
        {
            return Err(format!(
                "{node_id}: screen-marker does not support compose-stage '{stage}'"
            ));
        }
        let entity = attr("anchor-entity")
            .and_then(|s| PersistentEntityId::parse(s).ok())
            .filter(|id| !id.is_nil())
            .ok_or_else(|| format!("{node_id}: anchor-entity requires a persistent entity UUID"))?;
        let generation = attr("anchor-generation")
            .unwrap_or("0")
            .parse()
            .map_err(|_| format!("{node_id}: anchor-generation requires a u32"))?;
        let mut local_offset = [0.0; 3];
        if let Some(value) = attr("anchor-offset") {
            let invalid = || {
                format!("{node_id}: anchor-offset requires three finite model-space coordinates")
            };
            let mut components = value.split(',');
            for coord in &mut local_offset {
                *coord = components
                    .next()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .filter(|n| n.is_finite())
                    .ok_or_else(invalid)?;
            }
            if components.next().is_some() {
                return Err(invalid());
            }
        }
        let fallback_to_layout = match attr("anchor-fallback") {
            None | Some("hide") => false,
            Some("layout") => true,
            Some(value) => return Err(format!("{node_id}: unknown anchor-fallback '{value}'")),
        };
        Ok(Some(Self {
            entity,
            generation,
            local_offset,
            fallback_to_layout,
        }))
    }

    pub(crate) fn project(
        &self,
        inputs: Option<&dyn UiViewInputs>,
        size: [f32; 2],
    ) -> Result<Option<[f32; 2]>, &'static str> {
        let inputs = inputs.ok_or("view-inputs-unavailable")?;
        let model = inputs.instance_model(self.entity, self.generation)?;
        let [x, y, z] = self.local_offset;
        let world = model.transform_vec4(Vec4::new(x, y, z, 1.0));
        project_world(inputs, size, world)
    }
}

pub(crate) fn project_world(
    inputs: &dyn UiViewInputs,
    size: [f32; 2],
    world: Vec4,
) -> Result<Option<[f32; 2]>, &'static str> {
    let clip = inputs
        .view_projection(size[0] / size[1].max(1.0))
        .transform_vec4(world);
    if ![clip.x, clip.y, clip.z, clip.w]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err("non-finite-instance-or-view");
    }
    // The renderer uses Vulkan clip depth [0,w] and a Y-flipped projection.
    if clip.w <= 0.0 || clip.z < 0.0 || clip.z > clip.w {
        return Ok(None);
    }
    Ok(Some([
        (clip.x / clip.w + 1.0) * 0.5 * size[0],
        (clip.y / clip.w + 1.0) * 0.5 * size[1],
    ]))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiInputDiagnostic {
    pub node: String,
    pub entity: PersistentEntityId,
    pub generation: u32,
    pub view: String,
    pub input: String,
    pub reason: String,
    pub fallback: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UniversalUiRuntime;
    use std::cell::Cell;

    struct View {
        reads: Cell<u32>,
    }
    impl UiViewInputs for View {
        fn instance_model(&self, _: PersistentEntityId, _: u32) -> Result<Mat4, &'static str> {
            self.reads.set(self.reads.get() + 1);
            Ok(Mat4::IDENTITY)
        }
        fn view_projection(&self, _: f32) -> Mat4 {
            Mat4::IDENTITY
        }
    }

    #[test]
    fn marker_reads_only_while_visible_and_clears_old_hit_on_view_loss() {
        let view = View {
            reads: Cell::new(0),
        };
        let mut ui = UniversalUiRuntime::new(200.0, 100.0);
        let markup = r#"<Button id="target" if="Vm.Active" display-space="screen-marker"
            anchor-entity="007c1fa6-2630-4278-b2b7-34e18aeff6eb"
            style="width:60px;height:20px" @click="activate"/>"#;
        ui.hot_reload_rhui(markup).unwrap();
        ui.build_frame_with_view(0.0, Some(&view));
        assert_eq!(view.reads.get(), 0);
        ui.view_model.set_bool("Vm.Active", true);
        ui.build_frame_with_view(0.0, Some(&view));
        assert_eq!(view.reads.get(), 1);
        assert_eq!(
            ui.hit_test_click(100.0, 50.0).dispatched_command.as_deref(),
            Some("activate")
        );
        let packet = ui.build_frame_with_view(0.0, None);
        assert!(packet.nodes.is_empty());
        assert_eq!(
            packet.input_diagnostics[0].reason,
            "view-inputs-unavailable"
        );
        assert!(ui.hit_test_click(100.0, 50.0).hit_element_id.is_none());
    }
}
