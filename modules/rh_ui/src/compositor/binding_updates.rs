//! Numeric indexes valid only for the current persistent tree / emitted packet.
//! A pass with a new tree rebuilds the slot table. A new packet replaces every span.
use super::*;
use crate::style::{UiLength, UiPosition};
use crate::world_binding::Impact;
mod subtree;
pub(super) use subtree::SourcePatch;

#[derive(Default)]
pub(super) struct BoundNodes {
    slots: Vec<Slot>,
    // Keep the hot paint-only slot array unchanged, even for very high fan-out.
    groups: HashMap<usize, LayoutGroup>,
    pub(super) recording: bool,
    // Document reloads need exact stream boundaries even for unbound nodes.
    // A missing mark (e.g. retainer or mask) disqualifies this packet.
    pub(super) starts: Vec<Cursor>,
    // Post-order registration. Only variable layout/visibility slots participate.
    candidates: Vec<u32>,
    boundaries: HashMap<usize, usize>,
    pub(super) progress_label: ProgressLabel,
}

// Repeated progress values occur in full paint as well as reactive updates.
// Each public snapshot still owns its text. Compare bits to preserve signed zero.
#[derive(Default)]
pub(super) struct ProgressLabel {
    bits: Option<u32>,
    text: String,
}

impl ProgressLabel {
    pub(super) fn format(&mut self, percent: f32) -> &String {
        if self.bits != Some(percent.to_bits()) {
            use std::fmt::Write;
            self.text.clear();
            let _ = write!(self.text, "{percent:.1}%");
            self.bits = Some(percent.to_bits());
        }
        &self.text
    }
}
#[derive(Default)]
struct Slot {
    node: Option<tf::NodeId>,
    direct: bool,
    detached: bool,
    fragment: Option<Fragment>,
}
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Cursor {
    sdf: usize,
    glyphs: [usize; 4],
    access: usize,
    tree: usize,
    overflow: usize,
}
impl Cursor {
    pub(super) fn at(p: &UiRenderPacket) -> Self {
        Self {
            sdf: p.sdf_instances.len(),
            glyphs: [
                p.msdf_glyphs.len(),
                p.sdf_r8_glyphs.len(),
                p.coverage_glyphs.len(),
                p.vector_glyphs.len(),
            ],
            access: p.accessibility_snapshot.nodes.len(),
            tree: p.accessibility_tree.len(),
            overflow: p.l10n_overflows.len(),
        }
    }
}
#[derive(Clone)]
struct Fragment {
    sdf: usize,
    access: usize,
    tree: std::ops::Range<usize>,
    index: usize,
    hit: usize,
    text: Option<Box<TextFragment>>,
    progress: bool,
}
// Keep glyph and overflow ranges in the existing per-text allocation.
// Paint-only slots never touch these ranges.
#[derive(Clone)]
struct TextFragment {
    origin: PaintOrigin,
    glyphs: [std::ops::Range<usize>; 4],
    overflow: std::ops::Range<usize>,
}
#[derive(Clone)]
struct PaintOrigin {
    parent: Option<String>,
    x: f32,
    y: f32,
    clip: [f32; 4],
    xf: Mat4,
}
impl BoundNodes {
    pub(super) fn reset(&mut self, count: usize) {
        self.boundaries.clear();
        self.candidates.clear();
        self.slots.clear();
        self.slots.resize_with(count, Slot::default);
    }
    pub(super) fn index(&mut self, i: u32, node: Option<tf::NodeId>, direct: bool, detached: bool) {
        if let Some(s) = self.slots.get_mut(i as usize) {
            s.direct = direct && s.node.is_none();
            s.node = node;
            s.detached = detached;
        }
    }
    pub(super) fn invalidate_guide_ranges(&mut self) {
        // A guide can refer to a sibling outside the replacement range.
        // Re-resolve its rectangle after geometry or source subtree changes.
        self.groups.clear();
        self.starts.clear();
    }
    pub(super) fn record_packet(&mut self) {
        self.starts.clear();
        self.groups.clear();
        for slot in &mut self.slots {
            slot.fragment = None;
        }
        self.recording = true;
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn remember(
        &mut self,
        i: u32,
        ctx: &LayoutNodeContext,
        from: Cursor,
        p: &UiRenderPacket,
        index: usize,
        hit: usize,
        parent: Option<&str>,
        x: f32,
        y: f32,
        clip: [f32; 4],
        xf: Mat4,
    ) {
        let Some(slot) = self.slots.get_mut(i as usize) else {
            return;
        };
        let end = Cursor::at(p);
        if !slot.direct
            || end.access != from.access + 1
            || ctx.style.ui_material.is_some()
            || ctx.style.backdrop_blur > 0.
            || ctx.details().hot_target_id.is_some()
            || ctx.style.spring.is_some()
        {
            return;
        }
        let progress = ctx.tag.eq_ignore_ascii_case("ProgressRing")
            || ctx.tag.eq_ignore_ascii_case("ProgressBar");
        let text = if ctx.tag.eq_ignore_ascii_case("Text") && end.sdf == from.sdf {
            Some(Box::new(TextFragment {
                origin: PaintOrigin {
                    parent: parent.map(str::to_owned),
                    x,
                    y,
                    clip,
                    xf,
                },
                glyphs: std::array::from_fn(|k| from.glyphs[k]..end.glyphs[k]),
                overflow: from.overflow..end.overflow,
            }))
        } else if (progress || ctx.tag.eq_ignore_ascii_case("Panel"))
            && end.sdf == from.sdf + 1
            && ctx.text.is_none()
        {
            None
        } else {
            return;
        };
        slot.fragment = Some(Fragment {
            sdf: from.sdf,
            access: from.access,
            tree: from.tree..end.tree,
            index,
            hit,
            progress,
            text,
        });
    }
}

impl UniversalUiRuntime {
    // Walk only changed paths. If a previously hidden node has no handle,
    // the new subtree and geometry are also covered by hash_subtree_state.
    pub(super) fn evict_bound_layers(&mut self) {
        if self.retainer_hashes.is_empty() {
            return;
        }
        let tree = &self.persistent_layout.taffy;
        for &(i, _) in self.world_bindings.changes() {
            let mut id = self.bound.slots.get(i).and_then(|s| s.node);
            while let Some(n) = id {
                let Some(c) = tree.get_node_context(n) else {
                    break;
                };
                if c.style.layer == UiLayerMode::Retainer
                    && let Some(r) = self.retainer_id_map.get(&c.node_id)
                {
                    self.retainer_hashes.remove(r);
                    self.retainer_synth_cache.remove(r);
                    self.retainer_cpu_cache.remove(r);
                }
                id = tree.parent(n);
            }
        }
    }
    // First check the entire change set. Mixed structural and paint edits use
    // the regular template path and cannot commit a half-patched packet.
    pub(super) fn update_bound_nodes(&mut self) -> Option<bool> {
        let persistent = &mut self.persistent_layout;
        let tree = &mut persistent.taffy;
        let mut measure = false;
        for &(i, impact) in self.world_bindings.changes() {
            let slot = self.bound.slots.get(i)?;
            let id = slot.node?;
            if !slot.direct {
                return None;
            }
            let c = tree.get_node_context(id)?;
            if impact == Impact::Tree && !slot.detached {
                if !self.world_bindings.structural(i) {
                    return None;
                }
                let mut style = c.style.to_taffy_style();
                style.display = tree.style(id).ok()?.display;
                if tree.style(id).ok()? != &style {
                    return None;
                }
                measure = true;
            }
            if impact == Impact::Visibility {
                if !self.world_bindings.gate(i) {
                    return None;
                }
                if self.world_bindings.collapsible(i) {
                    let mut original = c.style.to_taffy_style();
                    original.display = tree.style(id).ok()?.display;
                    if tree.style(id).ok()? != &original {
                        return None;
                    }
                    measure = true;
                }
            }
            if impact == Impact::Text {
                if !c.tag.eq_ignore_ascii_case("Text") {
                    return None;
                }
                let fixed = matches!(
                    (c.style.width, c.style.height),
                    (UiLength::Px(_), UiLength::Px(_))
                ) && c.style.position == UiPosition::Absolute;
                measure |= !fixed;
            }
            if impact == Impact::Layout {
                if tree.style(id).ok()? != &c.style.to_taffy_style() {
                    return None;
                }
                measure = true;
            }
        }
        for &(i, impact) in self.world_bindings.changes() {
            let id = self.bound.slots[i].node?;
            let c = tree.get_node_context_mut(id)?;
            let out = self.world_bindings.slot(i);
            out.apply(&mut c.style);
            if impact >= Impact::Text && out.text.is_some() {
                c.text.clone_from(&out.text);
                persistent.last_measure_sigs.remove(&id);
            }
            if impact == Impact::Layout
                || (impact == Impact::Tree && !self.bound.slots[i].detached)
                || (impact == Impact::Visibility && self.world_bindings.collapsible(i))
            {
                let mut style = c.style.to_taffy_style();
                if !out.visible || out.collapsed {
                    style.display = tf::Display::None;
                }
                // Taffy set_style already marks the node and its ancestors dirty.
                tree.set_style(id, style).ok()?;
            } else if measure && impact >= Impact::Text {
                tree.mark_dirty(id).ok()?;
            }
        }
        Some(measure)
    }

