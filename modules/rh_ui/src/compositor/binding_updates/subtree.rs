//! Source replacement reuses the ordinary cascade, persistent Taffy tree and
//! packet splice. A failed proof falls through to a normal frame in the caller.
use super::*;

pub(in crate::compositor) struct SourcePatch<'a> {
    pub previous: &'a UiTemplateNode,
    pub path: &'a [usize], // child indices, innermost first
    pub sampled: Option<(u64, u64, usize)>,
}

impl Cursor {
    fn translated(self, from: Self, to: Self) -> Self {
        Self {
            access: self.access - from.access + to.access,
            sdf: self.sdf - from.sdf + to.sdf,
            tree: self.tree - from.tree + to.tree,
            overflow: self.overflow - from.overflow + to.overflow,
            glyphs: std::array::from_fn(|k| self.glyphs[k] - from.glyphs[k] + to.glyphs[k]),
        }
    }
}

fn visit<'a>(
    node: &'a UiTemplateNode,
    f: &mut impl FnMut(&'a UiTemplateNode) -> Option<()>,
) -> Option<()> {
    f(node)?;
    for c in &node.children {
        visit(c, f)?;
    }
    Some(())
}

impl UniversalUiRuntime {
    pub(in crate::compositor) fn patch_source_tree(&mut self, edit: SourcePatch<'_>) -> bool {
        let layout = &self.persistent_layout;
        let p = &self.last_packet;
        if edit.path.is_empty()
            || edit.sampled.is_none()
            || edit.sampled != self.world_bindings.sampled_revision()
            || !self.group_safe(None, true)
            || self.pending_hit_edit.is_some()
            || !layout.is_valid_for(
                self.env.viewport_w,
                self.env.viewport_h,
                self.dpi_scale,
                self.ui_state_epoch,
            )
            || self.bound.starts.len() != p.nodes.len()
            || layout.node_ids.len() != p.nodes.len()
            || p.accessibility_snapshot.nodes.len() != p.nodes.len()
            || !p.input_diagnostics.is_empty()
            || !p.virtual_targets.is_empty()
            || !self.scrollbar_hits.is_empty()
            || !self.frame_synth_nodes.is_empty()
            || !p.atlas_quads.is_empty()
            || !p.vector_vertices.is_empty()
            || !p.stencil_programs.is_empty()
            || !p.sdf_stencil_masks.is_empty()
            || p.retainer_stats.redrawn_this_frame != 0
            || p.retainer_stats.cached_reused_this_frame != 0
        {
            return false;
        }
        let mut layout = std::mem::take(&mut self.persistent_layout);
        let ok = self.rebuild_branch(&mut layout, edit);
        self.persistent_layout = layout;
        ok.is_some()
    }

