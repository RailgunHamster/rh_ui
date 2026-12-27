use super::*;

impl UniversalUiRuntime {
    pub(super) fn node_pseudo(
        &self,
        id: &str,
        eff_attrs: &HashMap<String, String>,
    ) -> NodePseudoState {
        NodePseudoState {
            hover: self.human_hover_id.as_deref() == Some(id)
                || self.agent_hover_id.as_deref() == Some(id)
                || self.hovered_id.as_deref() == Some(id),
            active: self.active_id.as_deref() == Some(id),
            focus: self.focused_id.as_deref() == Some(id),
            disabled: eff_attrs
                .get("disabled")
                .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
                .unwrap_or(false),
            selected: eff_attrs
                .get("selected")
                .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
                .unwrap_or_else(|| {
                    eff_attrs
                        .get("state")
                        .is_some_and(|s| s.eq_ignore_ascii_case("selected"))
                }),
            checked: eff_attrs
                .get("checked")
                .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
                .unwrap_or_else(|| {
                    eff_attrs
                        .get("state")
                        .is_some_and(|s| s.eq_ignore_ascii_case("checked"))
                }),
        }
    }

    pub(super) fn hash_style_ctx<H: Hasher>(&self, ctx: &StyleNodeContext, h: &mut H) {
        ctx.tag.hash(h);
        if self.stylesheet.rules_by_id.contains_key(&ctx.id) {
            ctx.id.hash(h);
        }
        ctx.classes.hash(h);
        let pbits: u8 = (u8::from(ctx.pseudo.hover))
            | (u8::from(ctx.pseudo.active) << 1)
            | (u8::from(ctx.pseudo.focus) << 2)
            | (u8::from(ctx.pseudo.disabled) << 3)
            | (u8::from(ctx.pseudo.selected) << 4)
            | (u8::from(ctx.pseudo.checked) << 5);
        pbits.hash(h);
        let mut attr_mix = 0u64;
        for (k, v) in &ctx.attrs {
            let mut ah = std::collections::hash_map::DefaultHasher::new();
            k.hash(&mut ah);
            v.hash(&mut ah);
            attr_mix = attr_mix.wrapping_add(ah.finish());
        }
        attr_mix.hash(h);
        ctx.attrs.len().hash(h);
    }