    pub(super) fn patch_bound_packet(&mut self, inputs: Option<&dyn crate::UiViewInputs>) -> bool {
        let p = &self.last_packet;
        // Presentation owns the previous hit list. Positive opacity, fill,
        // emissive and material values cannot change hit geometry. Crossing
        // zero, changing text or a skipped presentation requires a full emit.
        let presented = self.hit_entries.is_empty();
        if (presented
            && !self.presented_pointer_frame.as_ref().is_some_and(|f| {
                f.packet_generation == self.packet_generation
                    && f.entries.len() == f.input_regions.len()
                    && f.overlay_buttons.is_empty()
                    && f.virtual_targets.is_empty()
            }))
            || !self.extension.paint.is_empty()
            || !p.pointer_paints.is_empty()
            || !p.resolved_stencil_clips.is_empty()
            || p.indexed_instance_inputs != inputs.map_or((0, 0), |v| v.indexed_instance_inputs())
        {
            return false;
        }
        let mut texts = Vec::new();
        for &(i, effect) in self.world_bindings.changes() {
            let slot = &self.bound.slots[i];
            let Some(f) = slot.fragment.as_ref() else {
                return false;
            };
            if presented
                && (effect == Impact::Text
                    || !self
                        .presented_pointer_frame
                        .as_ref()
                        .and_then(|p| p.entries.get(f.hit))
                        .is_some_and(|(_, style)| style.opacity > 0.))
            {
                return false;
            }
            match effect {
                Impact::Fill
                    if f.text.is_none() && self.world_bindings.slot(i).fill().is_some() => {}
                Impact::Paint
                    if f.text.is_none()
                        && self
                            .persistent_layout
                            .taffy
                            .get_node_context(slot.node.unwrap())
                            .is_some_and(|c| c.style.opacity > 0.) => {}
                Impact::Text if f.text.is_some() => texts.push(i),
                _ => return false,
            }
        }
        for i in texts {
            if !self.replace_text(i, inputs) {
                return false;
            }
        }
        let p = &mut self.last_packet;
        for &(i, effect) in self.world_bindings.changes() {
            if effect == Impact::Text {
                continue;
            }
            let f = self.bound.slots[i].fragment.as_ref().unwrap();
            let instance = &mut p.sdf_instances[f.sdf];
            let output = self.world_bindings.slot(i);
            // update_bound_nodes has already applied this World publication.
            // The published pointer snapshot must keep its previous opacity.
            if effect == Impact::Paint {
                let style = &self
                    .persistent_layout
                    .taffy
                    .get_node_context(self.bound.slots[i].node.unwrap())
                    .unwrap()
                    .style;
                if !presented {
                    self.hit_entries[f.hit].1.opacity = style.opacity;
                }
                instance.extra_fx[0] = style.emissive;
                instance.comp_ctrl[1] = style.opacity;
                instance.mat_ctrl[2] = style.material_params[0];
            }
            let Some(value) = output.fill() else { continue };
            instance.extra_fx[1] = value;
            if !f.progress {
                continue;
            }
            let node = &mut p.accessibility_snapshot.nodes[f.access];
            let percent = value * 100.;
            node.numeric_value = Some(percent);
            let label = self.bound.progress_label.format(percent);
            node.value.get_or_insert_with(String::new).clone_from(label);
            if !f.tree.is_empty() {
                p.accessibility_tree[f.tree.start]
                    .value
                    .clone_from(&node.value);
            }
        }
        if presented {
            self.pending_hit_edit = Some((self.packet_generation, 0..0));
        }
        self.finish_patch(false)
    }
    fn finish_patch(&mut self, layout: bool) -> bool {
        let p = &mut self.last_packet;
        if layout {
            self.layout_recomputed_frames += 1;
        } else {
            self.layout_skipped_frames += 1;
        }
        p.retainer_stats.layout_recomputed_frames = self.layout_recomputed_frames;
        p.retainer_stats.layout_skipped_frames = self.layout_skipped_frames;
        p.retainer_stats.style_cache_hits = 0;
        self.a11y_tree_revision = self.a11y_tree_revision.wrapping_add(1).max(1);
        p.accessibility_snapshot.tree_revision = self.a11y_tree_revision;
        p.accessibility_snapshot.frame_index = self.frame_counter;
        p.msdf_atlas_version = self.atlas.dirty_version;
        p.sdf_r8_atlas_version = self.sdf_r8_atlas.dirty_version;
        p.coverage_atlas_version = self.coverage_atlas.dirty_version;
        self.packet_generation = self.packet_generation.wrapping_add(1).max(1);
        true
    }