    fn rebuild_branch(
        &mut self,
        layout: &mut PersistentTaffyLayout,
        edit: SourcePatch<'_>,
    ) -> Option<()> {
        let template = self.template.clone()?;
        let mut node = template.as_ref();
        let mut old = edit.previous;
        let root = layout.root_id?;
        let tree = &layout.taffy;
        let mut ancestors = Vec::with_capacity(edit.path.len());
        let mut parent_style = None;

        let mut target = root;
        for &index in edit.path.iter().rev() {
            let parent = tree.get_node_context(target)?;
            if !parent.tag.eq_ignore_ascii_case("Panel")
                || !plain(parent)
                || parent.layout_slot.is_some()
                || parent.on_click.is_some()
                || !node.variant_overrides.is_empty()
                || node.id != parent.node_id
            {
                return None;
            }
            ancestors.push(StyleNodeContext {
                id: parent.node_id.clone(),
                tag: parent.tag.clone(),
                classes: parent.classes.clone(),
                attrs: parent.attrs.clone(),
                pseudo: self.node_pseudo(&parent.node_id, &parent.attrs),
            });
            parent_style = Some(parent.style.clone());
            node = node.children.get(index)?;
            old = old.children.get(index)?;
            let next = *layout.node_ids.get(old.id.as_str())?;
            if tree.parent(next) != Some(target) {
                return None;
            }
            target = next;
        }
        if old.id != node.id {
            return None;
        }
        let z = tree.get_node_context(target)?.style.z_index;
        let absolute = tree.style(target).ok()?.position == tf::Position::Absolute;
        let p = &self.last_packet;
        let start = p.nodes.iter().position(|v| v.id == node.id)?;
        let parent = &ancestors.last()?.id;
        let parent_node = p.nodes[..start].iter().rev().find(|v| &v.id == parent)?;
        let [x, y, ..] = parent_node.layout_rect?;
        let origin = PaintOrigin {
            parent: Some(parent.clone()),
            x,
            y,
            clip: p.nodes[start].clip_rect,
            xf: Mat4 {
                cols: parent_node.world_transform,
            },
        };
        let mut prior = HashSet::new();
        visit(old, &mut |n| {
            let ctx = tree.get_node_context(*layout.node_ids.get(n.id.as_str())?)?;
            (simple_surface(ctx) && prior.insert(n.id.as_str())).then_some(())
        })?;
        let stop = start + prior.len();
        if !p
            .nodes
            .get(start..stop)?
            .iter()
            .all(|v| prior.contains(v.id.as_str()))
        {
            return None;
        }
        let mut next = HashSet::new();
        // Cross-branch ids were rejected before installation.
        visit(node, &mut |n| {
            (next.insert(n.id.as_str())
                && n.screen_marker.is_none()
                && n.condition_expr.is_none()
                && ["Panel", "Button", "Text", "ProgressBar", "ProgressRing"]
                    .iter()
                    .any(|t| n.tag.eq_ignore_ascii_case(t)))
            .then_some(())
        })?;
        let first = self.bound.starts[start];
        let last = self
            .bound
            .starts
            .get(stop)
            .copied()
            .unwrap_or_else(|| Cursor::at(p));
        if first.access != start || last.access != stop {
            return None;
        }
        let g = LayoutGroup {
            root: target,
            origin,
            first,
            last,
            node: start,
            hit: start,
            child_index: 0,
            placement: [0.; 2],
        };
        let mut saved = std::mem::take(&mut self.bound);
        self.bound.reset(self.world_bindings.len());
        self.frame_style_cache_hits = 0;
        load_stage!("sync");
        let mut diagnostics = Vec::new();
        let rebuilt = self.build_taffy_subtree_rec(
            layout,
            &mut None,
            node,
            &mut ancestors,
            &HashMap::new(),
            parent_style.as_ref(),
            &mut 0,
            &mut 0,
            None,
            &mut diagnostics,
        )?;
        if rebuilt != target
            || !diagnostics.is_empty()
            || layout.taffy.get_node_context(target)?.style.z_index != z
            || self.has_active_motion_nodes
            || self.has_active_time_effects
        {
            return None;
        }
        for id in prior.difference(&next) {
            let nid = layout.node_ids.remove(*id)?;
            layout.last_measure_sigs.remove(&nid);
            layout.taffy.remove(nid).ok()?;
        }
        let tree = &mut layout.taffy;
        visit(node, &mut |n| {
            let id = *layout.node_ids.get(n.id.as_str())?;
            if !simple_surface(tree.get_node_context(id)?) {
                return None;
            }
            for c in &n.children {
                if tree.parent(*layout.node_ids.get(c.id.as_str())?) != Some(id) {
                    return None;
                }
            }
            Some(())
        })?;
        load_stage!("tree");
        self.solve_source_layout(tree, root, target, absolute)?;
        load_stage!("layout");
        #[cfg(feature = "dev-tools")]
        self.inspector.before_emit();
        self.bound.record_packet();
        let hits = self.hit_entries.len();
        let part = self.emit_fragment_from(tree, target, &g.origin, None);
        if part.nodes.len() != next.len() || self.bound.starts.len() != next.len() {
            return None;
        }
        let mut delta = std::mem::take(&mut self.bound);
        let zero = Cursor::default();
        saved.starts.splice(
            start..stop,
            delta.starts.drain(..).map(|c| c.translated(zero, first)),
        );
        self.bound = saved;
        if !self.replace_visible_group(None, g, part, hits, true) {
            return None;
        }
        // The old program and the new program assign contiguous slots in DOM order.
        // The equal target count preserves every slot outside the replacement.
        for (index, mut slot) in delta.slots.into_iter().enumerate() {
            if slot.node.is_none() {
                continue;
            }
            if let Some(f) = slot.fragment.as_mut() {
                // Hits were appended to the live arrays, unlike packet streams.
                f.hit -= hits;
                f.translate(zero, first);
            }
            self.bound.slots[index] = slot;
            self.bound.groups.remove(&index);
            self.bound.boundaries.remove(&index);
        }
        self.last_packet.msdf_atlas_dim = self.atlas.width;
        load_stage!("emit");
        Some(())
    }
}

