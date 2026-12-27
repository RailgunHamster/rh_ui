//! Project code returns geometry and paint data. No host callbacks during traversal.
use super::*;
use crate::design_contract::Bindings;
use std::sync::Arc;

pub(super) fn measure_text(
    atlas_ref: &MsdfGlyphAtlas,
    layout_dpi_scale: f32,
) -> impl FnMut(
    tf::Size<Option<f32>>,
    tf::Size<tf::AvailableSpace>,
    tf::NodeId,
    Option<&mut LayoutNodeContext>,
    &tf::Style,
) -> tf::Size<f32>
+ '_ {
    move |known_dimensions, available_space, _node_id, node_context, _style| {
        let Some(ctx) = node_context else {
            return tf::Size::ZERO;
        };
        let Some(ref text) = ctx.text else {
            return tf::Size {
                width: known_dimensions.width.unwrap_or(0.0),
                height: known_dimensions.height.unwrap_or(0.0),
            };
        };
        let ind_reserve = if ctx.tag.eq_ignore_ascii_case("toggle") {
            42.0
        } else if ctx.tag.eq_ignore_ascii_case("checkbox") {
            22.0
        } else {
            0.0
        };
        let (mw, mh) = if ctx.style.writing_mode == crate::style::WritingMode::VerticalRl {
            let max_h = if ctx.style.white_space_nowrap {
                None
            } else {
                known_dimensions.height.or(match available_space.height {
                    tf::AvailableSpace::Definite(h) => Some(h),
                    _ => None,
                })
            };
            measure_vertical_rl_bounds_scaled(
                atlas_ref,
                text,
                max_h,
                ctx.style.font_size,
                ctx.style.line_height,
                ctx.style.font_family,
                ctx.style.font_weight,
                ctx.style.letter_spacing,
                layout_dpi_scale,
            )
        } else {
            let max_w = if ctx.style.white_space_nowrap {
                None
            } else {
                known_dimensions
                    .width
                    .or(match available_space.width {
                        tf::AvailableSpace::Definite(w) => Some(w),
                        _ => None,
                    })
                    .map(|w| (w - ind_reserve).max(16.0))
            };
            measure_rich_text_bounds_scaled(
                atlas_ref,
                text,
                max_w,
                ctx.style.font_size,
                ctx.style.line_height,
                ctx.style.font_family,
                ctx.style.font_weight,
                ctx.style.letter_spacing,
                layout_dpi_scale,
            )
        };
        tf::Size {
            width: known_dimensions.width.unwrap_or(mw + ind_reserve),
            height: known_dimensions.height.unwrap_or(if ind_reserve > 0.0 {
                mh.max(20.0)
            } else {
                mh
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Primitive {
    pub kind: u32,
    pub rgba: u32,
    pub args: [f32; 6],
    pub id: String,
    pub text: String,
    pub command: String,
}
#[derive(Default)]
pub(super) struct State {
    revision: u32,
    names: Vec<(String, u32, bool)>,
    schema: Option<Bindings>,
    desired: HashMap<String, [f32; 2]>,
    placed: HashMap<String, [f32; 4]>,
    pub(super) paint: HashMap<String, Arc<Vec<Primitive>>>,
    pub(super) paint_dirty: bool,
}

impl State {
    pub(super) fn installed(&self) -> bool {
        self.schema.is_some()
    }
    pub(super) fn clear(&mut self) {
        *self = Self {
            revision: self.revision.wrapping_add(1).max(1),
            ..Default::default()
        };
    }
    pub(super) fn apply(&self, id: &str, style: &mut tf::Style) -> bool {
        let mut external = false;
        if let Some([w, h]) = self.desired.get(id).copied() {
            external = true;
            if style.size.width == tf::Dimension::Auto {
                style.size.width = tf::Dimension::Length(w);
            }
            if style.size.height == tf::Dimension::Auto {
                style.size.height = tf::Dimension::Length(h);
            }
        }
        if let Some([x, y, w, h]) = self.placed.get(id).copied() {
            style.position = tf::Position::Absolute;
            style.inset = tf::Rect {
                left: tf::LengthPercentageAuto::Length(x),
                top: tf::LengthPercentageAuto::Length(y),
                right: tf::LengthPercentageAuto::Auto,
                bottom: tf::LengthPercentageAuto::Auto,
            };
            style.size = tf::Size {
                width: tf::Dimension::Length(w),
                height: tf::Dimension::Length(h),
            };
            style.margin = tf::Rect::zero();
            external = true;
        }
        external
    }
    fn check(&self, owner: u32, node: u32) -> Result<&str, String> {
        let Some((name, parent, _)) = self.names.get(node as usize) else {
            return Err("unknown layout node".into());
        };
        if (owner != node && *parent != owner)
            || !self.names.get(owner as usize).is_some_and(|n| n.2)
        {
            return Err(format!("invalid layout owner for {name}"));
        }
        Ok(name)
    }
}
impl UniversalUiRuntime {
    pub fn reset_document(&mut self, width: u32, height: u32) {
        let track_presented = self.presented_pointer_frame.is_some();
        let previous = self.extension.revision;
        // Opt-in is session state. Drop all measurements and handles of the old document.
        #[cfg(feature = "dev-tools")]
        let tracing = self.inspector.enabled;
        *self = Self::new(width as f32, height as f32);
        #[cfg(feature = "dev-tools")]
        self.trace_ui(tracing);
        self.extension.revision = previous;
        if track_presented {
            self.use_presented_pointer_frames();
        }
    }
    pub fn install_document(&mut self, root: UiTemplateNode, schema: Bindings) -> u32 {
        fn visit(n: &UiTemplateNode, parent: u32, names: &mut Vec<(String, u32, bool)>) {
            let index = names.len() as u32;
            names.push((n.id.clone(), parent, n.attrs.contains_key("widget")));
            for child in &n.children {
                visit(child, index, names);
            }
        }
        self.set_template(root);
        visit(
            self.template.as_ref().unwrap(),
            0,
            &mut self.extension.names,
        );
        self.extension.schema = Some(schema);
        self.extension.revision
    }
    pub fn check_revision(&self, revision: u32) -> Result<(), String> {
        if self.extension.schema.is_none() || revision != self.extension.revision {
            return Err("stale UI document revision".into());
        }
        Ok(())
    }
    pub fn apply_document_snapshot(
        &mut self,
        data: &crate::design_contract::ViewSnapshot,
    ) -> Result<(), String> {
        self.extension
            .schema
            .as_ref()
            .ok_or("no document")?
            .apply(data, &mut self.view_model)
    }
    /// Dry layout uses the live font atlas and an isolated Taffy cache. Never
    /// replace the geometry used by input with temporary measurements.
    pub fn measure_children(
        &mut self,
        queries: &[(u32, u32, f32, f32)],
    ) -> Result<Vec<[f32; 2]>, String> {
        let space = |v: f32| {
            if v < 0. {
                tf::AvailableSpace::MaxContent
            } else {
                tf::AvailableSpace::Definite(v)
            }
        };
        let p = &self.persistent_layout;
        let mut tree = p.taffy.clone();
        let mut out = Vec::with_capacity(queries.len());
        for &(owner, node, w, h) in queries {
            if owner == node
                || ![w, h]
                    .iter()
                    .all(|x| x.is_finite() && (-1.0..=1048576.).contains(x))
            {
                return Err("invalid child constraint".into());
            }
            let name = self.extension.check(owner, node)?;
            let nid = *p
                .node_ids
                .get(name)
                .ok_or_else(|| format!("inactive child {name}"))?;
            // Ignore a previous arrange override on the measured root.
            let mut style = tree
                .get_node_context(nid)
                .ok_or("missing style")?
                .style
                .to_taffy_style();
            if let Some([dw, dh]) = self.extension.desired.get(name).copied() {
                if style.size.width == tf::Dimension::Auto {
                    style.size.width = tf::Dimension::Length(dw);
                }
                if style.size.height == tf::Dimension::Auto {
                    style.size.height = tf::Dimension::Length(dh);
                }
            }
            tree.set_style(nid, style).map_err(|e| e.to_string())?;
            tree.compute_layout_with_measure(
                nid,
                tf::Size {
                    width: space(w),
                    height: space(h),
                },
                measure_text(&self.atlas, 1.),
            )
            .map_err(|e| e.to_string())?;
            let sz = tree.layout(nid).map_err(|e| e.to_string())?.size;
            out.push([sz.width, sz.height]);
        }
        Ok(out)
    }
    pub fn submit_layout(&mut self, rows: &[(u32, u32, [f32; 4])]) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        for &(owner, node, a) in rows {
            self.extension.check(owner, node)?;
            if !seen.insert((owner, node))
                || !a.iter().all(|x| x.is_finite() && x.abs() <= 1048576.)
                || a[2] < 0.
                || a[3] < 0.
            {
                return Err("invalid or duplicate layout row".into());
            }
        }
        let mut changed = false;
        for &(owner, node, a) in rows {
            let name = self.extension.names[node as usize].0.clone();
            changed |= if owner == node {
                self.extension.desired.insert(name, [a[2], a[3]]) != Some([a[2], a[3]])
            } else {
                self.extension.placed.insert(name, a) != Some(a)
            };
        }
        if changed {
            self.invalidate_ui_state();
            self.build_frame(0.);
        }
        Ok(())
    }
    pub fn submit_paint(&mut self, rows: Vec<(u32, Primitive)>) -> Result<(), String> {
        let mut next = HashMap::<String, Arc<Vec<Primitive>>>::new();
        for (node, p) in rows {
            let name = self.extension.check(node, node)?;
            if p.kind > 4
                || !p.args.iter().all(|x| x.is_finite() && x.abs() <= 1048576.)
                || p.text.len() > 4096
                || p.id.len() > 256
                || p.command.len() > 512
            {
                return Err("invalid paint primitive".into());
            }
            Arc::make_mut(next.entry(name.to_string()).or_default()).push(p);
        }
        if self.extension.paint != next {
            self.extension.paint = next;
            self.extension.paint_dirty = true;
            self.retainer_hashes.clear();
            self.retainer_synth_cache.clear();
            self.retainer_cpu_cache.clear();
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_extension(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
        index: usize,
    ) {
        let Some(draw) = self.extension.paint.get(&ctx.node_id).cloned() else {
            return;
        };
        let [x, y, _, _] = rect;
        let [bx, by, bw, bh] = transform_rect_bounds(xf, rect);
        let clip = intersect_rects(parent_clip, [bx, by, bx + bw, by + bh]);
        let start = packet.vector_vertices.len() as u32;
        let mut labels = Vec::new();
        for d in draw.iter() {
            let arg = |i: usize| d.args[i];
            let pos = |i: usize| [x + arg(i), y + arg(i + 1)];
            let mut color = d.rgba.to_be_bytes().map(|v| v as f32 / 255.);
            color[3] *= ctx.style.opacity;
            match d.kind {
                0 => {
                    for i in [0, 2, 4] {
                        packet.vector_vertices.push(UiVectorVertex {
                            pos: pos(i),
                            uv: [0.5; 2],
                            color,
                            edge_alpha: 1.,
                            emissive: 0.,
                            material_id: 0.,
                            _pad: 0.,
                        })
                    }
                }
                1 => crate::editor_widgets::push_aa_segment(
                    &mut packet.vector_vertices,
                    pos(0),
                    pos(2),
                    arg(4).max(0.) * 0.5,
                    1. / normalize_dpi_scale(self.dpi_scale),
                    color,
                    0.,
                ),
                2 => crate::editor_widgets::push_aa_disc(
                    &mut packet.vector_vertices,
                    pos(0),
                    arg(2).max(0.),
                    color,
                    0.,
                ),
                3 => labels.push((pos(0), arg(2).clamp(1., 256.), color, d.text.clone())),
                4 => {
                    let mut h = (*packet.nodes[index]).clone();
                    let [cx, cy] = pos(0);
                    let (rw, rh) = (arg(2).max(0.), arg(3).max(0.));
                    h.rect = [cx - rw * 0.5, cy - rh * 0.5, rw, rh];
                    // This region is painted inside its owner, not a layout node.
                    h.layout_rect = None;
                    h.hot_rect = h.rect;
                    h.clip_rect = clip;
                    h.hit_contour.clear();
                    h.id = format!("{}::{}", h.id, d.id);
                    h.tag = "WidgetHit".into();
                    h.stable_ref = h.id.clone();
                    h.guide_id = h.id.clone();
                    h.text = Some(d.text.clone());
                    h.on_click = Some(d.command.clone()).filter(|c| !c.is_empty());
                    self.push_synthesized_node(packet, h.clone());
                    self.push_synthesized_hit(h, ctx.style.clone(), false);
                }
                _ => {}
            }
        }
        let count = packet.vector_vertices.len() as u32 - start;
        if count > 0 {
            let batch_index = packet.vector_batches.len() as u32;
            packet.vector_batches.push(UiVectorBatch {
                first_vertex: start,
                vertex_count: count,
                clip_rect: clip,
                material_name: None,
                material_params: [0.; 8],
                blend_additive: false,
                transform: xf.cols,
            });
            packet.commands.push(UiPassCommand::DrawVectorBatch {
                batch_index,
                stencil,
            });
        }
        for ([cx, cy], size, color, text) in labels {
            let laid = layout_rich_text_v2(
                &mut self.atlas,
                &mut self.coverage_atlas,
                Some(&mut self.sdf_r8_atlas),
                &text,
                None,
                color,
                size,
                1.1,
                rh_text::FontFamilyKind::Ui,
                500,
                0.,
                0.,
                "center",
                false,
                self.dpi_scale,
                true,
                ctx.style.font_render,
                [0.; 4],
                0.,
                false,
                self.time_s,
                None,
            );
            Self::push_positioned_glyphs(
                packet,
                &laid.glyphs,
                cx - laid.width * 0.5,
                cy - laid.height * 0.5,
                clip,
                xf.cols,
                self.dpi_scale,
                stencil,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tree() -> UniversalUiRuntime {
        let mut ui = UniversalUiRuntime::new(480., 320.);
        let (_, node) = crate::parse_rhui_document(
            r#"<Panel id="root" style="width:480px;height:320px">
          <Ring id="ring" widget="Ring" style="position:absolute;left:10px;top:10px;">
            <Button id="button" on-click="select" text="技能" style="width:56px;height:34px;"/>
            <Text id="caption" text="A longer line of text for wrapping" style="font-size:18px;"/>
          </Ring><Button id="outside"/></Panel>"#,
        )
        .unwrap();
        let root = node.unwrap();
        let schema = crate::design_contract::ViewContract {
            type_id: "test".into(),
            version: 1,
            fields: vec![],
        }
        .compile(&root)
        .unwrap();
        ui.install_document(root, schema);
        ui.build_frame(0.);
        ui
    }
    #[test]
    fn dry_measure_uses_live_text_and_preserves_input_geometry() {
        let mut ui = tree();
        let original = ui
            .last_packet()
            .nodes
            .iter()
            .find(|n| n.id == "button")
            .unwrap()
            .rect;
        let rows = ui
            .measure_children(&[(1, 2, -1., -1.), (1, 3, 90., -1.), (1, 3, 400., -1.)])
            .unwrap();
        assert_eq!(rows[0], [56., 34.]);
        assert!(rows[1][1] > rows[2][1], "{rows:?}");
        assert_eq!(
            ui.last_packet()
                .nodes
                .iter()
                .find(|n| n.id == "button")
                .unwrap()
                .rect,
            original
        );
    }
    #[test]
    fn custom_arrange_moves_render_and_hits_together() {
        let mut ui = tree();
        ui.submit_layout(&[
            (1, 1, [0., 0., 270., 205.]),
            (1, 2, [140., 93., 56., 34.]),
            (1, 3, [0., 0., 100., 40.]),
        ])
        .unwrap();
        assert_eq!(
            ui.last_packet()
                .nodes
                .iter()
                .find(|n| n.id == "button")
                .unwrap()
                .rect,
            [150., 103., 56., 34.]
        );
        assert_eq!(
            ui.hit_test_click(160., 109.).dispatched_command.as_deref(),
            Some("select")
        );
        ui.submit_layout(&[(1, 2, [30., 131., 56., 34.])]).unwrap();
        assert!(ui.hit_test_click(160., 109.).dispatched_command.is_none());
        assert_eq!(
            ui.hit_test_click(52., 151.).dispatched_command.as_deref(),
            Some("select")
        );
    }
    #[test]
    fn snapshot_at_preview_dpi_keeps_logical_bounds_and_snapped_hits() {
        let mut ui = tree();
        ui.submit_layout(&[
            (1, 1, [0., 0., 270., 205.]),
            (1, 2, [140., 93., 56., 34.]),
            (1, 3, [0., 0., 100., 40.]),
        ])
        .unwrap();
        ui.set_exact_dpi_scale(0.8171875);
        ui.apply_document_snapshot(&crate::design_contract::ViewSnapshot {
            type_id: "test".into(),
            version: 1,
            values: Default::default(),
        })
        .unwrap();
        ui.build_frame(0.);
        let button = ui
            .last_packet()
            .nodes
            .iter()
            .find(|n| n.id == "button")
            .unwrap();
        let logical = [150., 103., 56., 34.];
        assert_eq!(button.layout_rect, Some(logical));
        assert_ne!(button.rect, logical);
        assert_eq!(
            ui.hit_test_click(160., 109.).dispatched_command.as_deref(),
            Some("select")
        );
    }
    #[test]
    fn invalid_batch_does_not_commit_and_reset_invalidates_revision() {
        let mut ui = tree();
        let before = ui.extension.revision;
        assert!(
            ui.submit_layout(&[(1, 2, [1.; 4]), (1, 4, [1.; 4])])
                .is_err()
        );
        assert!(ui.extension.placed.is_empty());
        assert!(ui.submit_layout(&[(1, 2, [f32::NAN; 4])]).is_err());
        assert!(
            ui.submit_layout(&[(1, 2, [1.; 4]), (1, 2, [1.; 4])])
                .is_err()
        );
        ui.reset_document(480, 320);
        assert!(ui.check_revision(before).is_err());
    }
    #[test]
    fn paint_only_updates_hit_data_without_remeasuring() {
        let mut ui = tree();
        ui.submit_layout(&[(1, 1, [0., 0., 300., 260.])]).unwrap();
        let count = ui.layout_recomputed_frames;
        for x in [150., 220.] {
            ui.submit_paint(vec![(
                1,
                Primitive {
                    kind: 4,
                    rgba: 0,
                    args: [x, 210., 36., 30., 0., 0.],
                    id: "tip".into(),
                    text: "detail".into(),
                    command: "inspect".into(),
                },
            )])
            .unwrap();
            ui.build_frame(0.);
            assert_eq!(ui.layout_recomputed_frames, count);
            let tip = ui
                .last_packet()
                .nodes
                .iter()
                .find(|n| n.id == "ring::tip")
                .unwrap();
            assert_eq!(tip.layout_rect, None);
            assert_ne!(
                tip.rect,
                ui.last_packet()
                    .nodes
                    .iter()
                    .find(|n| n.id == "ring")
                    .unwrap()
                    .rect
            );
            // A real click changes focus and invalidates the input epoch.
            // Query geometry without mutating focus between paint-only updates.
            assert_eq!(
                ui.pointer_target([x + 10., 220.]).unwrap().1.id,
                "ring::tip"
            );
        }
        assert_eq!(
            ui.hit_test_click(230., 220.).dispatched_command.as_deref(),
            Some("inspect")
        );
    }
    #[test]
    fn presented_frame_only_changes_after_publish() {
        let mut ui = tree();
        ui.use_presented_pointer_frames();
        ui.submit_layout(&[(1, 1, [0., 0., 270., 205.]), (1, 2, [140., 93., 56., 34.])])
            .unwrap();
        let first = ui.take_pointer_frame(true);
        ui.publish_pointer_frame(first);
        ui.submit_layout(&[(1, 2, [30., 131., 56., 34.])]).unwrap();
        assert_eq!(
            ui.hit_test_click(160., 109.).dispatched_command.as_deref(),
            Some("select")
        );
        let next = ui.take_pointer_frame(true);
        ui.publish_pointer_frame(next);
        assert_eq!(
            ui.hit_test_click(52., 151.).dispatched_command.as_deref(),
            Some("select")
        );
    }
}