    fn emit_fragment(
        &mut self,
        id: tf::NodeId,
        o: &PaintOrigin,
        inputs: Option<&dyn crate::UiViewInputs>,
    ) -> UiRenderPacket {
        let persistent = std::mem::take(&mut self.persistent_layout);
        let part = self.emit_fragment_from(&persistent.taffy, id, o, inputs);
        self.persistent_layout = persistent;
        part
    }

    fn emit_fragment_from(
        &mut self,
        tree: &tf::TaffyTree<LayoutNodeContext>,
        id: tf::NodeId,
        o: &PaintOrigin,
        inputs: Option<&dyn crate::UiViewInputs>,
    ) -> UiRenderPacket {
        let mut part = UiRenderPacket::default();
        self.emit_subtree(
            tree,
            id,
            None,
            o.parent.as_deref(),
            o.x,
            o.y,
            o.clip,
            o.xf,
            &[],
            inputs,
            0.,
            &mut false,
            &mut StencilCoverage::default(),
            &mut Vec::new(),
            &mut part,
        );
        part
    }

    // Reuse the regular shaper, placement, fit and a11y rules. A changed glyph
    // stream length or batch topology requires re-emission but no remeasurement.
    fn replace_text(&mut self, i: usize, inputs: Option<&dyn crate::UiViewInputs>) -> bool {
        let slot = &self.bound.slots[i];
        let id = slot.node.unwrap();
        let f = slot.fragment.as_ref().unwrap().clone();
        let text = f.text.as_ref().unwrap();
        let hits = self.hit_entries.len();
        let mut part = self.emit_fragment(id, &text.origin, inputs);
        if self.hit_entries.len() != hits + 1 || self.input_regions.len() != hits + 1 {
            return false;
        }
        let hit = self.hit_entries.pop();
        let input = self.input_regions.pop();
        if part.nodes.len() != 1
            || part.accessibility_snapshot.nodes.len() != 1
            || part.accessibility_tree.len() != f.tree.len()
            || part.l10n_overflows.len() != text.overflow.len()
            || !part.atlas_quads.is_empty()
            || !part.sdf_instances.is_empty()
            || part.commands.len() > 1
            || !part.commands.iter().all(|cmd| {
                matches!(
                    cmd,
                    UiPassCommand::DrawMsdfRange { .. }
                        | UiPassCommand::DrawSdfR8TextRange { .. }
                        | UiPassCommand::DrawCoverageRange { .. }
                        | UiPassCommand::DrawVectorGlyphRange { .. }
                )
            })
        {
            return false;
        }
        let p = &mut self.last_packet;
        let mut kinds = 0;
        for (k, n) in Cursor::at(&part).glyphs.into_iter().enumerate() {
            if n != text.glyphs[k].len() {
                return false;
            }
            kinds += usize::from(n > 0);
        }
        if kinds != 1 {
            return false;
        }
        macro_rules! replace {
            ($field:ident,$k:expr) => {
                p.$field[text.glyphs[$k].clone()].copy_from_slice(&part.$field)
            };
        }
        replace!(msdf_glyphs, 0);
        replace!(sdf_r8_glyphs, 1);
        replace!(coverage_glyphs, 2);
        replace!(vector_glyphs, 3);
        for (dst, src) in p.l10n_overflows[text.overflow.clone()]
            .iter_mut()
            .zip(part.l10n_overflows)
        {
            *dst = src;
        }
        p.nodes[f.index] = part.nodes.pop().unwrap();
        p.accessibility_snapshot.nodes[f.access] = part.accessibility_snapshot.nodes.pop().unwrap();
        if let Some(a) = part.accessibility_tree.pop() {
            p.accessibility_tree[f.tree.start] = a;
        }
        self.hit_entries[f.hit] = hit.unwrap();
        self.input_regions[f.hit] = input.unwrap();
        true
    }
}
// An absolute leaf or a small fixed, out-of-flow group can change its
// internal flex arrangement without moving its neighbors. Taffy still computes
// the real layout. The regular emitter rebuilds the entire group, including
// unbound siblings. Never patch a mixed or structurally different draw list.
#[derive(Clone)]
struct LayoutGroup {
    root: tf::NodeId,
    origin: PaintOrigin,
    first: Cursor,
    last: Cursor,
    node: usize,
    hit: usize,
    child_index: usize,
    placement: [f32; 2],
}

fn plain(n: &LayoutNodeContext) -> bool {
    simple_surface(n) && !n.tag.eq_ignore_ascii_case("Button")
}
fn simple_surface(n: &LayoutNodeContext) -> bool {
    (n.tag.eq_ignore_ascii_case("Panel")
        || n.tag.eq_ignore_ascii_case("Button")
        || n.tag.eq_ignore_ascii_case("ProgressRing")
        || n.tag.eq_ignore_ascii_case("ProgressBar")
        || n.tag.eq_ignore_ascii_case("Text"))
        && n.space == UiPanelSpace::ScreenHud2D
        && n.screen_anchor.is_none()
        && (n.text.is_none() || n.tag.eq_ignore_ascii_case("Text"))
        && n.style.layer == UiLayerMode::Normal
        && n.style.spring.is_none()
        && n.style.overflow != UiOverflow::Scroll
        && n.style.stencil_state() == UiStencilState::default()
        && n.style.ui_material.is_none()
        && n.style.backdrop_blur <= 0.
        && n.style.opacity > 0.
        && n.style.blend_mode == UiBlendMode::Normal
        && n.details().hot_target_id.is_none()
        && !n.attrs.contains_key("overflow-tabs-leading")
        && !n.attrs.contains_key("overflow-tabs")
}

// A fixed out-of-flow leaf in a fixed out-of-flow container cannot move
// siblings. Hiding it changes the public tree but not the private layout.
pub(super) fn detached_leaf(c: &LayoutNodeContext, parent: &UiComputedStyle) -> bool {
    let fixed = |s: &UiComputedStyle| {
        s.position == UiPosition::Absolute
            && matches!((s.width, s.height), (UiLength::Px(_), UiLength::Px(_)))
    };
    fixed(&c.style)
        && fixed(parent)
        && plain(c)
        && parent.overflow != UiOverflow::Scroll
        && parent.layer == UiLayerMode::Normal
}

// Reuse passive, declarative branches. No nested runtime editors, virtual rows
// or imperative templates can outlive the active conditional node here.
pub(super) fn passive_branch(node: &UiTemplateNode) -> bool {
    (node.tag.eq_ignore_ascii_case("Panel")
        || node.tag.eq_ignore_ascii_case("Text")
        || node.tag.eq_ignore_ascii_case("ProgressRing")
        || node.tag.eq_ignore_ascii_case("ProgressBar"))
        && node.bindings.is_empty()
        && node.screen_marker.is_none()
        && node.condition_expr.is_none()
        && node.hot_target_id.is_none()
        && node.variant_overrides.is_empty()
        && node.space == UiPanelSpace::ScreenHud2D
        && node.children.iter().all(passive_branch)
}

impl BoundNodes {
    pub(super) fn mark(&self) -> (usize, usize) {
        (self.candidates.len(), self.boundaries.len())
    }
    pub(super) fn add_candidate(&mut self, i: u32) {
        self.candidates.push(i);
    }
    pub(super) fn has_candidates(&self, mark: (usize, usize)) -> bool {
        self.candidates.len() > mark.0 && self.boundaries.len() == mark.1
    }
    // Fixed out-of-flow boundaries can be measured locally. A flow container
    // directly under the root is only a candidate until normal layout finishes.
    pub(super) fn boundary(
        &mut self,
        mark: (usize, usize),
        root_child: bool,
        ctx: &LayoutNodeContext,
        children: &[tf::NodeId],
        tree: &tf::TaffyTree<LayoutNodeContext>,
    ) -> Option<u32> {
        fn supported(
            ctx: &LayoutNodeContext,
            children: &[tf::NodeId],
            tree: &tf::TaffyTree<LayoutNodeContext>,
        ) -> bool {
            plain(ctx)
                && !ctx.attrs.contains_key("src")
                && children.iter().all(|&id| {
                    let Some(n) = tree.get_node_context(id) else {
                        return false;
                    };
                    n.layout_slot.is_none()
                        && tree.children(id).is_ok_and(|c| supported(n, &c, tree))
                })
        }
        let fixed = ctx.style.position == UiPosition::Absolute
            && matches!(
                (ctx.style.width, ctx.style.height),
                (UiLength::Px(_), UiLength::Px(_))
            );
        let flow = root_child
            && ctx.style.position == UiPosition::Relative
            && matches!(ctx.style.width, UiLength::Percent(_) | UiLength::Px(_))
            && matches!(ctx.style.height, UiLength::Px(_));
        if ctx.world_slot.is_some() || !(fixed || flow) || !supported(ctx, children, tree) {
            return None;
        }
        let slots = &self.candidates[mark.0..];
        let key = slots[0];
        for &s in slots {
            self.boundaries.insert(s as usize, key as usize);
        }
        Some(key)
    }
}
pub(super) fn group_slot(
    ctx: &LayoutNodeContext,
    children: &[tf::NodeId],
    tree: &tf::TaffyTree<LayoutNodeContext>,
    bindings: &crate::world_binding::Bindings,
) -> Option<u32> {
    if (children.is_empty() && ctx.world_slot.is_none())
        || children.len() > 16
        || ctx.style.position != UiPosition::Absolute
        || !plain(ctx)
        || ctx.text.is_some()
        || ctx.tag.eq_ignore_ascii_case("Text")
    {
        return None;
    }
    let slot = if children.is_empty() {
        ctx.world_slot?
    } else {
        if ctx.world_slot.is_some()
            || !matches!(
                (ctx.style.width, ctx.style.height),
                (UiLength::Px(_), UiLength::Px(_))
            )
        {
            return None;
        }
        let mut bound = None;
        for &id in children {
            let child = tree.get_node_context(id)?;
            if !plain(child)
                || child.text.is_some()
                || child.tag.eq_ignore_ascii_case("Text")
                || !tree.children(id).ok()?.is_empty()
            {
                return None;
            }
            if let Some(i) = child.world_slot {
                if bound.replace(i).is_some() {
                    return None;
                }
            }
        }
        bound?
    };
    let i = slot as usize;
    if bindings.local_if(i)
        && (!children.is_empty()
            || !matches!(
                (ctx.style.width, ctx.style.height),
                (UiLength::Px(_), UiLength::Px(_))
            ))
    {
        return None;
    }
    (bindings.slot(i).affects_layout() || bindings.gate(i)).then_some(slot)
}

impl BoundNodes {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn group(
        &mut self,
        slot: u32,
        root: tf::NodeId,
        first: Cursor,
        p: &UiRenderPacket,
        node: usize,
        hit: usize,
        parent: Option<&str>,
        x: f32,
        y: f32,
        clip: [f32; 4],
        xf: Mat4,
        placement: [f32; 2],
    ) {
        let last = Cursor::at(p);
        if (!self.boundaries.contains_key(&(slot as usize))
            && (first.glyphs != last.glyphs || first.overflow != last.overflow))
            || p.nodes.len() - node != last.access - first.access
        {
            return;
        }
        self.groups.insert(
            slot as usize,
            LayoutGroup {
                root,
                origin: PaintOrigin {
                    parent: parent.map(str::to_owned),
                    x,
                    y,
                    clip,
                    xf,
                },
                first,
                last,
                node,
                hit,
                placement,
                child_index: p
                    .accessibility_snapshot
                    .nodes
                    .first()
                    .map_or(0, |n| n.children_ids.len())
                    .saturating_sub(usize::from(last.access != first.access)),
            },
        );
    }
}

impl UniversalUiRuntime {
    // Take this snapshot only for a flow candidate. It must never be laid out
    // as a temporary root: Flex shrink, percentages and sibling movement need
    // the original parent. Check all exterior boxes before replacing a span.
    pub(super) fn flow_snapshot(&self) -> Option<Vec<(tf::NodeId, tf::Layout)>> {
        let changes = self.world_bindings.changes();
        let key = self.bound.boundaries.get(&changes.first()?.0)?;
        let group = self.bound.groups.get(key)?;
        let tree = &self.persistent_layout.taffy;
        let root = self.persistent_layout.root_id?;
        if tree.get_node_context(group.root)?.style.position != UiPosition::Relative
            || tree.parent(group.root) != Some(root)
            || !changes
                .iter()
                .all(|(slot, _)| self.bound.boundaries.get(slot) == Some(key))
        {
            return None;
        }
        let children = tree.children(root).ok()?;
        std::iter::once(root)
            .chain(children)
            .map(|id| Some((id, *tree.layout(id).ok()?)))
            .collect()
    }