impl UniversalUiRuntime {
    fn solve_source_layout(
        &mut self,
        tree: &mut tf::TaffyTree<LayoutNodeContext>,
        root: tf::NodeId,
        target: tf::NodeId,
        was_absolute: bool,
    ) -> Option<()> {
        use taffy::TraversePartialTree;
        let parent = tree.parent(target)?;
        if was_absolute
            && tree.style(target).ok()?.position == tf::Position::Absolute
            && tree.style(parent).ok()?.display == tf::Display::Flex
        {
            // Out-of-flow children depend on their containing block, not the
            // flex lines. Give Taffy one real child and the resolved parent box
            // so it handles both insets, percentages, margins and alignment.
            let before = *tree.layout(parent).ok()?;
            let mut style = tree.style(parent).ok()?.clone();
            style.size = before.size.map(tf::Dimension::Length);
            style.min_size = style.size;
            style.max_size = style.size;
            style.padding = before.padding.map(tf::LengthPercentage::Length);
            let index = tree.child_ids(parent).position(|id| id == target)?;
            tree.remove_child_at_index(parent, index).ok()?;
            let shell = tree.new_with_children(style, &[target]).ok()?;
            tree.compute_layout_with_measure(
                shell,
                before.size.map(tf::AvailableSpace::Definite),
                extensions::measure_text(&self.atlas, self.dpi_scale),
            )
            .ok()?;
            let after = *tree.layout(shell).ok()?;
            tree.remove(shell).ok()?;
            tree.insert_child_at_index(parent, index, target).ok()?;
            // Ancestors remain dirty for the next real reflow. No other child
            // was measured or placed in this solve.
            if before.size != after.size
                || before.padding != after.padding
                || before.border != after.border
            {
                return None;
            }
            #[cfg(feature = "dev-tools")]
            {
                self.inspector.isolated_layout = true;
            }
            return Some(());
        }
        // In-flow changes can reach siblings. Taffy caches the clean branches.
        // Decline the draw splice if anything outside moved or resized.
        let mut exterior = Vec::new();
        let mut child = target;
        while let Some(id) = tree.parent(child) {
            for peer in std::iter::once(id).chain(tree.child_ids(id).filter(|&n| n != child)) {
                exterior.push((peer, *tree.layout(peer).ok()?));
            }
            child = id;
        }
        tree.compute_layout_with_measure(
            root,
            tf::Size {
                width: tf::AvailableSpace::Definite(self.env.viewport_w),
                height: tf::AvailableSpace::Definite(self.env.viewport_h),
            },
            extensions::measure_text(&self.atlas, self.dpi_scale),
        )
        .ok()?;
        for (id, before) in exterior {
            let after = tree.layout(id).ok()?;
            if after.location != before.location
                || after.size != before.size
                || after.padding != before.padding
                || after.border != before.border
            {
                return None;
            }
        }
        Some(())
    }
}

impl Fragment {
    fn translate(&mut self, from: Cursor, to: Cursor) {
        fn shift(r: &mut std::ops::Range<usize>, from: usize, to: usize) {
            *r = r.start - from + to..r.end - from + to;
        }
        self.sdf = self.sdf - from.sdf + to.sdf;
        self.access = self.access - from.access + to.access;
        self.index = self.index - from.access + to.access;
        self.hit = self.hit - from.access + to.access;
        shift(&mut self.tree, from.tree, to.tree);
        if let Some(t) = self.text.as_mut() {
            for (k, r) in t.glyphs.iter_mut().enumerate() {
                shift(r, from.glyphs[k], to.glyphs[k]);
            }
            shift(&mut t.overflow, from.overflow, to.overflow);
        }
    }
}

impl BoundNodes {
    pub(super) fn move_suffix(&mut self, from: Cursor, to: Cursor) {
        if from == to {
            return;
        }
        for c in &mut self.starts[to.access..] {
            *c = c.translated(from, to);
        }
        for slot in &mut self.slots {
            if let Some(f) = &mut slot.fragment
                && f.index >= from.access
            {
                f.translate(from, to);
            }
        }
        for g in self.groups.values_mut().filter(|g| g.node >= from.access) {
            g.first = g.first.translated(from, to);
            g.last = g.last.translated(from, to);
            g.node = g.node - from.access + to.access;
            g.hit = g.hit - from.access + to.access;
        }
    }
}