    pub(super) fn resolve_style_cached(
        &mut self,
        ancestors: &[StyleNodeContext],
        node: &StyleNodeContext,
        inline_style: Option<&str>,
        plan: Option<&crate::style::prepared::InlinePlan>,
    ) -> UiComputedStyle {
        if let Some(plan) = plan {
            // A prepared inline program already shares all static values. Resolve
            // selectors first, then replay author order, then apply VM overrides.
            let mut style = if self.stylesheet.rules.is_empty() {
                UiComputedStyle::default()
            } else {
                self.resolve_style_cached(ancestors, node, None, None)
            };
            plan.apply(&self.stylesheet, &self.env, &mut style);
            if let Some(extra) = inline_style {
                self.stylesheet.apply_inline(&mut style, extra, &self.env);
            }
            return style;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        ancestors.len().hash(&mut h);
        for anc in ancestors {
            self.hash_style_ctx(anc, &mut h);
        }
        self.hash_style_ctx(node, &mut h);
        inline_style.hash(&mut h);
        let key = h.finish();
        if let Some(cached) = self.style_cache.get(&key) {
            self.frame_style_cache_hits += 1;
            return cached.clone();
        }
        let mut _matched_hash = 0u64;
        let style = self.stylesheet.resolve_style_with_context_scratch(
            ancestors,
            node,
            inline_style,
            &self.env,
            &mut self.style_scratch_candidates,
            &mut self.style_scratch_matched,
            &mut _matched_hash,
        );
        if self.style_cache.len() < 1024 {
            self.style_cache.insert(key, style.clone());
        }
        style
    }

    pub(super) fn apply_paint_only_vm_updates(
        &self,
        node: &UiTemplateNode,
        affected: &HashMap<String, VmDirtyClass>,
        persistent: &mut PersistentTaffyLayout,
    ) {
        let world = self.world_bindings.output(node);
        if world.is_some() || affected.contains_key(&node.id) {
            if let Some(&nid) = persistent.node_ids.get(node.id.as_str()) {
                if let Some(ctx) = persistent.taffy.get_node_context_mut(nid) {
                    if let Some(out) = world {
                        out.apply(&mut ctx.style);
                    }
                    for (prop, expr) in &node.bindings {
                        let val = node
                            .compiled_bindings
                            .get(prop)
                            .and_then(|ce| ce.eval_float(&self.view_model))
                            .or_else(|| self.view_model.eval_float(expr));
                        match prop.as_str() {
                            "ring-fill" | "value" | "progress" => {
                                if let Some(v) = val {
                                    ctx.style.ring_fill = v.clamp(0.0, 1.0);
                                }
                            }
                            "emissive" => {
                                if let Some(v) = val {
                                    ctx.style.emissive = v.max(0.0);
                                }
                            }
                            "opacity" => {
                                if let Some(v) = val {
                                    ctx.style.opacity = v.clamp(0.0, 1.0);
                                }
                            }
                            "mat-param0" => {
                                if let Some(v) = val {
                                    ctx.style.material_params[0] = v;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        for ch in &node.children {
            self.apply_paint_only_vm_updates(ch, affected, persistent);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_taffy_subtree_rec(
        &mut self,
        persistent: &mut PersistentTaffyLayout,
        seen_ids: &mut Option<HashSet<tf::NodeId>>,
        node: &UiTemplateNode,
        ancestors: &mut Vec<StyleNodeContext>,
        active_overrides: &HashMap<String, EffectiveNodeOverride>,
        parent_style: Option<&UiComputedStyle>,
        total_vrows: &mut u32,
        inst_vrows: &mut u32,
        inputs: Option<&dyn crate::UiViewInputs>,
        diagnostics: &mut Vec<crate::UiInputDiagnostic>,
    ) -> Option<tf::NodeId> {
        #[cfg(feature = "dev-tools")]
        if self.inspector.enabled {
            self.inspector.rebuilt_nodes += 1;
        }
        let absent = self.world_bindings.output(node).is_some_and(|o| !o.visible);
        // Retain a previously materialized branch, never walk a cold hidden
        // subtree to populate the cache. Keep the existing root leaf fast path.
        if absent
            && !node.children.is_empty()
            && !persistent.node_ids.contains_key(node.id.as_str())
        {
            return None;
        }
        let branch = !ancestors.is_empty()
            && node.world_slot.is_some_and(|slot| {
                self.world_bindings.structural(slot as usize)
                    && binding_updates::passive_branch(node)
            });
        if absent
            && !branch
            && !(ancestors.len() == 1
                && node
                    .world_slot
                    .is_some_and(|i| self.world_bindings.local_if(i as usize)))
        {
            return None;
        }
        if let Some(ref cond) = node.condition_expr {
            let pass = node.compiled_condition.as_ref().map_or_else(
                || self.view_model.eval_bool(cond),
                |ce| ce.eval_bool(&self.view_model),
            );
            if !pass {
                return None;
            }
        }
        let node_ovr = node
            .name
            .as_ref()
            .and_then(|n| active_overrides.get(n))
            .or_else(|| active_overrides.get(&node.id));
        if node_ovr.and_then(|o| o.visible) == Some(false) {
            return None;
        }

        let mut eff_attrs = node.attrs.clone();
        let mut eff_classes = node.classes.clone();
        let mut ovr_changed_asset = false;
        if let Some(ovr) = node_ovr {
            for (k, v) in &ovr.attrs {
                if matches!(k.as_str(), "src" | "asset" | "loc-asset") {
                    ovr_changed_asset = true;
                }
                eff_attrs.insert(k.clone(), v.clone());
            }
            if !ovr.motion_inputs.is_empty() {
                let encoded: String = ovr
                    .motion_inputs
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                eff_attrs.insert("__motion_inputs".into(), encoded);
            }
        }
        let plan = node.style_plan.as_deref().filter(|p| p.current(node));
        let mut eff_inline_style = if plan.is_none() {
            node.inline_style.clone()
        } else {
            None
        };
        // Device-specific edits are sparse. Unspecified properties still inherit
        // the shared inline style, the theme and ordinary RHSS media rules.
        let orientation_style = if self.env.viewport_h > self.env.viewport_w {
            "style-portrait"
        } else {
            "style-landscape"
        };
        if plan.is_none()
            && let Some(extra) = node.attrs.get(orientation_style)
        {
            let style = eff_inline_style.get_or_insert_with(String::new);
            style.push(';');
            style.push_str(extra);
        }
        for (prop, expr) in &node.bindings {
            match prop.as_str() {
                "style" => {
                    if let Some(sv) = self.view_model.strings.get(expr) {
                        let s = sv.trim();
                        if !s.is_empty() {
                            eff_inline_style = Some(match eff_inline_style {
                                Some(base) if !base.is_empty() => format!("{base}; {s}"),
                                _ => s.to_string(),
                            });
                        }
                    }
                }
                "disabled" | "selected" | "checked" => {
                    let b = self.view_model.eval_bool(expr);
                    eff_attrs.insert(prop.clone(), if b { "true" } else { "false" }.to_string());
                }
                "class" => {
                    if let Some(extra) = self.view_model.strings.get(expr) {
                        for tok in extra.split_whitespace() {
                            if !eff_classes.iter().any(|c| c == tok) {
                                eff_classes.push(tok.to_string());
                            }
                        }
                    }
                }
                other
                    if node.attrs.contains_key(other)
                        || matches!(
                            other,
                            "state" | "tone" | "size" | "src" | "asset" | "text" | "loc-key"
                        ) =>
                {
                    if let Some(sv) = self.view_model.strings.get(expr) {
                        eff_attrs.insert(other.to_string(), sv.clone());
                    } else if let Some(&bv) = self.view_model.bools.get(expr) {
                        eff_attrs.insert(
                            other.to_string(),
                            if bv { "true" } else { "false" }.to_string(),
                        );
                    }
                }
                _ => {}
            }
        }

        let pseudo = if plan.is_some()
            && self.stylesheet.rules.is_empty()
            && node.variant_overrides.is_empty()
        {
            NodePseudoState::default()
        } else {
            self.node_pseudo(&node.id, &eff_attrs)
        };
        let node_ctx = StyleNodeContext {
            tag: node.tag.clone(),
            id: node.id.clone(),
            classes: eff_classes,
            pseudo,
            attrs: eff_attrs,
        };
        let mut style =
            self.resolve_style_cached(ancestors, &node_ctx, eff_inline_style.as_deref(), plan);
        if let Some(ps) = parent_style {
            style.inherit_typography_from(ps);
        }
        // Automatic RTL mirroring when active locale is RTL (honoring explicit `direction: ltr` & `rtl-flip: false`!)
        let eff_rtl = match style.direction_explicit {
            Some(v) => v,
            None => self.force_rtl || style.rtl,
        };
        style.rtl = eff_rtl;
        if eff_rtl && style.rtl_flip != Some(false) {
            if style.flex_direction == "row" {
                style.flex_direction = std::borrow::Cow::Borrowed("row-reverse");
            } else if style.flex_direction == "row-reverse" {
                style.flex_direction = std::borrow::Cow::Borrowed("row");
            }
            if style.text_align == "left" {
                style.text_align = std::borrow::Cow::Borrowed("right");
            } else if style.text_align == "right" {
                style.text_align = std::borrow::Cow::Borrowed("left");
            }
            style.padding.swap(1, 3);
            style.margin.swap(1, 3);
            style.inset.swap(1, 3);
        }
        // Apply declarative `.rhui` attribute overrides for UI 2.0 (`UI2-02` stencil, `UI2-04` font-render, `UI2-05` custom multi-texture material)
        // An aria label or an input handler alone should not trigger 19
        // rendering attribute lookups. Keep precedence independent of key order.
        if node.attrs.keys().any(|key| {
            matches!(
                key.as_str(),
                "stencil-op" | "stencil-ref" | "color-write" | "font-render" | "ui-material"
            ) || key.starts_with("mat-")
                || key.starts_with("material-")
        }) {
            if let Some(op_s) = node.attrs.get("stencil-op") {
                style.stencil_op = parse_stencil_op(op_s);
            }
            if let Some(ref_s) = node.attrs.get("stencil-ref") {
                if let Ok(v) = ref_s.trim().parse::<u32>() {
                    style.stencil_ref = v.min(255) as u8;
                }
            }
            if let Some(cw_s) = node.attrs.get("color-write") {
                let low = cw_s.trim().to_ascii_lowercase();
                style.color_write = !matches!(low.as_str(), "false" | "0" | "none" | "off");
            }
            if let Some(fr_s) = node.attrs.get("font-render") {
                let low = fr_s.trim().to_ascii_lowercase();
                style.font_render = match low.as_str() {
                    "sdf-r8" | "sdf" | "r8-sdf" | "r8" => UiFontRenderMode::SdfR8,
                    "msdf" => UiFontRenderMode::Msdf,
                    "coverage" | "hinted" => UiFontRenderMode::Coverage,
                    _ => UiFontRenderMode::Auto,
                };
            }
            if let Some(mat_s) = node.attrs.get("ui-material") {
                let trimmed = mat_s.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("none") {
                    style.ui_material = Some(trimmed.to_string());
                }
            }
            // Slot names are fixed. Avoid twelve formatting allocations per node.
            const TEXTURES: [(&str, &str); 6] = [
                ("mat-tex0", "material-tex0"),
                ("mat-tex1", "material-tex1"),
                ("mat-tex2", "material-tex2"),
                ("mat-tex3", "material-tex3"),
                ("mat-tex4", "material-tex4"),
                ("mat-tex5", "material-tex5"),
            ];
            for (slot_i, (short, long)) in TEXTURES.into_iter().enumerate() {
                if let Some(tv) = node.attrs.get(short).or_else(|| node.attrs.get(long)) {
                    let t = tv.trim();
                    if !t.is_empty() {
                        style.material_textures[slot_i] = Some(t.to_string());
                    }
                }
            }
            if let Some(mp_s) = node
                .attrs
                .get("mat-params")
                .or_else(|| node.attrs.get("material-params"))
            {
                for (i, tok) in mp_s
                    .split(|c: char| c == ',' || c.is_ascii_whitespace())
                    .filter(|t| !t.is_empty())
                    .enumerate()
                {
                    if i < 8 {
                        if let Ok(v) = tok.parse::<f32>() {
                            style.material_params[i] = v;
                        }
                    }
                }
            }
        }
        if let Some(anim) = style.animation.clone() {
            if self
                .stylesheet
                .sample_keyframe_animation(&anim, self.time_s, &mut style)
            {
                self.has_active_time_effects = true;
            }
        }

        // Apply reactive `:prop="Vm.X"` bindings!
        for (prop, expr) in &node.bindings {
            let eval_num = || {
                node.compiled_bindings
                    .get(prop)
                    .and_then(|ce| ce.eval_float(&self.view_model))
                    .or_else(|| self.view_model.eval_float(expr))
            };
            match prop.as_str() {
                "ring-fill" | "value" => {
                    if let Some(v) = eval_num() {
                        style.ring_fill = v.clamp(0.0, 1.0);
                    }
                }
                "width-pct" => {
                    if let Some(v) = eval_num() {
                        style.width = crate::style::UiLength::Percent(v.clamp(0.0, 100.0));
                    }
                }
                // Pan and zoom can change layout without reparsing the document.
                "left-px" | "top-px" | "width-px" | "height-px" => {
                    use crate::style::UiLength::Px;
                    if let Some(v) = eval_num().filter(|v| v.is_finite()) {
                        match prop.as_str() {
                            "left-px" => style.inset[3] = Px(v),
                            "top-px" => style.inset[0] = Px(v),
                            "width-px" => style.width = Px(v.max(0.)),
                            _ => style.height = Px(v.max(0.)),
                        }
                    }
                }
                "emissive" => {
                    if let Some(v) = eval_num() {
                        style.emissive = v.max(0.0);
                    }
                }
                "opacity" => {
                    if let Some(v) = eval_num() {
                        style.opacity = v.clamp(0.0, 1.0);
                    }
                }
                "mat-param0" => {
                    if let Some(v) = eval_num() {
                        style.material_params[0] = v;
                    }
                }
                _ => {}
            }
        }

        if let Some(out) = self.world_bindings.output(node) {
            out.apply(&mut style);
        }
        use crate::style::{UiLength, UiPosition};
        if absent
            && !branch
            && (style.position != UiPosition::Absolute
                || !matches!(
                    (style.width, style.height),
                    (UiLength::Px(_), UiLength::Px(_))
                ))
        {
            return None;
        }
        if style.display == UiDisplay::None {
            return None;
        }
        if node.tag.eq_ignore_ascii_case("NodeTemplate")
            || node.tag.eq_ignore_ascii_case("GraphNodeTemplate")
            || node.tag.eq_ignore_ascii_case("CellTemplate")
            || node.tag.eq_ignore_ascii_case("RowTemplate")
        {
            return None;
        }

        let mut screen_anchor = None;
        if let Some(marker) = &node.screen_marker {
            match marker.project(inputs, [self.env.viewport_w, self.env.viewport_h]) {
                Ok(Some(position)) => screen_anchor = Some(position),
                Ok(None) => return None,
                Err(reason) => {
                    diagnostics.push(crate::UiInputDiagnostic {
                        node: node.id.clone(),
                        entity: marker.entity,
                        generation: marker.generation,
                        view: "current".into(),
                        input: "instance.model".into(),
                        reason: reason.into(),
                        fallback: if marker.fallback_to_layout {
                            "layout"
                        } else {
                            "hide"
                        }
                        .into(),
                    });
                    if !marker.fallback_to_layout {
                        return None;
                    }
                }
            }
        } else if node.space == UiPanelSpace::WorldPanel3D {
            let [x, y, z] = node.world_pos;
            screen_anchor = Some(
                crate::scene_inputs::project_world(
                    inputs?,
                    [self.env.viewport_w, self.env.viewport_h],
                    crate::math::Vec4::new(x, y, z, 1.0),
                )
                .ok()??,
            );
        }

        let mark = self.bound.mark();
        let mut child_ids = Vec::with_capacity(node.children.len().min(8192));
        let mut virtual_sub_offset_y = 0.0f32;

        let mut next_overrides_owned: Option<HashMap<String, EffectiveNodeOverride>> = None;
        if !node.variant_overrides.is_empty() {
            let mut merged = active_overrides.clone();
            for rule in &node.variant_overrides {
                let (sel, _, _) = parse_selector_segment(&rule.match_selector);
                if sel.matches_ctx(&node_ctx) {
                    let entry = merged.entry(rule.target_name.clone()).or_default();
                    for (k, v) in &rule.attrs {
                        entry.attrs.insert(k.clone(), v.clone());
                    }
                    if rule.text.is_some() {
                        entry.text = rule.text.clone();
                    }
                    if rule.loc_key.is_some() {
                        entry.loc_key = rule.loc_key.clone();
                    }
                    if rule.visible.is_some() {
                        entry.visible = rule.visible;
                    }
                    if let Some(ref mi) = rule.motion_input {
                        entry.motion_inputs.push(mi.clone());
                    }
                }
            }
            next_overrides_owned = Some(merged);
        }
        let child_overrides = next_overrides_owned.as_ref().unwrap_or(active_overrides);

        // Use one selector stack for the walk. Pop before resolving the current
        // node's own depth-dependent behavior, including detached if branches.
        ancestors.push(node_ctx);
        // VirtualList: ONLY instantiate visible window + 2 overscan rows (even for 10,000+ rows!)
        if node.tag.eq_ignore_ascii_case("VirtualList") {
            let count_key = node
                .attrs
                .get("source")
                .map(String::as_str)
                .unwrap_or("Vm.Items")
                .to_string();
            let count = self
                .view_model
                .lists
                .get(&count_key)
                .map(|v| v.len())
                .or_else(|| self.view_model.list_counts.get(&count_key).copied())
                .or_else(|| {
                    node.attrs
                        .get("item-count")
                        .and_then(|s| s.parse::<usize>().ok())
                })
                .unwrap_or(0);
            let item_h = node
                .attrs
                .get("item-height")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(32.0)
                .max(12.0);
            let view_h = match style.height {
                crate::style::UiLength::Px(h) => h,
                _ => 320.0,
            };
            let max_scroll = ((count as f32 * item_h) - view_h).max(0.0);
            let scroll_y = self
                .scroll_offsets
                .get(&node.id)
                .copied()
                .unwrap_or(0.0)
                .clamp(0.0, max_scroll);
            virtual_sub_offset_y = -(scroll_y % item_h);
            let first_vis = ((scroll_y / item_h).floor() as usize).min(count);
            let vis_cnt = ((view_h / item_h).ceil() as usize + 2).min(48);
            let end_vis = (first_vis + vis_cnt).min(count);
            *total_vrows += count as u32;

            let explicit_tpl = node.attrs.get("row-template").cloned();
            for row_idx in first_vis..end_vis {
                *inst_vrows += 1;
                let row_id = format!("{}_row_{}", node.id, row_idx);
                let row_ctx_sel = StyleNodeContext {
                    tag: "VirtualRow".into(),
                    id: row_id.clone(),
                    classes: vec!["virtual-row".to_string()],
                    pseudo: NodePseudoState::default(),
                    attrs: HashMap::new(),
                };
                let mut row_style = self.resolve_style_cached(ancestors, &row_ctx_sel, None, None);
                row_style.inherit_typography_from(&style);
                row_style.height = crate::style::UiLength::Px(item_h - 2.0);
                row_style.width = crate::style::UiLength::Percent(100.0);
                if row_style.background_color[3] <= 0.01 {
                    row_style.background_color = if row_idx % 2 == 0 {
                        [0.10, 0.13, 0.18, 0.92]
                    } else {
                        [0.13, 0.17, 0.23, 0.92]
                    };
                }
                let item_val = self
                    .view_model
                    .lists
                    .get(&count_key)
                    .and_then(|v| v.get(row_idx))
                    .map(String::as_str);
                let text = match (&explicit_tpl, item_val) {
                    (Some(tpl), Some(it)) => tpl
                        .replace("{{item}}", it)
                        .replace("{{index}}", &format!("{row_idx:05}")),
                    (Some(tpl), None) => tpl.replace("{{index}}", &format!("{row_idx:05}")),
                    (None, Some(it)) => it.to_string(),
                    (None, None) => format!("Row #{row_idx:05} · 哨站日志记录"),
                };
                let list_gid = node.guide_id.as_deref().unwrap_or(&node.id);
                let row_ctx = LayoutNodeContext {
                    world_slot: None,
                    layout_slot: None,
                    screen_anchor: None,
                    node_id: format!("{}_row_{}", node.id, row_idx),
                    tag: "VirtualRow".into(),
                    classes: vec!["virtual-row".into()],
                    text: Some(text),
                    resolved_asset: None,
                    style: row_style.clone(),
                    on_click: node.on_click.as_ref().map(|c| format!("{c}:{row_idx}")),
                    attrs: HashMap::new(),
                    space: UiPanelSpace::ScreenHud2D,
                    world_mode: WorldPanel3dMode::Overlay,
                    world_pos: [0.0; 3],
                    world_size: [1.0; 2],
                    guide_id: Some(format!("{list_gid}.row_{row_idx}")),
                    details: Some(Box::new(LayoutDetails {
                        guide_i18n_key: Some(format!("vlist.{list_gid}.row")),
                        text_en: Some(format!("Row #{row_idx:05}")),
                        reveal_chain: node.reveal_chain.clone(),
                        ..Default::default()
                    })),
                    virtual_sub_offset_y: 0.0,
                };
                if let Some(rnid) = persistent.upsert_node(
                    &row_id,
                    row_style.to_taffy_style(),
                    row_ctx,
                    &[],
                    seen_ids,
                ) {
                    child_ids.push(rnid);
                }
            }
        } else if node.tag.eq_ignore_ascii_case("VirtualTreeDataGrid")
            || node.tag.eq_ignore_ascii_case("TreeDataGrid")
        {
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(320.0);
            }
            if matches!(style.width, crate::style::UiLength::Auto) {
                style.width = crate::style::UiLength::Percent(100.0);
            }
            style.overflow = UiOverflow::Hidden;
        } else if node.tag.eq_ignore_ascii_case("NodeGraphCanvas")
            || node.tag.eq_ignore_ascii_case("TimelineCanvas")
        {
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(240.0);
            }
            if matches!(style.width, crate::style::UiLength::Auto) {
                style.width = crate::style::UiLength::Percent(100.0);
            }
            style.overflow = UiOverflow::Hidden;
        } else if node.tag.eq_ignore_ascii_case("CurveEditor") {
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(200.0);
            }
            if matches!(style.width, crate::style::UiLength::Auto) {
                style.width = crate::style::UiLength::Percent(100.0);
            }
            style.overflow = UiOverflow::Hidden;
        } else if node.tag.eq_ignore_ascii_case("UiStageCanvas") {
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Percent(100.0);
            }
            if matches!(style.width, crate::style::UiLength::Auto) {
                style.width = crate::style::UiLength::Percent(100.0);
            }
            style.overflow = UiOverflow::Hidden;
        } else if node.tag.eq_ignore_ascii_case("ColorRamp") {
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(42.0);
            }
            if matches!(style.width, crate::style::UiLength::Auto) {
                style.width = crate::style::UiLength::Percent(100.0);
            }
            style.overflow = UiOverflow::Hidden;
        } else if node.tag.eq_ignore_ascii_case("CodeEditor") {
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(260.0);
            }
            if matches!(style.width, crate::style::UiLength::Auto) {
                style.width = crate::style::UiLength::Percent(100.0);
            }
            style.overflow = UiOverflow::Hidden;
        } else if node.tag.eq_ignore_ascii_case("CollapsibleSection") {
            let exp_key = node
                .bindings
                .get("expanded")
                .or_else(|| node.attrs.get("bind"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Expanded_{}", node.id));
            let expanded = if let Some(&b) = self.view_model.bools.get(&exp_key) {
                b
            } else {
                node.attrs
                    .get("expanded")
                    .map(|v| v != "false" && v != "0")
                    .unwrap_or(true)
            };
            if matches!(style.width, crate::style::UiLength::Auto) {
                style.width = crate::style::UiLength::Percent(100.0);
            }
            if expanded {
                style.padding[0] = crate::style::UiLength::Px(28.0);
                for ch in &node.children {
                    if let Some(cid) = self.build_taffy_subtree_rec(
                        persistent,
                        seen_ids,
                        ch,
                        ancestors,
                        child_overrides,
                        Some(&style),
                        total_vrows,
                        inst_vrows,
                        inputs,
                        diagnostics,
                    ) {
                        child_ids.push(cid);
                    }
                }
            } else {
                style.height = crate::style::UiLength::Px(26.0);
            }
        } else {
            let relink = persistent.relink.take();
            for (pos, ch) in node.children.iter().enumerate() {
                if let Some(&Some(id)) = relink.as_ref().and_then(|ids| ids.get(pos))
                    && let Some(ctx) = persistent.taffy.get_node_context_mut(id)
                    && ctx.layout_slot.is_none()
                    && ctx.node_id == ch.id
                    && self
                        .world_bindings
                        .output(ch)
                        .is_none_or(|out| !out.suppressed())
                {
                    ctx.world_slot = ch.world_slot;
                    if let Some(slot) = ch.world_slot {
                        self.world_bindings
                            .slot(slot as usize)
                            .apply(&mut ctx.style);
                        self.bound.index(slot, Some(id), true, false);
                    }
                    if let Some(seen) = seen_ids.as_mut() {
                        seen.insert(id);
                    }
                    child_ids.push(id);
                    continue;
                }
                if let Some(cid) = self.build_taffy_subtree_rec(
                    persistent,
                    seen_ids,
                    ch,
                    ancestors,
                    child_overrides,
                    Some(&style),
                    total_vrows,
                    inst_vrows,
                    inputs,
                    diagnostics,
                ) {
                    child_ids.push(cid);
                }
            }
        }

        let node_ctx = ancestors.pop().expect("balanced selector stack");
        let mut eff_attrs = node_ctx.attrs;
        let eff_classes = node_ctx.classes;

        // Built-in interactive form widgets (`<TextInput>`, `<RichTextEditor>`, `<Checkbox>`/`<Toggle>`, `<Slider>`, `<Select>`)
        let mut eff_on_click = node.on_click.clone();
        let mut widget_text_override: Option<String> = None;
        let mut tag_buf = [0; 64];
        let tag_low = folded(&node.tag, &mut tag_buf);
        if matches!(
            tag_low.as_ref(),
            "text" | "panel" | "button" | "progressring" | "progressbar"
        ) {
            // Plain surfaces need no controller state.
        } else if tag_low == "textinput"
            || tag_low == "input"
            || tag_low == "richtexteditor"
            || tag_low == "searchbox"
        {
            let is_rich = tag_low == "richtexteditor";
            if is_rich {
                if matches!(style.width, crate::style::UiLength::Auto) {
                    style.width = crate::style::UiLength::Percent(100.0);
                }
                if !matches!(style.height, crate::style::UiLength::Auto)
                    && matches!(style.overflow, UiOverflow::Visible)
                {
                    style.overflow = UiOverflow::Hidden;
                }
            }
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .or_else(|| node.attrs.get("vm-key"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Input_{}", node.id));
            eff_attrs.insert("__vm_key".into(), vm_key.clone());
            let is_focused = self.focused_id.as_deref() == Some(node.id.as_str());
            let ed_opt = if is_focused {
                self.text_editors.get(&node.id)
            } else {
                None
            };
            let cur_val = ed_opt
                .map(|e| e.text().to_string())
                .or_else(|| self.view_model.strings.get(&vm_key).cloned())
                .unwrap_or_default();
            let has_ime = ed_opt.and_then(|e| e.ime_composition()).is_some();
            if cur_val.is_empty() && !has_ime && !is_focused {
                let ph = node.attrs.get("placeholder").cloned().unwrap_or_default();
                if !ph.is_empty() {
                    style.color[3] *= 0.48;
                    eff_attrs.insert("__is_placeholder".into(), "1".into());
                }
                widget_text_override = Some(ph);
            } else if let Some(ed) = ed_opt {
                let vis = ed.compute_visual_layout(
                    [0.0, 0.0, 512.0, 256.0],
                    style.font_size,
                    style.line_height,
                );
                widget_text_override = Some(vis.display_text);
            } else {
                widget_text_override = Some(cur_val);
            }
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.input.focus:{}:{}", node.id, vm_key));
            }
        } else if tag_low == "checkbox" || tag_low == "toggle" {
            let is_toggle = tag_low == "toggle";
            let vm_key = node
                .bindings
                .get("checked")
                .or_else(|| node.bindings.get("value"))
                .or_else(|| node.attrs.get("bind"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Check_{}", node.id));
            let indet = node
                .bindings
                .get("indeterminate")
                .map(|k| self.view_model.eval_bool(k))
                .unwrap_or_else(|| {
                    node.attrs
                        .get("indeterminate")
                        .is_some_and(|v| v == "true" || v == "1")
                });
            let checked = self.view_model.eval_bool(&vm_key);
            let lbl = node
                .text
                .as_ref()
                .map(|t| self.view_model.interpolate_text(t))
                .or_else(|| node.attrs.get("label").cloned())
                .unwrap_or_default();
            let lbl_trim = lbl.trim();
            eff_attrs.insert("__toggle_kind".into(), tag_low.to_string());
            eff_attrs.insert(
                "__toggle_checked".into(),
                if checked { "1" } else { "0" }.into(),
            );
            eff_attrs.insert(
                "__toggle_indeterminate".into(),
                if indet { "1" } else { "0" }.into(),
            );
            let ind_w: f32 = if is_toggle { 34.0 } else { 16.0 };
            let ind_h: f32 = if is_toggle { 18.0 } else { 16.0 };
            if lbl_trim.is_empty() {
                eff_attrs.insert("__toggle_no_text".into(), "1".into());
                if matches!(style.width, crate::style::UiLength::Auto) {
                    style.width = crate::style::UiLength::Px(ind_w);
                }
                if matches!(style.height, crate::style::UiLength::Auto) {
                    style.height = crate::style::UiLength::Px(ind_h.max(20.0));
                }
            } else {
                widget_text_override = Some(lbl_trim.to_string());
                if matches!(style.min_width, crate::style::UiLength::Auto) {
                    style.min_width = crate::style::UiLength::Px(ind_w + 8.0);
                }
                if matches!(style.height, crate::style::UiLength::Auto) {
                    style.height = crate::style::UiLength::Px(ind_h.max(22.0));
                }
            }
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.checkbox.toggle:{vm_key}"));
            }
        } else if tag_low == "slider" {
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Slider_{}", node.id));
            let min_v = node
                .attrs
                .get("min")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.0);
            let max_v = node
                .attrs
                .get("max")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(1.0);
            let span = (max_v - min_v).abs().max(1e-5);
            let cur_v = self
                .view_model
                .eval_float(&vm_key)
                .or_else(|| node.attrs.get("value").and_then(|s| s.parse::<f32>().ok()))
                .unwrap_or(min_v);
            let ratio = ((cur_v - min_v) / span).clamp(0.0, 1.0);
            eff_attrs.insert("__slider_ratio".into(), format!("{ratio:.4}"));
            eff_attrs.insert("__slider_vm".into(), vm_key.clone());
            eff_attrs.insert("__slider_min".into(), format!("{min_v}"));
            eff_attrs.insert("__slider_max".into(), format!("{max_v}"));
            if let Some(st) = node.attrs.get("step") {
                eff_attrs.insert("__slider_step".into(), st.clone());
            }
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.slider.set:{vm_key}:{min_v}:{max_v}"));
            }
        } else if tag_low == "select" || tag_low == "combobox" {
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Select_{}", node.id));
            let opts = node.attrs.get("options").cloned().unwrap_or_default();
            let first_opt = opts.split(',').next().unwrap_or("").trim().to_string();
            let cur = self
                .view_model
                .strings
                .get(&vm_key)
                .cloned()
                .unwrap_or(first_opt);
            eff_attrs.insert("__select_vm".into(), vm_key.clone());
            eff_attrs.insert("__select_val".into(), cur.clone());
            eff_attrs.insert("__select_opts".into(), opts);
            widget_text_override = Some(format!("▾ {cur}"));
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.select.open:{}:{vm_key}", node.id));
            }
        } else if tag_low == "radiobutton" {
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .or_else(|| node.attrs.get("group"))
                .cloned()
                .unwrap_or_else(|| "Vm.RadioGroup".into());
            let opt_val = node
                .attrs
                .get("value")
                .cloned()
                .unwrap_or_else(|| node.id.clone());
            let cur = self
                .view_model
                .strings
                .get(&vm_key)
                .map(String::as_str)
                .unwrap_or("");
            let selected = cur == opt_val;
            eff_attrs.insert("__radio_vm".into(), vm_key.clone());
            eff_attrs.insert("__radio_val".into(), opt_val.clone());
            eff_attrs.insert(
                "__radio_selected".into(),
                if selected { "1" } else { "0" }.into(),
            );
            let lbl = node
                .text
                .as_ref()
                .map(|t| self.view_model.interpolate_text(t))
                .or_else(|| node.attrs.get("label").cloned())
                .unwrap_or_else(|| opt_val.clone());
            widget_text_override = Some(lbl.trim().to_string());
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(22.0);
            }
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.radio.select:{vm_key}:{opt_val}"));
            }
        } else if tag_low == "splitbutton" {
            let pcmd = node.attrs.get("primary-cmd").cloned().unwrap_or_default();
            let mcmd = node.attrs.get("menu-cmd").cloned().unwrap_or_default();
            eff_attrs.insert("__split_primary".into(), pcmd.clone());
            eff_attrs.insert("__split_menu".into(), mcmd.clone());
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(28.0);
            }
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.splitbutton.hit:{}", node.id));
            }
        } else if tag_low == "segmentedcontrol" {
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Seg_{}", node.id));
            let opts = node.attrs.get("options").cloned().unwrap_or_default();
            let first_opt = opts.split(',').next().unwrap_or("").trim().to_string();
            let cur = self
                .view_model
                .strings
                .get(&vm_key)
                .cloned()
                .unwrap_or(first_opt);
            eff_attrs.insert("__seg_vm".into(), vm_key.clone());
            eff_attrs.insert("__seg_val".into(), cur);
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(26.0);
            }
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.segmented.hit:{}:{vm_key}", node.id));
            }
        } else if tag_low == "collapsiblesection" {
            let exp_key = node
                .bindings
                .get("expanded")
                .or_else(|| node.attrs.get("bind"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Expanded_{}", node.id));
            let expanded = if let Some(&b) = self.view_model.bools.get(&exp_key) {
                b
            } else {
                node.attrs
                    .get("expanded")
                    .map(|v| v != "false" && v != "0")
                    .unwrap_or(true)
            };
            eff_attrs.insert("__section_vm".into(), exp_key.clone());
            eff_attrs.insert(
                "__section_expanded".into(),
                if expanded { "1" } else { "0" }.into(),
            );
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.section.toggle:{}:{exp_key}", node.id));
            }
        } else if tag_low == "tabbar" {
            let active_key = node
                .bindings
                .get("active")
                .or_else(|| node.bindings.get("value"))
                .or_else(|| node.attrs.get("bind"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.ActiveTab_{}", node.id));
            if let Some(tabs_key) = node.bindings.get("tabs").cloned() {
                eff_attrs.insert("__tabs_vm_key".into(), tabs_key);
            }
            let active_val = self
                .view_model
                .strings
                .get(&active_key)
                .cloned()
                .unwrap_or_default();
            eff_attrs.insert("__tabbar_vm".into(), active_key.clone());
            eff_attrs.insert("__active_tab".into(), active_val);
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(30.0);
            }
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.tabbar.hit:{}:{active_key}", node.id));
            }
        } else if tag_low == "curveeditor" {
            let ck = node
                .attrs
                .get("source")
                .filter(|k| self.curve_editors.contains_key(*k))
                .cloned()
                .unwrap_or_else(|| node.id.clone());
            eff_attrs.insert("__curve_key".into(), ck.clone());
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.curve.hit:{ck}"));
            }
        } else if tag_low == "colorramp" {
            let rk = node
                .attrs
                .get("source")
                .filter(|k| self.color_ramps.contains_key(*k))
                .cloned()
                .unwrap_or_else(|| node.id.clone());
            eff_attrs.insert("__ramp_key".into(), rk.clone());
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.ramp.hit:{rk}"));
            }
        } else if tag_low == "codeeditor" {
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .or_else(|| node.attrs.get("vm-key"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Code_{}", node.id));
            eff_attrs.insert("__vm_key".into(), vm_key.clone());
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.code.focus:{}:{vm_key}", node.id));
            }
        } else if tag_low == "dragnumber" {
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Drag_{}", node.id));
            let min_v = node
                .attrs
                .get("min")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(f32::NEG_INFINITY);
            let max_v = node
                .attrs
                .get("max")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(f32::INFINITY);
            let step = node
                .attrs
                .get("step")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.05)
                .max(1e-5);
            let explicit_prec = node
                .attrs
                .get("precision")
                .and_then(|s| s.parse::<usize>().ok());
            let prec = infer_precision(step, explicit_prec);
            let cur_v = self
                .view_model
                .eval_float(&vm_key)
                .or_else(|| node.attrs.get("value").and_then(|s| s.parse::<f32>().ok()))
                .unwrap_or(0.0)
                .clamp(min_v.min(max_v), min_v.max(max_v));
            let formatted = format_drag_number(cur_v, prec);
            eff_attrs.insert("__drag_vm".into(), vm_key.clone());
            eff_attrs.insert("__drag_min".into(), format!("{min_v}"));
            eff_attrs.insert("__drag_max".into(), format!("{max_v}"));
            eff_attrs.insert("__drag_step".into(), format!("{step}"));
            eff_attrs.insert("__drag_prec".into(), format!("{prec}"));
            eff_attrs.insert("__drag_val".into(), formatted.clone());
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(24.0);
            }
            let is_godot = node
                .attrs
                .get("variant")
                .is_some_and(|v| v.eq_ignore_ascii_case("godot"));
            if !is_godot && matches!(style.font_family, rh_text::FontFamilyKind::Ui) {
                style.font_family = rh_text::FontFamilyKind::Mono;
            }
            let is_editing = self
                .drag_number_edit
                .as_ref()
                .is_some_and(|e| e.node_id == node.id);
            if is_editing {
                if let Some(ed) = self.text_editors.get(&node.id) {
                    let vis = ed.compute_visual_layout(
                        [0.0, 0.0, 240.0, 32.0],
                        style.font_size,
                        style.line_height,
                    );
                    widget_text_override = Some(vis.display_text);
                } else {
                    widget_text_override = Some(formatted.clone());
                }
            }
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.dragnumber.edit:{}:{vm_key}", node.id));
            }
        } else if tag_low == "colorpicker" {
            let vm_key = node
                .bindings
                .get("value")
                .or_else(|| node.attrs.get("bind"))
                .cloned()
                .unwrap_or_else(|| format!("Vm.Color_{}", node.id));
            let hex = self
                .view_model
                .strings
                .get(&vm_key)
                .cloned()
                .or_else(|| node.attrs.get("value").cloned())
                .unwrap_or_else(|| "#DCE4F0".to_string());
            eff_attrs.insert("__color_vm".into(), vm_key.clone());
            eff_attrs.insert("__color_hex".into(), hex.clone());
            if matches!(style.height, crate::style::UiLength::Auto) {
                style.height = crate::style::UiLength::Px(24.0);
            }
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.color.toggle:{}:{vm_key}", node.id));
            }
        } else if tag_low == "splitter" {
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.splitter.hit:{}", node.id));
            }
        } else if tag_low == "nodegraphcanvas" {
            let gk = node
                .attrs
                .get("source")
                .filter(|k| self.node_graphs.contains_key(*k))
                .cloned()
                .unwrap_or_else(|| node.id.clone());
            eff_attrs.insert("__graph_key".into(), gk.clone());
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.graph.hit:{gk}"));
            }
        } else if tag_low == "timelinecanvas" {
            let tk = node
                .attrs
                .get("source")
                .filter(|k| self.timelines.contains_key(*k))
                .cloned()
                .unwrap_or_else(|| node.id.clone());
            eff_attrs.insert("__timeline_key".into(), tk.clone());
            if eff_on_click.is_none() {
                eff_on_click = Some(format!("ui.timeline.hit:{tk}"));
            }
        }

        let mut compact_text: Option<String> = None;
        let loc_pseudo = self
            .loc_service
            .as_ref()
            .map(|l| l.pseudo_localize())
            .unwrap_or(false);
        let eff_loc_key = node_ovr
            .and_then(|o| o.loc_key.as_ref())
            .or(node.loc_key.as_ref());
        let eff_node_text = node_ovr
            .and_then(|o| o.text.as_ref())
            .or_else(|| eff_attrs.get("text"))
            .or(node.text.as_ref());
        let resolved_text = if let Some(text) = self
            .world_bindings
            .output(node)
            .and_then(|o| o.text.as_ref())
        {
            Some(text.clone())
        } else if let Some(lk) = eff_loc_key {
            let args = self.resolve_loc_args_with_vm(node.loc_args.as_deref());
            if let Some(ref loc) = self.loc_service {
                compact_text = loc.get_compact(lk, &args);
                Some(loc.get(lk, &args, None).unwrap_or_else(|| {
                    eff_node_text
                        .map(|r| self.view_model.interpolate_text(r))
                        .unwrap_or_else(|| lk.clone())
                }))
            } else {
                Some(
                    eff_node_text
                        .map(|r| self.view_model.interpolate_text(r))
                        .unwrap_or_else(|| lk.clone()),
                )
            }
        } else {
            eff_node_text.map(|raw| {
                let mut t = self.view_model.interpolate_text(raw);
                if self.pseudo_loc_scale > 1.05 {
                    let extra = ((t.chars().count() as f32) * (self.pseudo_loc_scale - 1.0)).ceil()
                        as usize;
                    t.push_str(&"~".repeat(extra.min(32)));
                } else if loc_pseudo && t.chars().any(|c| c.is_alphabetic()) {
                    t = pseudo_localize_string(&t);
                }
                t
            })
        };

        let eff_loc_asset = eff_attrs.get("loc-asset").or(node.loc_asset.as_ref());
        let resolved_asset = if ovr_changed_asset {
            eff_attrs
                .get("loc-asset")
                .or_else(|| eff_attrs.get("src"))
                .or_else(|| eff_attrs.get("asset"))
                .map(|raw| {
                    self.loc_service
                        .as_ref()
                        .map(|l| l.resolve_asset(raw))
                        .unwrap_or_else(|| raw.clone())
                })
        } else if let Some(la) = eff_loc_asset {
            Some(
                self.loc_service
                    .as_ref()
                    .map(|l| l.resolve_asset(la))
                    .unwrap_or_else(|| la.clone()),
            )
        } else {
            eff_attrs
                .get("src")
                .or_else(|| eff_attrs.get("asset"))
                .map(|raw| {
                    self.loc_service
                        .as_ref()
                        .map(|l| l.resolve_asset(raw))
                        .unwrap_or_else(|| raw.clone())
                })
        };

        let mut tf_style = style.to_taffy_style();
        let external = self.extension.apply(&node.id, &mut tf_style);
        if screen_anchor.is_some() {
            tf_style.position = tf::Position::Absolute;
        }
        // Only external layout overrides can make the just-converted style differ.
        let unmodified =
            (!external && screen_anchor.is_none()) || tf_style == style.to_taffy_style();
        let final_text = if eff_attrs.contains_key("__toggle_no_text") {
            None
        } else {
            widget_text_override.or(resolved_text)
        };
        // Keep the first direct child's original text, including VM placeholders.
        // Searching from the root at paint time is quadratic for menus.
        let child_label = if !node.children.is_empty()
            && (eff_on_click.is_some()
                || ["Button", "Toggle", "Checkbox", "RadioButton", "MenuItem"]
                    .iter()
                    .any(|tag| node.tag.eq_ignore_ascii_case(tag)))
        {
            // Button captions from Text and Label are resolved from the
            // visible children after layout. Falling back to the first raw
            // string here would name hidden or ambiguous buttons.
            let button = node.tag.eq_ignore_ascii_case("Button");
            node.children.iter().find_map(|ch| {
                if button
                    && (ch.tag.eq_ignore_ascii_case("Text") || ch.tag.eq_ignore_ascii_case("Label"))
                {
                    return None;
                }
                ch.text.clone()
            })
        } else {
            None
        };
        let mut ctx = LayoutNodeContext {
            world_slot: node.world_slot,
            layout_slot: None,
            screen_anchor,
            node_id: node_ctx.id,
            tag: node_ctx.tag,
            classes: eff_classes,
            text: final_text,
            details: LayoutDetails::for_node(node, compact_text, child_label),
            resolved_asset,
            style,
            on_click: eff_on_click,
            attrs: eff_attrs,
            space: node.space,
            world_mode: node.world_mode,
            world_pos: node.world_pos,
            world_size: node.world_size,
            guide_id: node.guide_id.clone(),
            virtual_sub_offset_y,
        };
        if ancestors.len() == 1
            && self.world_bindings.active()
            && tf_style.position == tf::Position::Absolute
            && parent_style
                .is_some_and(|s| s.overflow != UiOverflow::Scroll && s.layer == UiLayerMode::Normal)
        {
            ctx.layout_slot = binding_updates::group_slot(
                &ctx,
                &child_ids,
                &persistent.taffy,
                &self.world_bindings,
            )
            .filter(|_| unmodified);
        }
        if ctx.layout_slot.is_none()
            && !ancestors.is_empty()
            && self.bound.has_candidates(mark)
            && parent_style
                .is_some_and(|s| s.overflow != UiOverflow::Scroll && s.layer == UiLayerMode::Normal)
            && unmodified
        {
            ctx.layout_slot = self.bound.boundary(
                mark,
                ancestors.len() == 1,
                &ctx,
                &child_ids,
                &persistent.taffy,
            );
        }
        let keep = branch && ctx.layout_slot.is_none() && unmodified;
        if absent && !keep && ctx.layout_slot.is_none() {
            return None;
        }
        let detached = node.world_slot.is_some_and(|slot| {
            self.world_bindings.local_if(slot as usize)
                && (ctx.layout_slot == Some(slot)
                    || (keep
                        && parent_style.is_some_and(|p| binding_updates::detached_leaf(&ctx, p))))
        });
        if (absent && keep && !detached)
            || self
                .world_bindings
                .output(node)
                .is_some_and(|o| o.collapsed)
        {
            tf_style.display = tf::Display::None;
        }
        let id = persistent.upsert_node(&node.id, tf_style, ctx, &child_ids, seen_ids);
        if let Some(i) = node.world_slot {
            let output = self.world_bindings.slot(i as usize);
            if output.affects_layout()
                || output.text.is_some()
                || self.world_bindings.gate(i as usize)
                || branch
            {
                self.bound.add_candidate(i);
            }
            self.bound.index(
                i,
                id,
                keep || child_ids.is_empty()
                    && node.children.is_empty()
                    && node.bindings.is_empty()
                    && node.screen_marker.is_none()
                    && node.space == UiPanelSpace::ScreenHud2D
                    && matches!(
                        tag_low.as_ref(),
                        "text" | "panel" | "progressring" | "progressbar"
                    ),
                detached,
            );
        }
        id
    }
}