    // Only relayout the containing fixed box. Taffy writes (0,0) for a
    // temporary root; preserve the actual parent-relative offset for paint.
    // Its ancestors stay dirty until the next whole-tree layout.
    pub(super) fn patch_boundary(
        &mut self,
        inputs: Option<&dyn crate::UiViewInputs>,
        measure: bool,
        after_flow: bool,
    ) -> bool {
        let changes = self.world_bindings.changes();
        let Some(&(slot, _)) = changes.first() else {
            return false;
        };
        let Some(&key) = self.bound.boundaries.get(&slot) else {
            return false;
        };
        if !changes
            .iter()
            .all(|(s, _)| self.bound.boundaries.get(s) == Some(&key))
            || !self.group_safe(inputs, true)
        {
            return false;
        }
        let Some(g) = self.bound.groups.get(&key).cloned() else {
            return false;
        };
        let tree = &mut self.persistent_layout.taffy;
        let Ok(&old) = tree.layout(g.root) else {
            return false;
        };
        let flow = tree
            .get_node_context(g.root)
            .is_some_and(|c| c.style.position == UiPosition::Relative);
        if flow && measure && !after_flow {
            return false;
        }
        let mut parent = tree.parent(g.root);
        while let Some(id) = parent {
            let Some(c) = tree.get_node_context(id) else {
                return false;
            };
            if !plain(c) || c.world_slot.is_some() {
                return false;
            }
            parent = tree.parent(id);
        }
        if measure && !after_flow {
            let size = tf::Size {
                width: tf::AvailableSpace::Definite(old.size.width),
                height: tf::AvailableSpace::Definite(old.size.height),
            };
            if tree
                .compute_layout_with_measure(
                    g.root,
                    size,
                    extensions::measure_text(&self.atlas, self.dpi_scale),
                )
                .is_err()
            {
                return false;
            }
        }
        let Ok(now) = tree.layout(g.root) else {
            return false;
        };
        if now.size != old.size || now.border != old.border || now.padding != old.padding {
            return false;
        }
        let mut origin = g.origin.clone();
        origin.x += g.placement[0] - now.location.x;
        origin.y += g.placement[1] - now.location.y;
        #[cfg(feature = "dev-tools")]
        self.inspector.before_emit();
        let hits = self.hit_entries.len();
        let part = self.emit_fragment(g.root, &origin, inputs);
        self.replace_visible_group(Some(key), g, part, hits, measure)
    }
    pub(super) fn patch_layout_group(&mut self, inputs: Option<&dyn crate::UiViewInputs>) -> bool {
        // Existing leaf and one-level group paths keep their own invariants.
        let &[(slot, effect @ (Impact::Layout | Impact::Tree | Impact::Visibility))] =
            self.world_bindings.changes()
        else {
            return false;
        };
        if self.bound.boundaries.contains_key(&slot)
            || !self.group_safe(inputs, effect != Impact::Layout)
        {
            return false;
        }
        let Some(g) = self.bound.groups.get(&slot).cloned() else {
            return false;
        };
        let hits = self.hit_entries.len();
        // If validation fails the caller clears both hit arrays and emits the full tree.
        let mut part = self.emit_fragment(g.root, &g.origin, inputs);
        if effect != Impact::Layout {
            return self.replace_visible_group(
                Some(slot),
                g,
                part,
                hits,
                effect == Impact::Visibility && self.world_bindings.collapsible(slot),
            );
        }
        let count = g.last.access - g.first.access;
        let p = &mut self.last_packet;
        if g.hit + count > hits
            || self.hit_entries.len() != hits + count
            || self.input_regions.len() != hits + count
            || part.nodes.len() != count
            || part.accessibility_snapshot.nodes.len() != count
            || part.accessibility_tree.len() != g.last.tree - g.first.tree
            || part.sdf_instances.len() != g.last.sdf - g.first.sdf
            || !matches!(part.commands.as_slice(),
                [UiPassCommand::DrawSdfRange { first: 0, blend_mode: UiBlendMode::Normal, stencil, .. }]
                    if *stencil == UiStencilState::default())
            || !part
                .nodes
                .iter()
                .zip(&p.nodes[g.node..g.node + count])
                .all(|(a, b)| a.id == b.id)
        {
            return false;
        }
        p.sdf_instances[g.first.sdf..g.last.sdf].copy_from_slice(&part.sdf_instances);
        for i in (0..count).rev() {
            p.nodes[g.node + i] = part.nodes.pop().unwrap();
            p.accessibility_snapshot.nodes[g.first.access + i] =
                part.accessibility_snapshot.nodes.pop().unwrap();
            self.hit_entries[g.hit + i] = self.hit_entries.pop().unwrap();
            self.input_regions[g.hit + i] = self.input_regions.pop().unwrap();
        }
        for (dst, src) in p.accessibility_tree[g.first.tree..g.last.tree]
            .iter_mut()
            .zip(part.accessibility_tree)
        {
            *dst = src;
        }
        self.finish_patch(true)
    }
    fn group_safe(&self, inputs: Option<&dyn crate::UiViewInputs>, structural: bool) -> bool {
        if self.focused_id.is_some()
            || !self.overlay_buttons.is_empty()
            || !self.active_tooltip.node_id.is_empty()
            || !self.extension.paint.is_empty()
            || !self.last_packet.pointer_paints.is_empty()
            || !self.last_packet.resolved_stencil_clips.is_empty()
            || self.last_packet.indexed_instance_inputs
                != inputs.map_or((0, 0), |v| v.indexed_instance_inputs())
        {
            return false;
        }
        if structural
            && (self.active_id.is_some()
                || self.pointer_capture.is_some()
                || self.open_color_picker.is_some()
                || self.open_combo_box.is_some()
                || self.open_context_menu.is_some())
        {
            return false;
        }
        true
    }
}

// A boundary may split two already coalesced batches. Clip each stream to
// the surviving prefix/suffix and rebuild only the small command list.
// Unknown kinds, masks or noncanonical ordering decline before any writes.
fn splice_draws(
    old: &[UiPassCommand],
    part: &[UiPassCommand],
    first: Cursor,
    last: Cursor,
    total: Cursor,
    added: Cursor,
) -> Option<Vec<UiPassCommand>> {
    use UiPassCommand::*;
    fn stream(cmd: &UiPassCommand) -> Option<usize> {
        Some(match cmd {
            DrawSdfRange {
                blend_mode: UiBlendMode::Normal,
                stencil,
                ..
            } if *stencil == UiStencilState::default() => 0,
            DrawMsdfRange { stencil, .. } if *stencil == UiStencilState::default() => 1,
            DrawSdfR8TextRange { stencil, .. } if *stencil == UiStencilState::default() => 2,
            DrawCoverageRange { stencil, .. } if *stencil == UiStencilState::default() => 3,
            DrawVectorGlyphRange { stencil, .. } if *stencil == UiStencilState::default() => 4,
            _ => return None,
        })
    }
    let lens = |c: Cursor| [c.sdf, c.glyphs[0], c.glyphs[1], c.glyphs[2], c.glyphs[3]];
    let mut output = Vec::with_capacity(old.len() + part.len());
    let mut at = [0; 5];
    for (cmds, lo, hi, expected) in [
        (old, [0; 5], lens(first), lens(total)),
        (part, [0; 5], lens(added), lens(added)),
        (old, lens(last), lens(total), lens(total)),
    ] {
        let mut seen = [0; 5];
        for cmd in cmds {
            let k = stream(cmd)?;
            let (start, len) = cmd.instance_range()?;
            let end = (start + len) as usize;
            if start as usize != seen[k] {
                return None;
            }
            seen[k] = end;
            let n = end.min(hi[k]).saturating_sub((start as usize).max(lo[k])) as u32;
            if n == 0 {
                continue;
            }
            if let Some(prev) = output.last_mut()
                && stream(prev) == Some(k)
            {
                let (_, size) = prev.instance_range()?;
                *prev = prev.subrange(0, size + n);
            } else {
                output.push(cmd.rebased(at[k], n));
            }
            at[k] += n;
        }
        if seen != expected {
            return None;
        }
    }
    Some(output)
}

impl UniversalUiRuntime {
    fn replace_visible_group(
        &mut self,
        slot: Option<usize>,
        mut g: LayoutGroup,
        part: UiRenderPacket,
        hits: usize,
        layout: bool,
    ) -> bool {
        let boundary = slot.is_none_or(|s| self.bound.boundaries.contains_key(&s));
        let p = &mut self.last_packet;
        let old = g.last.access - g.first.access;
        let new = part.nodes.len();
        let presented = self.presented_pointer_frame.as_ref().filter(|f| {
            hits == 0
                && f.packet_generation == self.packet_generation
                && f.entries.len() == f.input_regions.len()
        });
        if !part.atlas_quads.is_empty()
            || !part.vector_vertices.is_empty()
            || !part.stencil_programs.is_empty()
            || !part.pointer_paints.is_empty()
            || !p.sdf_stencil_masks.is_empty()
            || !part.sdf_stencil_masks.is_empty()
            || (!boundary && !part.l10n_overflows.is_empty())
            || (!boundary && old.abs_diff(new) != 1)
            || (boundary && (old == 0 || new == 0 || p.nodes[g.node].id != part.nodes[0].id))
            || g.hit + old > presented.map_or(hits, |f| f.entries.len())
            || self.hit_entries.len() != hits + new
            || self.input_regions.len() != hits + new
            || part.accessibility_snapshot.nodes.len() != new
            || !part.virtual_targets.is_empty()
        {
            return false;
        }
        let Some(commands) = splice_draws(
            &p.commands,
            &part.commands,
            g.first,
            g.last,
            Cursor::at(p),
            Cursor::at(&part),
        ) else {
            return false;
        };
        // The parent of an isolated leaf is outside the emitted slice.
        // For a flex group the emitter already rebuilt its child links.
        if old == 0 || new == 0 {
            let Some(parent) = p.accessibility_snapshot.nodes.first_mut() else {
                return false;
            };
            let i = g.child_index;
            if Some(&parent.dom_id) != g.origin.parent.as_ref()
                || parent.children_ids.len() != parent.children_dom_ids.len()
                || i > parent.children_ids.len()
            {
                return false;
            }
            if old == 0 {
                let child = &part.accessibility_snapshot.nodes[0];
                parent.children_ids.insert(i, child.node_id);
                parent.children_dom_ids.insert(i, child.dom_id.clone());
            } else {
                if parent.children_dom_ids.get(i) != Some(&p.nodes[g.node].id) {
                    return false;
                }
                parent.children_dom_ids.remove(i);
                parent.children_ids.remove(i);
            }
        }
        let removed = &p.nodes[g.node..g.node + old];
        for hover in [
            &mut self.hovered_id,
            &mut self.human_hover_id,
            &mut self.agent_hover_id,
            &mut self.last_click_node,
        ] {
            if hover.as_ref().is_some_and(|id| {
                removed.iter().any(|n| &n.id == id) && !part.nodes.iter().any(|n| &n.id == id)
            }) {
                *hover = None;
            }
        }
        let mut end = g.first;
        end.access += new;
        end.tree += part.accessibility_tree.len();
        end.sdf += part.sdf_instances.len();
        p.sdf_instances
            .splice(g.first.sdf..g.last.sdf, part.sdf_instances);

        end.overflow += part.l10n_overflows.len();
        p.l10n_overflows
            .splice(g.first.overflow..g.last.overflow, part.l10n_overflows);
        p.commands = commands;
        for (i, n) in [
            part.msdf_glyphs.len(),
            part.sdf_r8_glyphs.len(),
            part.coverage_glyphs.len(),
            part.vector_glyphs.len(),
        ]
        .into_iter()
        .enumerate()
        {
            end.glyphs[i] += n;
        }
        p.msdf_glyphs
            .splice(g.first.glyphs[0]..g.last.glyphs[0], part.msdf_glyphs);
        p.sdf_r8_glyphs
            .splice(g.first.glyphs[1]..g.last.glyphs[1], part.sdf_r8_glyphs);
        p.coverage_glyphs
            .splice(g.first.glyphs[2]..g.last.glyphs[2], part.coverage_glyphs);
        p.vector_glyphs
            .splice(g.first.glyphs[3]..g.last.glyphs[3], part.vector_glyphs);
        p.nodes.splice(g.node..g.node + old, part.nodes);
        p.accessibility_snapshot.nodes.splice(
            g.first.access..g.last.access,
            part.accessibility_snapshot.nodes,
        );
        p.accessibility_tree
            .splice(g.first.tree..g.last.tree, part.accessibility_tree);
        if presented.is_some() {
            self.pending_hit_edit = Some((self.packet_generation, g.hit..g.hit + old));
        } else {
            let hit = self.hit_entries.split_off(hits);
            let input = self.input_regions.split_off(hits);
            self.hit_entries.splice(g.hit..g.hit + old, hit);
            self.input_regions.splice(g.hit..g.hit + old, input);
        }

        let Some(slot) = slot else {
            // The source patch has complete stream boundaries, including
            // the suffix. Restore edited slots from its fresh index below.
            self.bound.move_suffix(g.last, end);
            return self.finish_patch(layout);
        };
        // Independent spans stay valid if none of their offsets moved.
        // Discard any leaf fragments inside the re-emitted group itself.
        let shifted = end != g.last;
        for s in &mut self.bound.slots {
            if s.fragment
                .as_ref()
                .is_some_and(|f| f.index >= g.node && (shifted || f.index < g.node + old))
            {
                s.fragment = None;
            }
        }
        if shifted {
            self.bound.groups.retain(|_, other| other.node < g.node);
        }
        self.bound.starts.clear();
        g.last = end;
        self.bound.groups.insert(slot, g);
        self.finish_patch(layout)
    }

    pub(super) fn dismiss_absent_targets(&mut self, p: &mut UiRenderPacket) {
        let absent = |id: &str| !p.nodes.iter().any(|n| n.id == id);
        if self.focused_id.as_deref().is_some_and(absent) {
            self.focused_id = None;
            self.focus_ring_visible = false;
            self.active_ime_area = None;
            self.ime_event = None;
            self.ime_composition.clear();
            p.accessibility_snapshot.focused_id = None;
            p.accessibility_snapshot.focused_node_id = None;
        }
        if self.active_id.as_deref().is_some_and(absent) {
            self.active_id = None;
            self.pointer_capture = None;
            self.drag_number_edit = None;
            self.pointer_is_down = false;
        }
        for id in [
            &mut self.hovered_id,
            &mut self.human_hover_id,
            &mut self.agent_hover_id,
            &mut self.editor_drag_id,
            &mut self.last_click_node,
        ] {
            if id.as_deref().is_some_and(absent) {
                *id = None;
            }
        }
        if !self.active_tooltip.node_id.is_empty() && absent(&self.active_tooltip.node_id) {
            self.active_tooltip.reset();
        }
        if self
            .open_combo_box
            .as_ref()
            .is_some_and(|x| absent(&x.node_id))
        {
            self.open_combo_box = None;
        }
        if self
            .open_color_picker
            .as_ref()
            .is_some_and(|x| absent(&x.picker_id))
        {
            self.open_color_picker = None;
        }
        if self
            .open_context_menu
            .as_ref()
            .and_then(|x| x.target_node_id.as_deref())
            .is_some_and(absent)
        {
            self.open_context_menu = None;
        }
    }
}

// One retired set of paint arrays. It is reachable only across consecutive
// whole-document inversions of binary gates on otherwise static panels.
// Layout, frame metadata, input publication and renderer generations stay live.
pub(super) struct GateBatch {
    pub(super) generation: u64,
    pub(super) hits: Vec<(UiNodeSnapshot, HitStyle)>,
    pub(super) regions: Vec<bool>,
    nodes: Vec<UiNodeSnapshot>,
    instances: Vec<UiSdfInstance>,
    commands: Vec<UiPassCommand>,
    access: Vec<AccessibilityNode>,
    tree: Vec<UiAccessibilityNode>,
}

impl GateBatch {
    pub(super) fn ready(&self) -> bool {
        !self.nodes.is_empty()
            && self.nodes.len() == self.hits.len()
            && self.hits.len() == self.regions.len()
    }
}

impl UniversalUiRuntime {
    pub(super) fn can_exchange_batch(&self, inputs: Option<&dyn crate::UiViewInputs>) -> bool {
        let p = &self.last_packet;
        let layout = &self.persistent_layout;
        self.world_bindings.reverses_all_gates()
            && self.group_safe(inputs, true)
            && self.hovered_id.is_none()
            && self.human_hover_id.is_none()
            && self.agent_hover_id.is_none()
            && self.editor_drag_id.is_none()
            && self.last_vm_version == self.view_model.version
            && !p.guide_overlay.active
            && p.virtual_targets.is_empty()
            && p.input_diagnostics.is_empty()
            && p.sdf_stencil_masks.is_empty()
            && p.stencil_programs.is_empty()
            && p.atlas_quads.is_empty()
            && p.commands
                .iter()
                .all(|cmd| matches!(cmd, UiPassCommand::DrawSdfRange { .. }))
            && self.presented_pointer_frame.as_ref().is_none_or(|f| {
                f.packet_generation == self.packet_generation && f.entries.len() == p.nodes.len()
            })
            && layout.node_ids.values().all(|&id| {
                layout.taffy.get_node_context(id).is_some_and(|n| {
                    n.tag.eq_ignore_ascii_case("Panel")
                        && plain(n)
                        && n.attrs.get("src").is_none()
                        && n.style.overflow == UiOverflow::Visible
                })
            })
    }

    pub(super) fn retire_batch(&mut self) -> Box<GateBatch> {
        use std::mem::take;
        let p = &mut self.last_packet;
        Box::new(GateBatch {
            generation: self.packet_generation,
            hits: take(&mut self.hit_entries),
            regions: take(&mut self.input_regions),
            nodes: take(&mut p.nodes),
            instances: take(&mut p.sdf_instances),
            commands: take(&mut p.commands),
            access: take(&mut p.accessibility_snapshot.nodes),
            tree: take(&mut p.accessibility_tree),
        })
    }

    pub(super) fn restore_batch(&mut self, packet: &mut UiRenderPacket, old: Box<GateBatch>) {
        packet.nodes = old.nodes;
        packet.commands = old.commands;
        packet.sdf_instances = old.instances;
        for item in &mut packet.sdf_instances {
            item.mat_ctrl[1] = self.time_s;
        }
        packet.accessibility_snapshot.nodes = old.access;
        packet.accessibility_tree = old.tree;
        self.hit_entries = old.hits;
        self.input_regions = old.regions;
    }
}
