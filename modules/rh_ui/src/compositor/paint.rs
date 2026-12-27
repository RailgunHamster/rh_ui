use super::*;

impl UniversalUiRuntime {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_subtree(
        &mut self,
        taffy: &tf::TaffyTree<LayoutNodeContext>,
        nid: tf::NodeId,
        parent_access: Option<usize>,
        parent_node_id: Option<&str>,
        parent_x: f32,
        parent_y: f32,
        parent_clip: [f32; 4],
        parent_xf: Mat4,
        parent_footprint: &[[f32; 2]],
        inputs: Option<&dyn crate::UiViewInputs>,
        dt: f32,
        shared_kawase_used: &mut bool,
        parent_stencil: &mut StencilCoverage,
        pending_hot_targets: &mut Vec<(usize, String)>,
        packet: &mut UiRenderPacket,
    ) {
        let Some(ctx) = taffy.get_node_context(nid) else {
            return;
        };
        if let Some(i) = ctx.world_slot
            && self.world_bindings.slot(i as usize).suppressed()
        {
            if self.world_bindings.slot(i as usize).visible {
                self.ensure_node_ref(
                    ctx.guide_id
                        .as_deref()
                        .or(ctx.on_click.as_deref())
                        .unwrap_or(&ctx.node_id),
                );
            }
            if self.bound.recording
                && ctx.layout_slot == Some(i)
                && parent_footprint.is_empty()
                && !self.collect_pointer_paints
                && !self.collect_resolved_stencil_clips
            {
                self.bound.group(
                    i,
                    nid,
                    binding_updates::Cursor::at(packet),
                    packet,
                    packet.nodes.len(),
                    self.hit_entries.len(),
                    parent_node_id,
                    parent_x,
                    parent_y,
                    parent_clip,
                    parent_xf,
                    [0.; 2],
                );
            }
            return;
        }
        // Suppressed nodes need only their identity and insertion point.
        let Ok(lay) = taffy.layout(nid) else { return };
        // Ordinary paint and diagnostics only read the persistent layout.
        let mut ctx = std::borrow::Cow::Borrowed(ctx);
        let eff_scale = normalize_dpi_scale(self.dpi_scale);
        let snap = |v: f32| snap_dp_to_physical_px(v, eff_scale);
        let (mut raw_ax, mut raw_ay) = ctx.layout_origin(lay, parent_x, parent_y);
        let parent_xf = if ctx.screen_anchor.is_some() {
            Mat4::IDENTITY
        } else {
            parent_xf
        };
        // Drive damped spring transitions (`spring: <stiffness> <damping> [mass]`) on layout targets!
        if let Some(spec) = ctx.style.spring {
            let kx = format!("{}::x", ctx.node_id);
            let ky = format!("{}::y", ctx.node_id);
            let sx = self
                .springs
                .entry(kx)
                .or_insert_with(|| SpringState::new(raw_ax, spec));
            sx.spec = spec;
            sx.set_target(raw_ax);
            raw_ax = sx.value;
            let sy = self
                .springs
                .entry(ky)
                .or_insert_with(|| SpringState::new(raw_ay, spec));
            sy.spec = spec;
            sy.set_target(raw_ay);
            raw_ay = sy.value;
        }
        // UI2-06: Physical pixel-grid snapping prevents crooked edges & 1px/2px border jitter!
        let ax = snap(raw_ax);
        let ay = snap(raw_ay);
        let x1 = snap(raw_ax + lay.size.width);
        let y1 = snap(raw_ay + lay.size.height);
        let mut w = (x1 - ax).max(0.0);
        let mut h = (y1 - ay).max(0.0);
        if lay.size.width > 0.001 && lay.size.width <= 3.0 {
            w = snap_stroke_dp(lay.size.width, eff_scale);
        }
        if lay.size.height > 0.001 && lay.size.height <= 3.0 {
            h = snap_stroke_dp(lay.size.height, eff_scale);
        }
        let rect = [ax, ay, w, h];
        let group_stencil = ctx.style.stencil_state();
        let pointer_start = (self.collect_pointer_paints && ctx.style.pointer_events)
            .then(|| DrawBoundary::at(&packet.commands));

        // WorldPanel3D emits into the 3D dual-channel queue (Overlay or Pre-Tonemap WorldLit!)
        if ctx.space == UiPanelSpace::WorldPanel3D {
            packet.world_panels.push(WorldPanel3dCmd {
                node_id: ctx.node_id.clone(),
                mode: ctx.world_mode,
                world_pos: ctx.world_pos,
                world_size: ctx.world_size,
                bg_color: ctx.style.background_color,
                border_color: ctx.style.border_color,
                emissive: ctx.style.emissive,
                label: ctx.text.clone().unwrap_or_default(),
            });
            // Keep the lit surface in the scene pass. Paint label and descendants once
            // with the projected anchor, normal text clipping and the same hit geometry.
            if ctx.world_mode == WorldPanel3dMode::WorldLit {
                let style = &mut ctx.to_mut().style;
                style.background_color = [0.; 4];
                style.border_color = [0.; 4];
            }
        }

        let world_xf = if ctx.style.transforms.is_empty() {
            parent_xf
        } else {
            parent_xf.mul_mat4(&build_node_transform_4x4(
                ax,
                ay,
                w,
                h,
                ctx.style.transform_origin,
                &ctx.style.transforms,
            ))
        };

        // Retainer Layer Dirty-Flag Caching!
        let is_retainer = ctx.style.layer == UiLayerMode::Retainer;
        let group_footprint = if is_retainer {
            retainer::clipped_quad(&world_xf, rect, parent_clip, parent_footprint)
        } else {
            Vec::new()
        };
        let footprint = if is_retainer {
            group_footprint.as_slice()
        } else {
            parent_footprint
        };
        let first_hit = self.hit_entries.len();
        let group_opacity = ctx.style.opacity;
        let bounds = Footprint {
            xf: &world_xf,
            rect,
            clip: parent_clip,
            parent: parent_footprint,
            dpi: self.dpi_scale,
        };
        let mask = parent_stencil.mask(group_stencil, bounds);
        let stencil_visible = mask.as_ref().is_none_or(|parts| !parts.is_empty());
        if group_opacity <= 0.0 || (is_retainer && (footprint.is_empty() || !stencil_visible)) {
            self.record_subtree_hits_only(
                taffy,
                nid,
                parent_access,
                parent_node_id,
                parent_x,
                parent_y,
                [0.0; 4],
                parent_xf,
                parent_footprint,
                parent_stencil,
                is_retainer,
                false,
                &HashSet::new(),
                pending_hot_targets,
                packet,
            );
            return;
        }
        // The group owns its stencil attachment. Apply the parent's stencil
        // and the group's opacity once, when blitting into the parent.
        let group_draw_stencil = if is_retainer {
            parent_stencil
                .scope
                .draw_state(group_stencil, &mut packet.stencil_programs)
        } else {
            UiStencilState::default()
        };
        let mut local_stencil;
        let (mut stencil, target_stencil) = if is_retainer {
            ctx.to_mut().style.opacity = 1.0;
            local_stencil =
                parent_stencil.attachment(mask.clone(), group_stencil, footprint, self.dpi_scale);
            (UiStencilState::default(), &mut local_stencil)
        } else {
            (group_stencil, &mut *parent_stencil)
        };
        // SDF quads include two pixels of antialiasing padding. A masked
        // control with no common coverage must not leak that fringe into
        // the mask, particularly along two touching transformed edges.
        if (1..=5).contains(&(material_name_to_id(ctx.style.ui_material.as_deref()) as u32))
            || ctx
                .text
                .as_deref()
                .is_some_and(|t| t.contains("<wave") || t.contains("<shake"))
        {
            self.has_active_time_effects = true;
        }
        if !stencil_visible {
            stencil.color_write = false;
        }
        let writer_coverage = target_stencil.write(stencil, bounds, &ctx, &mask, self.time_s);
        let stencil = if is_retainer {
            stencil
        } else {
            target_stencil
                .scope
                .draw_state(stencil, &mut packet.stencil_programs)
        };
        let mut retainer_update = None;
        let mut retainer_redrawn = false;
        let captures_before_group = packet.retainer_stats.kawase_blur_passes;
        let graph_slots_before_group = self.emitted_graph_slots;
        if is_retainer {
            let rid = *self
                .retainer_id_map
                .entry(ctx.node_id.clone())
                .or_insert_with(|| {
                    let id = self.next_retainer_id;
                    self.next_retainer_id += 1;
                    id
                });
            let surface = retainer::attachment_rect(footprint, self.dpi_scale.clamp(0.5, 4.0));
            let cur_hash = self.hash_subtree_state(
                taffy,
                nid,
                &world_xf,
                rect,
                footprint,
                parent_clip,
                &mask,
                inputs,
            );
            // Only caches containing painted targets need their constituent draws
            // for per-target counterfactuals. Decoration-only caches stay resident.
            let cached = self
                .retainer_hashes
                .get(&rid)
                .filter(|(hash, _, painted)| {
                    *hash == cur_hash && !(self.collect_pointer_paints && *painted)
                })
                .map(|(_, input_regions, _)| Arc::clone(input_regions));
            packet.retainer_stats.total_retainers += 1;
            if let Some(input_regions) = cached {
                // ZERO redraws! Directly reuse cached offscreen RT!
                packet.retainer_stats.cached_reused_this_frame += 1;
                packet
                    .retainer_stats
                    .retainer_heatmap
                    .push((ctx.node_id.clone(), rect, false));
                packet.commands.push(UiPassCommand::BlitRetainer {
                    retainer_id: rid,
                    node_id: ctx.node_id.clone(),
                    rect,
                    dirty_redrawn: false,
                    opacity: group_opacity,
                    blend_mode: ctx.style.blend_mode,
                    material_id: material_name_to_id(ctx.style.ui_material.as_deref()) as u32,
                    material_params: ctx.style.material_params,
                    transform: world_xf.cols,
                    stencil: group_draw_stencil,
                });
                if !self.collect_pointer_paints {
                    if let Some(cpu) = self.retainer_cpu_cache.get(&rid).cloned() {
                        if cpu.hash == cur_hash
                            && cpu.rect == rect
                            && cpu.world_xf == world_xf.cols
                            && cpu.parent_clip == parent_clip
                            && cpu.focused_id == self.focused_id
                            && !cpu.has_hot_target
                        {
                            if let (Some(pid), Some(first_a11y)) =
                                (parent_node_id, cpu.a11y_nodes.first())
                            {
                                if let Some(pnode) = packet
                                    .accessibility_snapshot
                                    .nodes
                                    .iter_mut()
                                    .find(|n| n.dom_id == pid || n.id == pid)
                                {
                                    pnode.children_ids.push(first_a11y.node_id);
                                    pnode.children_dom_ids.push(first_a11y.dom_id.clone());
                                }
                            }
                            packet
                                .accessibility_snapshot
                                .nodes
                                .extend(cpu.a11y_nodes.iter().cloned());
                            packet
                                .accessibility_tree
                                .extend(cpu.a11y_tree.iter().cloned());
                            for (i, mut n) in cpu.nodes.iter().cloned().enumerate() {
                                if i == 0 && n.is_retainer {
                                    n.make_mut().retainer_redrawn = false;
                                }
                                packet.nodes.push(n);
                            }
                            for (i, (mut info, hit_style, input_only)) in
                                cpu.hits.iter().cloned().enumerate()
                            {
                                if i == 0 && info.is_retainer {
                                    info.make_mut().retainer_redrawn = false;
                                }
                                self.hit_entries.push((info, hit_style));
                                self.input_regions.push(input_only);
                            }
                            self.scrollbar_hits
                                .extend(cpu.scrollbar_hits.iter().cloned());
                            packet.retainer_stats.total_virtual_rows += cpu.total_virtual_rows;
                            packet.retainer_stats.instantiated_virtual_rows +=
                                cpu.instantiated_virtual_rows;
                            packet.retainer_stats.cpu_retainer_skips += 1;
                            return;
                        }
                    }
                }
                // Still register hit-test & diagnostics for Retainer AND all its children without emitting GPU draw calls!
                self.record_subtree_hits_only(
                    taffy,
                    nid,
                    parent_access,
                    parent_node_id,
                    parent_x,
                    parent_y,
                    parent_clip,
                    parent_xf,
                    parent_footprint,
                    parent_stencil,
                    true,
                    false,
                    &input_regions,
                    pending_hot_targets,
                    packet,
                );
                if let Some(synth) = self
                    .retainer_synth_cache
                    .get(&rid)
                    .filter(|s| s.hash == cur_hash)
                    .cloned()
                {
                    let replay_hit_start = self.hit_entries.len();
                    for node in synth.nodes.iter() {
                        self.frame_synth_nodes.push(node.clone());
                        packet.nodes.push(node.clone().into());
                    }
                    for (info, style, input_only) in synth.hits.iter() {
                        self.frame_synth_hits
                            .push((info.clone(), style.clone(), *input_only));
                        self.push_hit_entry(info.clone().into(), style, *input_only);
                    }
                    self.scrollbar_hits
                        .extend(synth.scrollbar_hits.iter().cloned());
                    self.clip_group_input(replay_hit_start, footprint);
                    packet.retainer_stats.total_virtual_rows += synth.total_virtual_rows;
                    packet.retainer_stats.instantiated_virtual_rows +=
                        synth.instantiated_virtual_rows;
                }
                return;
            }
            packet.retainer_stats.redrawn_this_frame += 1;
            retainer_redrawn = true;
            retainer_update = Some((
                rid,
                cur_hash,
                self.hit_entries.len(),
                self.scrollbar_hits.len(),
                self.frame_synth_nodes.len(),
                self.frame_synth_hits.len(),
                packet.retainer_stats.total_virtual_rows,
                packet.retainer_stats.instantiated_virtual_rows,
                packet.nodes.len(),
                packet.accessibility_tree.len(),
                packet.accessibility_snapshot.nodes.len(),
                pending_hot_targets.len(),
            ));
            packet.commands.push(UiPassCommand::BeginRetainer {
                retainer_id: rid,
                node_id: ctx.node_id.clone(),
                rect: surface,
                footprint: footprint.to_vec(),
                cache_key: Some(cur_hash),
            });
            packet
                .retainer_stats
                .retainer_heatmap
                .push((ctx.node_id.clone(), rect, true));
        }

        let capture = self.bound.recording
            && !is_retainer
            && parent_footprint.is_empty()
            && mask.is_none()
            && stencil == UiStencilState::default()
            && !self.collect_pointer_paints
            && !self.collect_resolved_stencil_clips
            && self.extension.paint.is_empty();
        #[cfg(feature = "dev-tools")]
        if self.inspector.enabled {
            self.inspector.emitted_nodes += 1;
        }
        if capture {
            self.bound.starts.push(binding_updates::Cursor::at(packet));
        }
        let fragment = ctx
            .world_slot
            .filter(|_| capture)
            .map(|i| (i, binding_updates::Cursor::at(packet)));
        let group = ctx
            .layout_slot
            .filter(|_| capture)
            .map(|i| (i, binding_updates::Cursor::at(packet)));
        let first_sdf = packet.sdf_instances.len();
        let first_node = packet.nodes.len();
        let mut body_start = packet.paint_cursor();
        // Interleaved 3D Viewport / GPU VFX / RhMotion Slots
        if ctx.tag.eq_ignore_ascii_case("Scene3DView") {
            let yaw = ctx
                .attrs
                .get("yaw")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.0);
            let pitch = ctx
                .attrs
                .get("pitch")
                .and_then(|s| s.parse().ok())
                .unwrap_or(-8.0);
            let dist = ctx
                .attrs
                .get("dist")
                .and_then(|s| s.parse().ok())
                .unwrap_or(2.6);
            packet.commands.push(UiPassCommand::Scene3DViewSlot {
                node_id: ctx.node_id.clone(),
                rect,
                camera_yaw_deg: yaw,
                camera_pitch_deg: pitch,
                camera_dist: dist,
            });
        } else if ctx.tag.eq_ignore_ascii_case("GpuVfxSlot") {
            self.has_active_time_effects = true;
            let intensity = ctx
                .attrs
                .get("intensity")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1.0);
            packet.commands.push(UiPassCommand::GpuVfxSlot {
                node_id: ctx.node_id.clone(),
                rect,
                intensity,
                color_rgba: ctx.style.color,
                clip_rect: parent_clip,
                transform: world_xf.cols,
                stencil,
            });
        } else if ctx.tag.eq_ignore_ascii_case("RhMotion") {
            let asset_id = ctx
                .resolved_asset
                .clone()
                .or_else(|| ctx.attrs.get("src").cloned())
                .or_else(|| ctx.attrs.get("asset").cloned())
                .unwrap_or_else(|| ctx.node_id.clone());
            let mut eval_text_slots = Vec::new();
            let mut eval_image_slots = Vec::new();
            if let Some(player) = self.motion_players.get_mut(&asset_id) {
                if let Some(raw_inputs) = ctx.attrs.get("__motion_inputs") {
                    for line in raw_inputs.lines() {
                        if let Some((k, v)) = line.split_once('=') {
                            let key = k.trim();
                            let val = v.trim();
                            if val.eq_ignore_ascii_case("true") || val.eq_ignore_ascii_case("false")
                            {
                                player.set_bool(key, val.eq_ignore_ascii_case("true"));
                            } else if val.eq_ignore_ascii_case("trigger") {
                                player.fire_trigger(key);
                            } else if let Ok(fv) = val.parse::<f32>() {
                                player.set_float(key, fv);
                            }
                        }
                    }
                }
                if player.is_animating() {
                    self.has_active_motion_nodes = true;
                }
                let (mut vs, mut bs) = player.step_and_build_geometry(dt, rect, world_xf.cols);
                let v_base = packet.vector_vertices.len() as u32;
                packet.vector_vertices.append(&mut vs);
                for mut b in bs.drain(..) {
                    b.first_vertex += v_base;
                    b.clip_rect = intersect_rects(b.clip_rect, parent_clip);
                    let bi = packet.vector_batches.len() as u32;
                    packet.vector_batches.push(b);
                    packet.commands.push(UiPassCommand::DrawVectorBatch {
                        batch_index: bi,
                        stencil,
                    });
                }
                let (ts, is) = player.evaluate_slots(rect);
                eval_text_slots = ts;
                eval_image_slots = is;
            }
            // Emit bone-attached `.rhmotion` v2 localized `ImageSlotV2` items (`L10N-02` / `G-L10N-02`)
            for ev_img in eval_image_slots {
                let raw_key = ev_img
                    .slot
                    .loc_asset
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(ev_img.slot.fallback_asset.as_str());
                let resolved_tex = self
                    .loc_service
                    .as_ref()
                    .map(|l| l.resolve_asset(raw_key))
                    .unwrap_or_else(|| raw_key.to_string());
                if !resolved_tex.is_empty() {
                    let flip_x = ctx.style.rtl && ev_img.slot.rtl_flip;
                    let uv_rect = if flip_x {
                        [1.0, 0.0, 0.0, 1.0]
                    } else {
                        [0.0, 0.0, 1.0, 1.0]
                    };
                    let ir = [
                        snap(ev_img.screen_rect[0]),
                        snap(ev_img.screen_rect[1]),
                        snap(ev_img.screen_rect[2]).max(1.0),
                        snap(ev_img.screen_rect[3]).max(1.0),
                    ];
                    let ir_bounds = [ir[0], ir[1], ir[0] + ir[2], ir[1] + ir[3]];
                    let ir_clip = if mat4_is_pure_translation(&world_xf) {
                        intersect_rects(ir_bounds, parent_clip)
                    } else {
                        parent_clip
                    };
                    packet.commands.push(UiPassCommand::TexturePreviewSlot {
                        node_id: format!("{}::img:{}", ctx.node_id, ev_img.slot.name),
                        rect: ir,
                        tex_key: resolved_tex.clone(),
                        graph_source: None,
                        clip_rect: ir_clip,
                        uv_rect,
                        transform: world_xf.cols,
                        blend_mode: ctx.style.blend_mode,
                        stencil,
                    });
                    self.push_synthesized_node(
                        packet,
                        ComputedNodeInfo {
                            id: format!("{}::img:{}", ctx.node_id, ev_img.slot.name),
                            tag: "RhMotionImageSlot".into(),
                            rect: ir,
                            hot_rect: ir,
                            clip_rect: ir_clip,
                            world_transform: world_xf.cols,
                            pointer_events: false,

                            on_click: None,
                            hit_contour: Vec::new(),
                            is_retainer: false,
                            retainer_redrawn: false,
                            color_rgba: [1.0, 1.0, 1.0, 1.0],
                            text: None,
                            guide_id: format!("{}::img:{}", ctx.node_id, ev_img.slot.name),
                            guide_i18n_key: ev_img.slot.loc_asset.clone(),
                            text_en: None,
                            reveal_chain: None,
                            stable_ref: format!("rm_img_{}", ev_img.slot.name),
                            is_popup_or_menu: false,
                            resolved_asset: Some(resolved_tex),
                            text_fit_applied: None,
                            layout_rect: None,
                        },
                    );
                }
            }
            // Emit bone-attached `.rhmotion` v2 dynamic MSDF `TextSlotV2` items (`L10N-02` / `G-L10N-02`)
            for ev_txt in eval_text_slots {
                let args = self.resolve_loc_args_with_vm(ev_txt.slot.loc_args.as_deref());
                let (base_txt, compact_opt) = if let Some(ref lk) = ev_txt.slot.loc_key {
                    if let Some(ref loc) = self.loc_service {
                        let t = loc
                            .get(lk, &args, None)
                            .unwrap_or_else(|| ev_txt.slot.fallback_text.clone());
                        let c = loc.get_compact(lk, &args);
                        (t, c)
                    } else {
                        (ev_txt.slot.fallback_text.clone(), None)
                    }
                } else {
                    (
                        self.view_model.interpolate_text(&ev_txt.slot.fallback_text),
                        None,
                    )
                };
                if base_txt.is_empty() {
                    continue;
                }
                let fit_mode = match ev_txt.slot.text_fit.to_ascii_lowercase().as_str() {
                    "compact-fallback" | "compact" | "auto" => UiTextFit::CompactFallback,
                    "shrink" | "fit" => UiTextFit::Shrink,
                    "ellipsis" | "truncate" => UiTextFit::Ellipsis,
                    _ => UiTextFit::None,
                };
                let (fitted_txt, fitted_size, _, fit_tag) = fit_text_to_width_scaled(
                    &self.atlas,
                    &base_txt,
                    compact_opt.as_deref(),
                    ev_txt.scaled_font_size,
                    1.2,
                    rh_text::FontFamilyKind::Ui,
                    700,
                    0.0,
                    ev_txt.scaled_max_width,
                    fit_mode,
                    self.dpi_scale,
                );
                let styled_markup = if ev_txt.slot.outline_width > 0.01 {
                    let oc = ev_txt.slot.outline_color;
                    let hex = format!(
                        "#{:02X}{:02X}{:02X}",
                        (oc[0].clamp(0.0, 1.0) * 255.0) as u8,
                        (oc[1].clamp(0.0, 1.0) * 255.0) as u8,
                        (oc[2].clamp(0.0, 1.0) * 255.0) as u8,
                    );
                    format!(
                        "<outline={},{:.1}>{}</outline>",
                        hex, ev_txt.slot.outline_width, fitted_txt
                    )
                } else {
                    fitted_txt.clone()
                };
                let laid = layout_rich_text(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    &styled_markup,
                    Some(ev_txt.scaled_max_width),
                    ev_txt.slot.color,
                    fitted_size,
                    1.2,
                    rh_text::FontFamilyKind::Ui,
                    700,
                    ev_txt.slot.emissive,
                    0.0,
                    &ev_txt.slot.text_align,
                    ctx.style.rtl,
                    self.dpi_scale,
                    false, // Bone-attached `.rhmotion` text ALWAYS uses Track B MSDF so bone rotation/scale stays razor sharp!
                    self.time_s,
                    None,
                );
                let bx = snap(ev_txt.screen_center[0] - ev_txt.scaled_max_width * 0.5);
                let by = snap(ev_txt.screen_center[1] - laid.height * 0.5);
                let slot_xf = if ev_txt.rot_rad.abs() > 1e-4 {
                    let c = ev_txt.rot_rad.cos();
                    let s = ev_txt.rot_rad.sin();
                    let cx = ev_txt.screen_center[0];
                    let cy = ev_txt.screen_center[1];
                    let rot_m = Mat4 {
                        cols: [
                            [c, s, 0.0, 0.0],
                            [-s, c, 0.0, 0.0],
                            [0.0, 0.0, 1.0, 0.0],
                            [cx - cx * c + cy * s, cy - cx * s - cy * c, 0.0, 1.0],
                        ],
                    };
                    world_xf.mul_mat4(&rot_m)
                } else {
                    world_xf
                };
                Self::push_positioned_glyphs(
                    packet,
                    &laid.glyphs,
                    bx,
                    by,
                    parent_clip,
                    slot_xf.cols,
                    self.dpi_scale,
                    stencil,
                );
                let slot_rect = [bx, by, ev_txt.scaled_max_width, laid.height];
                self.push_synthesized_node(
                    packet,
                    ComputedNodeInfo {
                        id: format!("{}::text:{}", ctx.node_id, ev_txt.slot.name),
                        tag: "RhMotionTextSlot".into(),
                        rect: slot_rect,
                        hot_rect: slot_rect,
                        clip_rect: parent_clip,
                        world_transform: slot_xf.cols,
                        pointer_events: false,

                        on_click: None,
                        hit_contour: Vec::new(),
                        is_retainer: false,
                        retainer_redrawn: false,
                        color_rgba: ev_txt.slot.color,
                        text: Some(fitted_txt),
                        guide_id: format!("{}::text:{}", ctx.node_id, ev_txt.slot.name),
                        guide_i18n_key: ev_txt.slot.loc_key.clone(),
                        text_en: None,
                        reveal_chain: None,
                        stable_ref: format!("rm_txt_{}", ev_txt.slot.name),
                        is_popup_or_menu: false,
                        resolved_asset: None,
                        text_fit_applied: fit_tag,
                        layout_rect: None,
                    },
                );
            }
        }

        // Check if this `<Image>` is packed in `UiDynamicAtlas` (UI2-04: 1-DrawCall auto-batching!)
        let dynamic_atlas_entry = if ctx.tag.eq_ignore_ascii_case("Image") && w > 2.0 && h > 2.0 {
            ctx.image_key().and_then(|k| {
                self.dynamic_atlas
                    .get_and_touch(k, self.frame_counter)
                    .map(|entry| (k.to_string(), entry))
            })
        } else {
            None
        };

        // UI2-05: Multi-Texture Custom Slang UI Material (up to 6 textures + 8 uniforms + D24S8 stencil!)
        let is_custom_multi_tex_mat = ctx.style.material_textures.iter().any(|t| t.is_some())
            || ctx
                .style
                .ui_material
                .as_deref()
                .map(|m| {
                    let ml = m.to_ascii_lowercase();
                    ml.starts_with("custom:")
                        || matches!(
                            ml.as_str(),
                            "sdf_ramp_edge" | "sdf_fog_carve" | "tactical_map"
                        )
                })
                .unwrap_or(false);

        if is_custom_multi_tex_mat && w > 0.5 && h > 0.5 {
            let tex_keys: [String; 6] = std::array::from_fn(|idx| {
                ctx.style.material_textures[idx].clone().unwrap_or_default()
            });
            let mat_name = ctx
                .style
                .ui_material
                .clone()
                .unwrap_or_else(|| "sdf_ramp_edge".to_string());
            packet.commands.push(UiPassCommand::DrawCustomMaterial {
                node_id: ctx.node_id.clone(),
                rect,
                clip_rect: parent_clip,
                transform: world_xf.cols,
                material_name: mat_name,
                tex_keys,
                params: ctx.style.material_params,
                color: if ctx.style.background_color[3] > 0.001 {
                    ctx.style.background_color
                } else {
                    ctx.style.color
                },
                emissive: ctx.style.emissive,
                blend_mode: ctx.style.blend_mode,
                stencil,
            });
        }

        // Emit SDF Primitive when node has fill / gradient / border / shadow / backdrop-blur / ProgressRing / stencil mask
        // Skip redundant SDF when an `<Image>` is rendered directly by `UiDynamicAtlas` (which draws its own rounded corners & border in 1 DrawCall!)
        let skip_sdf_for_atlas = dynamic_atlas_entry.is_some()
            && !ctx.style.box_shadow.enabled
            && ctx.style.backdrop_blur <= 0.5
            && ctx.style.background_color[3] <= 0.001
            && ctx.style.gradient.kind == GradientKind::None;
        let is_stencil_mask_only = !stencil.color_write && stencil.op != UiStencilOp::None;
        let has_visual = !is_custom_multi_tex_mat
            && !skip_sdf_for_atlas
            && !ctx.tag.eq_ignore_ascii_case("Image")
            && (ctx.style.background_color[3] > 0.001
                || ctx.style.gradient.kind != GradientKind::None
                || ctx.style.border_width > 0.0
                || ctx.style.border_gradient.kind != GradientKind::None
                || ctx.style.box_shadow.enabled
                || ctx.style.backdrop_blur > 0.5
                || ctx.style.shape_override != 0
                || ctx.style.ui_material.is_some()
                || is_stencil_mask_only
                || ctx.tag.eq_ignore_ascii_case("ProgressRing"))
            || (!is_custom_multi_tex_mat
                && !skip_sdf_for_atlas
                && ctx.tag.eq_ignore_ascii_case("Image")
                && (ctx.style.background_color[3] > 0.001
                    || ctx.style.border_width > 0.0
                    || ctx.style.box_shadow.enabled
                    || ctx.style.backdrop_blur > 0.5));

        if has_visual && w > 0.5 && h > 0.5 {
            let mut eff_blur = 0.0;
            // Only a surviving fill sample can consume the backdrop. The same projected fragments
            // handle a hole in either the stencil writer or the glass itself.
            if ctx.style.backdrop_blur > 0.5
                && stencil_visible
                && stencil.color_write
                && (self.quality_tier == UiQualityTier::ForwardLiteLow
                    || target_stencil.backdrop_visible(bounds, &ctx, &mask, self.time_s))
            {
                eff_blur = ctx.style.backdrop_blur;
            }
            if eff_blur > 0.5 {
                match self.quality_tier {
                    UiQualityTier::DesktopQuality => {
                        packet.commands.push(UiPassCommand::BackdropBlur {
                            rect,
                            radius_px: eff_blur,
                            shared_quarter_res: false,
                        });
                        packet.retainer_stats.kawase_blur_passes += 1;
                    }
                    UiQualityTier::ForwardLiteHigh => {
                        if !*shared_kawase_used {
                            *shared_kawase_used = true;
                            packet.commands.push(UiPassCommand::BackdropBlur {
                                rect: [0.0, 0.0, self.env.viewport_w, self.env.viewport_h],
                                radius_px: eff_blur.min(12.0),
                                shared_quarter_res: true,
                            });
                            packet.retainer_stats.kawase_blur_passes += 1;
                        }
                    }
                    UiQualityTier::ForwardLiteLow => {
                        // Graceful frosted-tint + micro-noise fallback, 0 Kawase passes!
                        eff_blur = -1.0;
                    }
                }
            }
            let instance = sdf_instance(
                &ctx,
                rect,
                &world_xf,
                parent_clip,
                is_stencil_mask_only,
                eff_blur,
                self.time_s,
                eff_scale,
            );
            let unfilled_box = packet.paint_cursor() == body_start
                && instance.color0[3] == 0.0
                && instance.color1[3] == 0.0
                && ctx.style.ui_material.is_none()
                && eff_blur <= 0.5
                && !is_stencil_mask_only
                && !ctx.tag.eq_ignore_ascii_case("ProgressRing");
            let first = packet.sdf_instances.len() as u32;
            if let Some(coverage) = writer_coverage {
                packet.sdf_stencil_masks.insert(first, coverage.rows);
            }
            packet.sdf_instances.push(instance);
            // Coalesce adjacent SDF commands sharing BOTH blend_mode AND D24S8 stencil state!
            match packet.commands.last_mut() {
                Some(UiPassCommand::DrawSdfRange {
                    count,
                    blend_mode,
                    stencil: prev_st,
                    ..
                }) if *blend_mode == ctx.style.blend_mode && *prev_st == stencil => {
                    *count += 1;
                }
                _ => {
                    packet.commands.push(UiPassCommand::DrawSdfRange {
                        first,
                        count: 1,
                        blend_mode: ctx.style.blend_mode,
                        stencil,
                    });
                }
            }
            if unfilled_box {
                body_start = packet.paint_cursor();
            }
        }

        // A plain leaf has finished its body. Use the same diagnostics and
        // binding recorder, with no child, custom widget or overlay to visit.
        if capture
            && group.is_none()
            && ctx.text.is_none()
            && ctx.space == UiPanelSpace::ScreenHud2D
            && matches!(
                ctx.tag.as_str(),
                "Panel" | "ProgressRing" | "ProgressBar" | "Button" | "Text"
            )
            && ctx.style.overflow != UiOverflow::Scroll
            && ctx.attrs.is_empty()
            && taffy::TraversePartialTree::child_count(taffy, nid) == 0
        {
            let index = self.record_hit_and_diagnostics(
                &ctx,
                None,
                parent_access,
                parent_node_id,
                rect,
                [raw_ax, raw_ay, lay.size.width, lay.size.height],
                parent_clip,
                &world_xf,
                false,
                false,
                None,
                packet.paint_cursor() == body_start || ctx.style.opacity == 0.0,
                pending_hot_targets,
                packet,
            );
            if let Some((i, from)) = fragment {
                self.bound.remember(
                    i,
                    &ctx,
                    from,
                    packet,
                    index,
                    self.hit_entries.len() - 1,
                    parent_node_id,
                    parent_x,
                    parent_y,
                    parent_clip,
                    parent_xf,
                );
            }
            return;
        }

        if ctx.tag.eq_ignore_ascii_case("VectorMesh") && w > 2.0 && h > 2.0 {
            // UI2-05: Procedural `<VectorMesh>` widget (zero texture sampling, analytical AA stroke, radar chart / polygon!)
            // Emitted AFTER the node's own background/border SDF so CSS backgrounds do not draw over the vector mesh.
            let [bx, by, bw, bh] = transform_rect_bounds(&world_xf, rect);
            let mesh_clip = intersect_rects(parent_clip, [bx, by, bx + bw, by + bh]);
            emit_vector_mesh_node(
                &ctx,
                &self.view_model,
                rect,
                mesh_clip,
                world_xf.cols,
                stencil,
                packet,
            );
        }

        // Emit interactive `<Slider>` recessed track + active fill + circular thumb SDF!
        if ctx.tag.eq_ignore_ascii_case("Slider") && w > 8.0 && h > 4.0 {
            let dark = Self::is_light_text_theme(&ctx.style);
            let min_v = ctx
                .attrs
                .get("min")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.0);
            let max_v = ctx
                .attrs
                .get("max")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(1.0);
            let cur_v = ctx
                .attrs
                .get("__slider_vm")
                .or_else(|| ctx.attrs.get(":value"))
                .or_else(|| ctx.attrs.get("bind"))
                .and_then(|k| self.view_model.eval_float(k))
                .or_else(|| ctx.attrs.get("value").and_then(|s| s.parse::<f32>().ok()))
                .unwrap_or(min_v);
            let ratio = ((cur_v - min_v) / (max_v - min_v).max(1e-5)).clamp(0.0, 1.0);
            let track_h = 4.0f32;
            let knob_d = 12.0f32.min(h.max(8.0));
            let track_pad = knob_d * 0.5;
            let usable_w = (w - track_pad * 2.0).max(4.0);
            let track_x = rect[0] + track_pad;
            let track_y = rect[1] + (h - track_h) * 0.5;
            let fill_w = (usable_w * ratio).max(2.0);
            let track_bg = if dark {
                [0.16, 0.20, 0.27, 0.95]
            } else {
                [0.76, 0.80, 0.87, 0.95]
            };
            let track_border = if dark {
                [1.0, 1.0, 1.0, 0.12]
            } else {
                [0.06, 0.09, 0.16, 0.14]
            };
            let accent = if dark {
                [0.23, 0.51, 0.97, 0.98]
            } else {
                [0.145, 0.388, 0.922, 0.98]
            };
            // 1. Track rail
            Self::push_solid_sdf_quad(
                packet,
                [track_x, track_y, usable_w, track_h],
                [track_h * 0.5; 4],
                track_bg,
                parent_clip,
                world_xf.cols,
                stencil,
            );
            // 2. Active accent fill
            Self::push_solid_sdf_quad(
                packet,
                [track_x, track_y, fill_w, track_h],
                [track_h * 0.5; 4],
                accent,
                parent_clip,
                world_xf.cols,
                stencil,
            );
            // 3. Circular thumb handle
            let knob_x = track_x + usable_w * ratio - knob_d * 0.5;
            let knob_y = rect[1] + (h - knob_d) * 0.5;
            let k_first = packet.sdf_instances.len() as u32;
            packet.sdf_instances.push(UiSdfInstance {
                rect: [knob_x, knob_y, knob_d, knob_d],
                radii: [knob_d * 0.5; 4],
                color0: [0.98, 0.99, 1.0, 1.0],
                color1: [0.92, 0.95, 0.99, 1.0],
                border_color: accent,
                shadow_color: track_border,
                shape_params: [1.5, 0.0, 0.0, 0.0],
                shadow_grad: [std::f32::consts::FRAC_PI_2, 0.0, 1.5, 3.0],
                extra_fx: [0.0; 4],
                mat_ctrl: [0.0; 4],
                comp_ctrl: [0.0, ctx.style.opacity, 0.0, 0.0],
                clip_rect: parent_clip,
                transform: world_xf.cols,
                color2: [0.0; 4],
                border_color1: [0.0; 4],
                optical_fx: [0.0, 1.0, 0.0, 0.0],
            });
            packet.commands.push(UiPassCommand::DrawSdfRange {
                first: k_first,
                count: 1,
                blend_mode: UiBlendMode::Normal,
                stencil,
            });
        }

        // Emit `<Toggle>` (rounded pill switch track + elevated circular white thumb) & `<Checkbox>` (rounded square + vector checkmark)
        if (ctx.tag.eq_ignore_ascii_case("Toggle") || ctx.tag.eq_ignore_ascii_case("Checkbox"))
            && w > 8.0
            && h > 8.0
        {
            self.emit_toggle_or_checkbox_widget(
                &ctx,
                rect,
                parent_clip,
                &world_xf,
                stencil,
                packet,
            );
        }

        // Emit `<DragNumber>` (colored left axis pill + formatted tabular value + unit suffix + inline edit highlight)
        if ctx.tag.eq_ignore_ascii_case("DragNumber") && w > 8.0 && h > 8.0 {
            self.emit_drag_number_widget(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }

        // Emit `<ColorPicker>` (rounded color swatch + hex readout + optional HDR pill)
        if ctx.tag.eq_ignore_ascii_case("ColorPicker") && w > 16.0 && h > 8.0 {
            self.emit_color_picker_widget(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }

        // Emit `<Splitter>` resize grip indicator
        if ctx.tag.eq_ignore_ascii_case("Splitter") && w > 1.0 && h > 1.0 {
            let is_hot = self.hovered_id.as_deref() == Some(ctx.node_id.as_str())
                || self.active_id.as_deref() == Some(ctx.node_id.as_str());
            let grip_col = if is_hot {
                [0.23, 0.51, 0.97, 0.85]
            } else {
                [0.52, 0.58, 0.68, 0.25]
            };
            let is_horiz = w > h;
            let grip_rect = if is_horiz {
                let gw = (w * 0.28).clamp(24.0, 64.0);
                [
                    rect[0] + (w - gw) * 0.5,
                    rect[1] + (h - 2.0).max(0.0) * 0.5,
                    gw,
                    2.0,
                ]
            } else {
                let gh = (h * 0.28).clamp(24.0, 64.0);
                [
                    rect[0] + (w - 2.0).max(0.0) * 0.5,
                    rect[1] + (h - gh) * 0.5,
                    2.0,
                    gh,
                ]
            };
            Self::push_solid_sdf_quad(
                packet,
                grip_rect,
                [1.0; 4],
                grip_col,
                parent_clip,
                world_xf.cols,
                stencil,
            );
        }

        // Emit `<TimelineCanvas>` (time ruler + tracks + intervals + diamond keyframes + playhead)
        if ctx.tag.eq_ignore_ascii_case("TimelineCanvas") && w > 16.0 && h > 16.0 {
            self.emit_timeline_canvas(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }

        // Emit `<CurveEditor>`, `<UiStageCanvas>`, `<ColorRamp>`, `<CodeEditor>`, `<RadioButton>`, `<SplitButton>`, `<SegmentedControl>`, `<CollapsibleSection>`, `<TabBar>`, `<SearchBox>`
        if ctx.tag.eq_ignore_ascii_case("CurveEditor") && w > 16.0 && h > 16.0 {
            self.emit_curve_editor_canvas(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }
        if ctx.tag.eq_ignore_ascii_case("UiStageCanvas") && w > 16.0 && h > 16.0 {
            let src_key = ctx
                .attrs
                .get("source")
                .map(String::as_str)
                .unwrap_or("Vm.UiSt.StageJson");
            crate::stage_canvas::emit_stage_canvas_scene(
                self,
                &ctx.node_id,
                src_key,
                rect,
                parent_clip,
                world_xf.cols,
                stencil,
                packet,
            );
        }
        if ctx.tag.eq_ignore_ascii_case("ColorRamp") && w > 16.0 && h > 10.0 {
            self.emit_color_ramp_canvas(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }
        if ctx.tag.eq_ignore_ascii_case("CodeEditor") && w > 16.0 && h > 16.0 {
            self.emit_code_editor_widget(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }
        if ctx.tag.eq_ignore_ascii_case("RadioButton") && w > 8.0 && h > 8.0 {
            self.emit_radio_button_widget(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }
        if ctx.tag.eq_ignore_ascii_case("SplitButton") && w > 24.0 && h > 12.0 {
            self.emit_split_button_widget(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }
        if ctx.tag.eq_ignore_ascii_case("SegmentedControl") && w > 16.0 && h > 10.0 {
            self.emit_segmented_control_widget(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }
        if ctx.tag.eq_ignore_ascii_case("CollapsibleSection") && w > 16.0 && h > 16.0 {
            self.emit_collapsible_section_widget(
                &ctx,
                rect,
                parent_clip,
                &world_xf,
                stencil,
                packet,
            );
        }
        if ctx.tag.eq_ignore_ascii_case("TabBar") && w > 16.0 && h > 12.0 {
            self.emit_tab_bar_widget(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }
        if ctx.tag.eq_ignore_ascii_case("SearchBox") && w > 16.0 && h > 12.0 {
            self.emit_search_box_decorations(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }
        if ctx.tag.eq_ignore_ascii_case("RadarChart") && w > 24.0 && h > 24.0 {
            self.emit_radar_chart_widget(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }

        // Emit `<Image>`: either auto-batched into `UiDynamicAtlas` (1 DrawCall!) or standalone `TexturePreviewSlot`!
        if ctx.tag.eq_ignore_ascii_case("Image") && w > 2.0 && h > 2.0 {
            let flip_x = ctx.style.rtl && ctx.style.rtl_flip.unwrap_or(true);
            if let Some((_key, entry)) = dynamic_atlas_entry {
                let uv = if flip_x {
                    [entry.uv[2], entry.uv[1], entry.uv[0], entry.uv[3]]
                } else {
                    entry.uv
                };
                let first = packet.atlas_quads.len() as u32;
                packet.atlas_quads.push(UiAtlasQuadInstance {
                    rect,
                    uv,
                    tint: if ctx.style.color[3] > 0.001 {
                        ctx.style.color
                    } else {
                        [1.0, 1.0, 1.0, 1.0]
                    },
                    radii: ctx.style.border_radius,
                    border_color: ctx.style.border_color,
                    params: [
                        snap_stroke_dp(ctx.style.border_width, eff_scale),
                        ctx.style.opacity,
                        ctx.style.emissive,
                        0.0,
                    ],
                    clip_rect: parent_clip,
                    transform: world_xf.cols,
                });
                match packet.commands.last_mut() {
                    Some(UiPassCommand::DrawDynamicAtlasRange {
                        count,
                        blend_mode,
                        stencil: prev_st,
                        ..
                    }) if *blend_mode == ctx.style.blend_mode && *prev_st == stencil => {
                        *count += 1;
                    }
                    _ => {
                        packet.commands.push(UiPassCommand::DrawDynamicAtlasRange {
                            first,
                            count: 1,
                            blend_mode: ctx.style.blend_mode,
                            stencil,
                        });
                    }
                }
            } else if let Some(tex_key) = ctx
                .resolved_asset
                .clone()
                .or_else(|| ctx.attrs.get("src").cloned())
                .or_else(|| ctx.attrs.get("key").cloned())
            {
                let inset = if ctx.style.border_width <= 0.01 {
                    0.0
                } else {
                    (ctx.style.border_width + 1.0).min(w * 0.1).min(h * 0.1)
                };
                let inner = [
                    snap(rect[0] + inset),
                    snap(rect[1] + inset),
                    snap(rect[2] - inset * 2.0).max(1.0),
                    snap(rect[3] - inset * 2.0).max(1.0),
                ];
                let uv_rect = if flip_x {
                    [1.0f32, 0.0, 0.0, 1.0]
                } else {
                    [0.0f32, 0.0, 1.0, 1.0]
                };
                let inner_bounds = [inner[0], inner[1], inner[0] + inner[2], inner[1] + inner[3]];
                let img_clip = if mat4_is_pure_translation(&world_xf) {
                    intersect_rects(inner_bounds, parent_clip)
                } else {
                    parent_clip
                };
                packet.commands.push(UiPassCommand::TexturePreviewSlot {
                    node_id: ctx.node_id.clone(),
                    rect: inner,
                    tex_key,
                    graph_source: None,
                    clip_rect: img_clip,
                    uv_rect,
                    transform: world_xf.cols,
                    blend_mode: ctx.style.blend_mode,
                    stencil,
                });
            }
        }

        // Emit TexturePreview AFTER the slot's own SDF background/border so the live GPU texture draws ON TOP!
        let graph_semantic = ctx.attrs.get("graph-src");
        if ctx.tag.eq_ignore_ascii_case("TexturePreview")
            && w > 0.0
            && h > 0.0
            && (graph_semantic.is_some() || (w > 4.0 && h > 4.0))
        {
            let tex_key = ctx
                .attrs
                .get("src")
                .or_else(|| ctx.attrs.get("key"))
                .cloned()
                .unwrap_or_else(|| {
                    if graph_semantic.is_some() {
                        String::new()
                    } else {
                        "repro_preview".into()
                    }
                });
            let inset = if ctx.style.border_width <= 0.01 {
                0.0
            } else {
                (ctx.style.border_width + 2.0).min(w * 0.1).min(h * 0.1)
            };
            let inner = [
                snap(rect[0] + inset),
                snap(rect[1] + inset),
                snap(rect[2] - inset * 2.0).max(1.0),
                snap(rect[3] - inset * 2.0).max(1.0),
            ];
            let mut uv_rect = [0.0f32, 0.0, 1.0, 1.0];
            if let Some(uv_s) = ctx.attrs.get("uv-rect") {
                let parts: Vec<f32> = uv_s
                    .split(',')
                    .filter_map(|s| s.trim().parse::<f32>().ok())
                    .collect();
                if parts.len() == 4 {
                    uv_rect = [
                        parts[0].clamp(0.0, 1.0),
                        parts[1].clamp(0.0, 1.0),
                        parts[2].clamp(0.0, 1.0),
                        parts[3].clamp(0.0, 1.0),
                    ];
                }
            } else if let Some(zoom_s) = ctx.attrs.get("zoom") {
                if let Ok(z_raw) = zoom_s.trim().parse::<f32>() {
                    let zoom = z_raw.clamp(1.0, 16.0);
                    if zoom > 1.001 {
                        let pan_u = ctx
                            .attrs
                            .get("pan-x")
                            .and_then(|s| s.trim().parse::<f32>().ok())
                            .unwrap_or(0.5);
                        let pan_v = ctx
                            .attrs
                            .get("pan-y")
                            .and_then(|s| s.trim().parse::<f32>().ok())
                            .unwrap_or(0.5);
                        let half = 0.5 / zoom;
                        let cu = pan_u.clamp(half, 1.0 - half);
                        let cv = pan_v.clamp(half, 1.0 - half);
                        uv_rect = [cu - half, cv - half, cu + half, cv + half];
                    }
                }
            }
            let inner_bounds = [inner[0], inner[1], inner[0] + inner[2], inner[1] + inner[3]];
            let img_clip = if mat4_is_pure_translation(&world_xf) {
                intersect_rects(inner_bounds, parent_clip)
            } else {
                parent_clip
            };
            let needs_draw = graph_semantic.is_none_or(|semantic| {
                let draw_rect = self
                    .allow_graph_textures
                    .then(|| inputs.and_then(|view| view.color_extent(semantic)))
                    .flatten()
                    .map_or(inner, |(w, h)| fit_preview_rect(inner, w, h));
                ctx.style.opacity > 0.0
                    && !retainer::clipped_quad(&world_xf, draw_rect, parent_clip, footprint)
                        .is_empty()
            });
            if needs_draw {
                packet.has_graph_textures |= graph_semantic.is_some();
                self.emitted_graph_slots +=
                    usize::from(self.allow_graph_textures && graph_semantic.is_some());
                packet.commands.push(UiPassCommand::TexturePreviewSlot {
                    node_id: ctx.node_id.clone(),
                    rect: inner,
                    tex_key,
                    graph_source: graph_semantic.map(|semantic| UiGraphTexture {
                        semantic: semantic.clone(),
                        opacity: ctx.style.opacity,
                    }),
                    clip_rect: if graph_semantic.is_some() {
                        parent_clip
                    } else {
                        img_clip
                    },
                    uv_rect,
                    transform: world_xf.cols,
                    blend_mode: ctx.style.blend_mode,
                    stencil,
                });
            }
        }

        // Text and child elements decorate an interaction box independently of its body.
        let input_region = packet.paint_cursor() == body_start || ctx.style.opacity == 0.0;

        // Emit Tri-Track Adaptive Rich-Text Glyphs (Track A Coverage / Track B MSDF / Track C R8 SDF)
        // with Optical Vertical Centering (`UI2-06`), Layout-Aware Auto-Fit, real Taffy overflow audit,
        // CJK IME pre-edit composition underlines, and Multi-Line `RichTextEditor` selection/caret quads!
        let mut applied_fit_label: Option<String> = None;
        let mut rendered_text_override: Option<String> = None;
        let is_single_line_input = ctx.tag.eq_ignore_ascii_case("TextInput")
            || ctx.tag.eq_ignore_ascii_case("Input")
            || ctx.tag.eq_ignore_ascii_case("SearchBox")
            || (ctx.tag.eq_ignore_ascii_case("DragNumber")
                && self
                    .drag_number_edit
                    .as_ref()
                    .is_some_and(|e| e.node_id == ctx.node_id));
        let is_editor_widget =
            ctx.tag.eq_ignore_ascii_case("RichTextEditor") || is_single_line_input;
        let is_focused_editor =
            is_editor_widget && self.focused_id.as_deref() == Some(ctx.node_id.as_str());

        let (editor_pad_l, editor_pad_r) = if is_editor_widget {
            if ctx.tag.eq_ignore_ascii_case("DragNumber") {
                let (dl, dr) = self.drag_number_edit_insets(&ctx.attrs, ctx.style.font_size, w);
                (dl.max(lay.padding.left), dr.max(lay.padding.right))
            } else if ctx.tag.eq_ignore_ascii_case("SearchBox") {
                (
                    lay.padding.left + editor_gutter(&ctx.tag),
                    lay.padding.right.max(24.0),
                )
            } else {
                (
                    lay.padding.left + editor_gutter(&ctx.tag),
                    lay.padding.right,
                )
            }
        } else {
            (lay.padding.left, lay.padding.right)
        };
        let editor_inner_clip = intersect_rects(
            parent_clip,
            [
                ax + editor_pad_l,
                ay,
                (ax + w - editor_pad_r).max(ax + editor_pad_l + 4.0),
                ay + h,
            ],
        );

        let mut editor_vis_opt = None;
        if is_editor_widget {
            let pad_l = editor_pad_l;
            let pad_t = lay.padding.top;
            let content_w = (w - pad_l - editor_pad_r).max(16.0);
            let content_h = (h - lay.padding.top - lay.padding.bottom).max(1.0);
            let line_h = ctx.style.font_size * ctx.style.line_height;
            let single_v_off = if is_single_line_input && content_h > line_h {
                (content_h - line_h) * 0.5
            } else {
                0.0
            };
            let scroll_y = *self.scroll_offsets.get(&ctx.node_id).unwrap_or(&0.0);
            if let Some(ed) = self.text_editors.get_mut(&ctx.node_id) {
                ed.font_size = ctx.style.font_size;
                ed.line_height = ctx.style.line_height;
                ed.set_base_rtl(ctx.style.rtl);
                ed.scroll_y = scroll_y;
                if is_focused_editor {
                    ed.shape_for_input(
                        &self.atlas.engine,
                        ctx.text.as_deref().unwrap_or_default(),
                        ctx.style.font_size,
                        ctx.style.font_family,
                        ctx.style.font_weight,
                        ctx.style.letter_spacing,
                    );
                }
                let vis = ed.compute_visual_layout(
                    [
                        snap(ax + pad_l),
                        ay + pad_t + single_v_off,
                        content_w,
                        (content_h - single_v_off).max(1.0),
                    ],
                    ctx.style.font_size,
                    ctx.style.line_height,
                );
                if is_focused_editor {
                    let screen_ime = transform_rect_bounds(
                        &world_xf,
                        [
                            vis.ime_input_area.x,
                            vis.ime_input_area.y,
                            vis.ime_input_area.w,
                            vis.ime_input_area.h,
                        ],
                    );
                    self.active_ime_area = Some((
                        TextInputAreaRect::new(
                            screen_ime[0],
                            screen_ime[1],
                            screen_ime[2],
                            screen_ime[3],
                        ),
                        vis.ime_cursor_offset_dp,
                    ));
                }
                editor_vis_opt = Some(vis);
            }
        }

        // Emit selection highlight SDF quads behind glyphs for focused `<RichTextEditor>` / `<TextInput>` / `<DragNumber>`
        if let Some(ref vis) = editor_vis_opt {
            if is_focused_editor && !vis.selection_rects.is_empty() {
                let ed_clip = editor_inner_clip;
                let sel_col = [0.18, 0.48, 0.92, 0.42];
                for srect in &vis.selection_rects {
                    Self::push_solid_sdf_quad(
                        packet,
                        *srect,
                        [2.0; 4],
                        sel_col,
                        ed_clip,
                        world_xf.cols,
                        stencil,
                    );
                }
            }
        }

        if let Some(ref text) = ctx.text {
            let pad_l = lay.padding.left;
            let pad_t = lay.padding.top;
            let toggle_ind_off = if ctx.tag.eq_ignore_ascii_case("Toggle") {
                42.0
            } else if ctx.tag.eq_ignore_ascii_case("Checkbox")
                || ctx.tag.eq_ignore_ascii_case("RadioButton")
            {
                22.0
            } else if ctx.tag.eq_ignore_ascii_case("SearchBox") {
                20.0
            } else {
                0.0
            };
            let content_w = (w - lay.padding.left - lay.padding.right - toggle_ind_off).max(16.0);
            let content_h = (h - lay.padding.top - lay.padding.bottom).max(1.0);
            let is_vertical_rl = !is_editor_widget
                && ctx.style.writing_mode == crate::style::WritingMode::VerticalRl;
            let (fit_text, fit_font_size, measured_after, fit_tag) = if is_editor_widget {
                let m = measure_rich_text_bounds_scaled(
                    &self.atlas,
                    text,
                    None,
                    ctx.style.font_size,
                    ctx.style.line_height,
                    ctx.style.font_family,
                    ctx.style.font_weight,
                    ctx.style.letter_spacing,
                    self.dpi_scale,
                )
                .0;
                (text.clone(), ctx.style.font_size, m, None)
            } else if is_vertical_rl {
                let m = measure_vertical_rl_bounds_scaled(
                    &self.atlas,
                    text,
                    if ctx.style.white_space_nowrap {
                        None
                    } else {
                        Some(content_h)
                    },
                    ctx.style.font_size,
                    ctx.style.line_height,
                    ctx.style.font_family,
                    ctx.style.font_weight,
                    ctx.style.letter_spacing,
                    self.dpi_scale,
                )
                .0;
                (text.clone(), ctx.style.font_size, m, None)
            } else {
                fit_text_to_width_scaled(
                    &self.atlas,
                    text,
                    ctx.details().compact_text.as_deref(),
                    ctx.style.font_size,
                    ctx.style.line_height,
                    ctx.style.font_family,
                    ctx.style.font_weight,
                    ctx.style.letter_spacing,
                    content_w,
                    ctx.style.text_fit,
                    self.dpi_scale,
                )
            };
            applied_fit_label = fit_tag;
            if !matches!(ctx.style.text_fit, crate::style::UiTextFit::Ellipsis) {
                rendered_text_override = Some(fit_text.clone());
            }

            // Record real Taffy + rh_text overflow audit entry (`G-L10N-04`):
            // Only flag single-line constrained overflows where measured text genuinely exceeds inner box width!
            let is_fixed_width = !matches!(ctx.style.width, crate::style::UiLength::Auto)
                || !matches!(ctx.style.max_width, crate::style::UiLength::Auto);
            let is_single_line_widget = ctx.tag.eq_ignore_ascii_case("Button")
                || (!ctx.tag.eq_ignore_ascii_case("RichTextEditor")
                    && matches!(ctx.style.overflow, UiOverflow::Hidden))
                || (!ctx.tag.eq_ignore_ascii_case("RichTextEditor")
                    && is_fixed_width
                    && lay.size.height < fit_font_size * ctx.style.line_height * 1.85);
            let overflowed = !is_editor_widget
                && !is_vertical_rl
                && is_single_line_widget
                && measured_after > content_w + 3.0;
            packet.l10n_overflows.push(UiTextLayoutOverflow {
                node_id: ctx.node_id.clone(),
                text: fit_text.clone(),
                content_width_px: content_w,
                measured_text_width_px: measured_after,
                font_size_px: fit_font_size,
                text_fit: format!("{:?}", ctx.style.text_fit),
                overflowed,
            });

            let allow_coverage =
                ctx.style.transforms.is_empty() && mat4_is_pure_translation(&world_xf);
            let wrap_w = if is_editor_widget || ctx.style.white_space_nowrap {
                None
            } else {
                Some(content_w)
            };
            let mut laid = if is_vertical_rl {
                let wrap_h = if ctx.style.white_space_nowrap {
                    None
                } else {
                    Some(content_h)
                };
                layout_vertical_rl_glyphs(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    Some(&mut self.sdf_r8_atlas),
                    &fit_text,
                    Some(content_w),
                    wrap_h,
                    ctx.style.color,
                    fit_font_size,
                    ctx.style.line_height,
                    ctx.style.font_family,
                    ctx.style.font_weight,
                    ctx.style.emissive,
                    ctx.style.letter_spacing,
                    self.dpi_scale,
                    allow_coverage,
                    ctx.style.font_render,
                    ctx.style.text_outline_color,
                    ctx.style.text_outline_width,
                    ctx.style.text_shadow,
                    self.time_s,
                )
            } else {
                layout_rich_text_v2(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    Some(&mut self.sdf_r8_atlas),
                    &fit_text,
                    wrap_w,
                    ctx.style.color,
                    fit_font_size,
                    ctx.style.line_height,
                    ctx.style.font_family,
                    ctx.style.font_weight,
                    ctx.style.emissive,
                    ctx.style.letter_spacing,
                    ctx.text_alignment(),
                    ctx.style.rtl,
                    self.dpi_scale,
                    allow_coverage,
                    ctx.style.font_render,
                    ctx.style.text_outline_color,
                    ctx.style.text_outline_width,
                    ctx.style.text_shadow,
                    self.time_s,
                    None,
                )
            };
            if let Some(bot) = ctx.style.text_gradient_bot {
                for g in &mut laid.glyphs {
                    if g.color_top == ctx.style.color && g.color_bot == g.color_top {
                        g.color_bot = bot;
                    }
                }
            }
            // UI2-06: Optical vertical centering inside buttons, pills, badges & centered containers (never multi-line editors or vertical-rl)!
            let child_cnt = taffy.children(nid).map(|c| c.len()).unwrap_or(0);
            let wants_vcenter = !is_vertical_rl
                && !ctx.tag.eq_ignore_ascii_case("RichTextEditor")
                && (ctx.tag.eq_ignore_ascii_case("Button")
                    || is_single_line_input
                    || ctx.style.align_items == "center"
                    || ctx.style.justify_content == "center"
                    || (!is_editor_widget
                        && laid.height < content_h - 0.5
                        && !fit_text.contains('\n')
                        && child_cnt == 0));
            let v_off = if wants_vcenter && content_h > laid.height {
                (content_h - laid.height) * 0.5
            } else {
                0.0
            };
            let ed_scroll_y = if ctx.tag.eq_ignore_ascii_case("RichTextEditor") {
                *self.scroll_offsets.get(&ctx.node_id).unwrap_or(&0.0)
            } else {
                0.0
            };
            let text_ox = if is_editor_widget {
                snap(ax + editor_pad_l)
            } else {
                snap(ax + pad_l + toggle_ind_off)
            };
            let text_oy = snap(ay + pad_t + v_off - ed_scroll_y);
            let glyph_clip = if is_editor_widget {
                editor_inner_clip
            } else if ctx.style.white_space_nowrap
                && matches!(ctx.style.overflow, UiOverflow::Hidden)
            {
                intersect_rects(
                    parent_clip,
                    [ax, ay, (ax + w - lay.padding.right).max(ax), ay + h],
                )
            } else {
                parent_clip
            };
            Self::push_positioned_glyphs(
                packet,
                &laid.glyphs,
                text_ox,
                text_oy,
                glyph_clip,
                world_xf.cols,
                self.dpi_scale,
                stencil,
            );
            // Emit rich-text inline `<icon=key/>` quads via UiDynamicAtlas or TexturePreviewSlot!
            for (icon_key, irel, icon_tint) in &laid.inline_icons {
                let ir = [
                    snap(text_ox + irel[0]),
                    snap(text_oy + irel[1]),
                    snap(irel[2]).max(1.0),
                    snap(irel[3]).max(1.0),
                ];
                if let Some(entry) = self
                    .dynamic_atlas
                    .get_and_touch(icon_key, self.frame_counter)
                {
                    let first_q = packet.atlas_quads.len() as u32;
                    packet.atlas_quads.push(UiAtlasQuadInstance {
                        rect: ir,
                        uv: entry.uv,
                        tint: *icon_tint,
                        radii: [0.0; 4],
                        border_color: [0.0; 4],
                        params: [0.0, ctx.style.opacity, ctx.style.emissive, 0.0],
                        clip_rect: parent_clip,
                        transform: world_xf.cols,
                    });
                    match packet.commands.last_mut() {
                        Some(UiPassCommand::DrawDynamicAtlasRange {
                            count,
                            blend_mode,
                            stencil: prev_st,
                            ..
                        }) if *blend_mode == ctx.style.blend_mode && *prev_st == stencil => {
                            *count += 1;
                        }
                        _ => {
                            packet.commands.push(UiPassCommand::DrawDynamicAtlasRange {
                                first: first_q,
                                count: 1,
                                blend_mode: ctx.style.blend_mode,
                                stencil,
                            });
                        }
                    }
                } else {
                    packet.commands.push(UiPassCommand::TexturePreviewSlot {
                        node_id: format!("{}::icon:{}", ctx.node_id, icon_key),
                        rect: ir,
                        tex_key: icon_key.clone(),
                        graph_source: None,
                        clip_rect: parent_clip,
                        uv_rect: [0.0, 0.0, 1.0, 1.0],
                        transform: world_xf.cols,
                        blend_mode: ctx.style.blend_mode,
                        stencil,
                    });
                }
            }
        }

        // Emit focused editor IME dotted/target-clause underlines & live caret quad on top of glyphs!
        if let Some(ref vis) = editor_vis_opt {
            if is_focused_editor {
                let ed_clip = intersect_rects(
                    parent_clip,
                    [
                        ax + editor_pad_l,
                        ay,
                        (ax + w - editor_pad_r + 2.0)
                            .min(ax + w)
                            .max(ax + editor_pad_l + 4.0),
                        ay + h,
                    ],
                );
                for seg in &vis.ime_underline_segments {
                    let col = if seg.is_target_clause {
                        [0.0, 0.94, 1.0, 1.0]
                    } else {
                        [0.72, 0.86, 1.0, 0.88]
                    };
                    Self::push_solid_sdf_quad(
                        packet,
                        seg.rect,
                        [0.8; 4],
                        col,
                        ed_clip,
                        world_xf.cols,
                        stencil,
                    );
                }
                Self::push_solid_sdf_quad(
                    packet,
                    vis.caret_rect,
                    [1.0; 4],
                    [0.0, 0.94, 1.0, 0.96],
                    ed_clip,
                    world_xf.cols,
                    stencil,
                );
            }
        }

        let mut diag_ctx = std::borrow::Cow::Borrowed(ctx.as_ref());
        if is_editor_widget {
            diag_ctx
                .to_mut()
                .attrs
                .insert("__pad_l".into(), format!("{:.2}", lay.padding.left));
            diag_ctx
                .to_mut()
                .attrs
                .insert("__pad_t".into(), format!("{:.2}", lay.padding.top));
        }
        if let Some(rt) = rendered_text_override {
            diag_ctx.to_mut().text = Some(rt);
        }
        let access_index = packet.accessibility_snapshot.nodes.len();
        let node_index = self.record_hit_and_diagnostics(
            &diag_ctx,
            Self::button_caption(taffy, nid, &diag_ctx),
            parent_access,
            parent_node_id,
            rect,
            [raw_ax, raw_ay, lay.size.width, lay.size.height],
            if stencil_visible {
                parent_clip
            } else {
                [0.0; 4]
            },
            &world_xf,
            is_retainer,
            retainer_redrawn,
            applied_fit_label,
            input_region,
            pending_hot_targets,
            packet,
        );

        if let Some((i, from)) = fragment {
            self.bound.remember(
                i,
                &ctx,
                from,
                packet,
                node_index,
                self.hit_entries.len() - 1,
                parent_node_id,
                parent_x,
                parent_y,
                parent_clip,
                parent_xf,
            );
        }
        let pointer_start = pointer_start.filter(|_| packet.nodes[node_index].accepts_pointer());
        if stencil_visible && !self.extension.paint.is_empty() {
            self.emit_extension(
                &ctx,
                rect,
                parent_clip,
                &world_xf,
                stencil,
                packet,
                node_index,
            );
        }

        // Emit `<NodeGraphCanvas>` AFTER recording parent node so `<NodeTemplate>` child buttons sit above canvas in hit-testing!
        if ctx.tag.eq_ignore_ascii_case("NodeGraphCanvas") && w > 16.0 && h > 16.0 {
            self.emit_node_graph_canvas(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }

        // Emit O(visible_rows) `<VirtualTreeDataGrid>` / `<TreeDataGrid>` header & visible rows AFTER recording parent `treegrid` node!
        if (ctx.tag.eq_ignore_ascii_case("VirtualTreeDataGrid")
            || ctx.tag.eq_ignore_ascii_case("TreeDataGrid"))
            && w > 8.0
            && h > 8.0
        {
            self.emit_virtual_tree_data_grid(&ctx, rect, parent_clip, &world_xf, stencil, packet);
        }

        if self.collect_resolved_stencil_clips && (!stencil.color_write || mask.is_some()) {
            let coverage = if stencil.color_write {
                mask.clone().unwrap_or_default()
            } else {
                Arc::default()
            };
            packet.resolved_stencil_clips.push(UiResolvedStencilClip {
                sdfs: first_sdf..packet.sdf_instances.len(),
                nodes: first_node..packet.nodes.len(),
                coverage,
            });
        }
        if mask.is_some() {
            for (_, hit) in &mut self.hit_entries[first_hit..] {
                hit.input_mask = mask.clone();
            }
        }

        // Compute child clip rect (for overflow: hidden | scroll)
        let child_clip = if is_retainer
            || matches!(ctx.style.overflow, UiOverflow::Hidden | UiOverflow::Scroll)
        {
            let [x, y, w, h] = transform_rect_bounds(&world_xf, rect);
            intersect_rects(parent_clip, [x, y, x + w, y + h])
        } else {
            parent_clip
        };

        // Recurse children sorted by z_index, applying scroll offset for `overflow: scroll` & sub-row VirtualList!
        let child_scroll_y = if ctx.tag.eq_ignore_ascii_case("VirtualList") {
            ctx.virtual_sub_offset_y
        } else if ctx.style.overflow == UiOverflow::Scroll {
            -*self.scroll_offsets.get(&ctx.node_id).unwrap_or(&0.0)
        } else {
            0.0
        };
        let enclosing_scope = target_stencil.scope;
        if !is_retainer {
            target_stencil.scope = enclosing_scope.including(group_stencil);
        }
        self.emit_overflow_tab_nodes(&ctx, rect, parent_clip, &world_xf, packet, true);
        if let Ok(mut children) = taffy.children(nid) {
            if children.len() >= 16 {
                let parent = &mut packet.accessibility_snapshot.nodes[access_index];
                parent.children_ids.reserve(children.len());
                parent.children_dom_ids.reserve(children.len());
            }
            children.sort_by_key(|&c| {
                taffy
                    .get_node_context(c)
                    .map(|x| x.style.z_index)
                    .unwrap_or(0)
            });
            let mut max_child_bottom = 0.0f32;
            let mut max_child_right = 0.0f32;
            for cid in children {
                if ctx.style.overflow == UiOverflow::Scroll
                    && let Ok(clay) = taffy.layout(cid)
                {
                    max_child_bottom = max_child_bottom.max(clay.location.y + clay.size.height);
                    max_child_right = max_child_right.max(clay.location.x + clay.size.width);
                }
                self.emit_subtree(
                    taffy,
                    cid,
                    Some(access_index),
                    Some(ctx.node_id.as_str()),
                    raw_ax,
                    raw_ay + child_scroll_y,
                    child_clip,
                    world_xf,
                    footprint,
                    inputs,
                    dt,
                    shared_kawase_used,
                    target_stencil,
                    pending_hot_targets,
                    packet,
                );
            }
            if ctx.tag.eq_ignore_ascii_case("VirtualList") {
                let count_key = ctx
                    .attrs
                    .get("source")
                    .map(String::as_str)
                    .unwrap_or("Vm.Items");
                let count = self
                    .view_model
                    .lists
                    .get(count_key)
                    .map(|v| v.len())
                    .or_else(|| self.view_model.list_counts.get(count_key).copied())
                    .unwrap_or(0);
                let item_h = ctx
                    .attrs
                    .get("item-height")
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or(32.0)
                    .max(12.0);
                self.emit_scrollbars_for_node(
                    &ctx.node_id,
                    rect,
                    w,
                    count as f32 * item_h,
                    parent_clip,
                    &world_xf,
                    stencil,
                    packet,
                );
            } else if ctx.style.overflow == UiOverflow::Scroll {
                self.emit_scrollbars_for_node(
                    &ctx.node_id,
                    rect,
                    max_child_right + lay.padding.right,
                    max_child_bottom + lay.padding.bottom,
                    parent_clip,
                    &world_xf,
                    stencil,
                    packet,
                );
            }
        }
        if ctx.tag.eq_ignore_ascii_case("RichTextEditor") {
            if let Some(vis) = editor_vis_opt.as_ref() {
                self.emit_scrollbars_for_node(
                    &ctx.node_id,
                    rect,
                    w,
                    vis.total_height + lay.padding.top + lay.padding.bottom,
                    parent_clip,
                    &world_xf,
                    stencil,
                    packet,
                );
            }
        }
        self.emit_overflow_tab_nodes(&ctx, rect, parent_clip, &world_xf, packet, false);
        if let Some((slot, first)) = group {
            self.bound.group(
                slot,
                nid,
                first,
                packet,
                first_node,
                first_hit,
                parent_node_id,
                parent_x,
                parent_y,
                parent_clip,
                parent_xf,
                [lay.location.x, lay.location.y],
            );
        }

        target_stencil.scope = enclosing_scope;
        if let Some((
            rid,
            hash,
            first,
            first_scrollbar_hit,
            first_synth_node,
            first_synth_hit,
            vr_total0,
            vr_inst0,
            first_pkt_node,
            first_a11y_tree,
            first_a11y_node,
            first_hot_target,
        )) = retainer_update
        {
            let mut regions = HashSet::new();
            let mut has_painted_target = false;
            for ((node, style), &input_only) in self.hit_entries[first..]
                .iter()
                .zip(&self.input_regions[first..])
            {
                if input_only {
                    regions.insert(node.id.clone());
                }
                has_painted_target |= node.accepts_pointer()
                    && (!input_only || (style.border_width > 0.0 && style.border_alpha > 0.0));
            }
            self.clip_group_input(first_hit, footprint);
            let cacheable = !(self.emitted_graph_slots != graph_slots_before_group
                || self.quality_tier == UiQualityTier::DesktopQuality
                    && packet.retainer_stats.kawase_blur_passes != captures_before_group);
            if !cacheable {
                self.retainer_hashes.remove(&rid);
                self.retainer_synth_cache.remove(&rid);
                self.retainer_cpu_cache.remove(&rid);
            } else {
                let vr_tot = packet
                    .retainer_stats
                    .total_virtual_rows
                    .saturating_sub(vr_total0);
                let vr_inst = packet
                    .retainer_stats
                    .instantiated_virtual_rows
                    .saturating_sub(vr_inst0);
                self.retainer_hashes
                    .insert(rid, (hash, Arc::new(regions), has_painted_target));
                self.retainer_synth_cache.insert(
                    rid,
                    RetainerSynthCache {
                        hash,
                        nodes: Arc::new(self.frame_synth_nodes[first_synth_node..].to_vec()),
                        hits: Arc::new(self.frame_synth_hits[first_synth_hit..].to_vec()),
                        scrollbar_hits: Arc::new(
                            self.scrollbar_hits[first_scrollbar_hit..].to_vec(),
                        ),
                        total_virtual_rows: vr_tot,
                        instantiated_virtual_rows: vr_inst,
                    },
                );
                let cpu_hits: Vec<(UiNodeSnapshot, HitStyle, bool)> = self.hit_entries[first..]
                    .iter()
                    .zip(&self.input_regions[first..])
                    .map(|((info, hs), &inp)| (info.clone(), hs.clone(), inp))
                    .collect();
                self.retainer_cpu_cache.insert(
                    rid,
                    RetainerCpuCache {
                        hash,
                        rect,
                        world_xf: world_xf.cols,
                        parent_clip,
                        focused_id: self.focused_id.clone(),
                        has_hot_target: pending_hot_targets.len() > first_hot_target,
                        nodes: Arc::new(packet.nodes[first_pkt_node..].to_vec()),
                        hits: Arc::new(cpu_hits),
                        scrollbar_hits: Arc::new(
                            self.scrollbar_hits[first_scrollbar_hit..].to_vec(),
                        ),
                        a11y_tree: Arc::new(packet.accessibility_tree[first_a11y_tree..].to_vec()),
                        a11y_nodes: Arc::new(
                            packet.accessibility_snapshot.nodes[first_a11y_node..].to_vec(),
                        ),
                        total_virtual_rows: vr_tot,
                        instantiated_virtual_rows: vr_inst,
                    },
                );
            }
            packet
                .commands
                .push(UiPassCommand::EndRetainer { retainer_id: rid });
            let painted = target_stencil.take_paint();
            parent_stencil.blit(group_stencil, painted, group_opacity, ctx.style.blend_mode);
            packet.commands.push(UiPassCommand::BlitRetainer {
                retainer_id: rid,
                node_id: ctx.node_id.clone(),
                rect,
                dirty_redrawn: true,
                opacity: group_opacity,
                blend_mode: ctx.style.blend_mode,
                material_id: material_name_to_id(ctx.style.ui_material.as_deref()) as u32,
                material_params: ctx.style.material_params,
                transform: world_xf.cols,
                stencil: group_draw_stencil,
            });
        }
        if let Some(start) = pointer_start
            && (!input_region || (ctx.style.border_width > 0.0 && ctx.style.border_color[3] > 0.0))
        {
            packet.pointer_paints.push(PointerPaint {
                id: ctx.node_id.clone(),
                start,
                end: DrawBoundary::at(&packet.commands),
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_solid_sdf_quad(
        packet: &mut UiRenderPacket,
        rect: [f32; 4],
        radii: [f32; 4],
        color: [f32; 4],
        clip_rect: [f32; 4],
        transform: [[f32; 4]; 4],
        stencil: UiStencilState,
    ) {
        let first = packet.sdf_instances.len() as u32;
        packet.sdf_instances.push(UiSdfInstance {
            rect,
            radii,
            color0: color,
            color1: color,
            border_color: [0.0; 4],
            shadow_color: [0.0; 4],
            shape_params: [0.0, 0.0, 0.0, 0.0],
            shadow_grad: [0.0; 4],
            extra_fx: [0.0; 4],
            mat_ctrl: [0.0; 4],
            comp_ctrl: [0.0, 1.0, 0.0, 0.0],
            clip_rect,
            transform,
            color2: [0.0; 4],
            border_color1: [0.0; 4],
            optical_fx: [0.0, 1.0, 0.0, 0.0],
        });
        match packet.commands.last_mut() {
            Some(UiPassCommand::DrawSdfRange {
                count,
                blend_mode,
                stencil: prev_st,
                ..
            }) if *blend_mode == UiBlendMode::Normal && *prev_st == stencil => {
                *count += 1;
            }
            _ => packet.commands.push(UiPassCommand::DrawSdfRange {
                first,
                count: 1,
                blend_mode: UiBlendMode::Normal,
                stencil,
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_bordered_sdf_quad(
        packet: &mut UiRenderPacket,
        rect: [f32; 4],
        radii: [f32; 4],
        color: [f32; 4],
        border_color: [f32; 4],
        border_width: f32,
        clip_rect: [f32; 4],
        transform: [[f32; 4]; 4],
        stencil: UiStencilState,
    ) {
        let first = packet.sdf_instances.len() as u32;
        packet.sdf_instances.push(UiSdfInstance {
            rect,
            radii,
            color0: color,
            color1: color,
            border_color,
            shadow_color: [0.0; 4],
            shape_params: [border_width, 0.0, 0.0, 0.0],
            shadow_grad: [0.0; 4],
            extra_fx: [0.0; 4],
            mat_ctrl: [0.0; 4],
            comp_ctrl: [0.0, 1.0, 0.0, 0.0],
            clip_rect,
            transform,
            color2: [0.0; 4],
            border_color1: [0.0; 4],
            optical_fx: [0.0, 1.0, 0.0, 0.0],
        });
        match packet.commands.last_mut() {
            Some(UiPassCommand::DrawSdfRange {
                count,
                blend_mode,
                stencil: prev_st,
                ..
            }) if *blend_mode == UiBlendMode::Normal && *prev_st == stencil => {
                *count += 1;
            }
            _ => packet.commands.push(UiPassCommand::DrawSdfRange {
                first,
                count: 1,
                blend_mode: UiBlendMode::Normal,
                stencil,
            }),
        }
    }

    fn ensure_node_ref(&mut self, guide_id: &str) -> &str {
        use hashbrown::hash_map::EntryRef;
        use std::fmt::Write as _;
        let text = match self.stable_ref_map.entry_ref(guide_id) {
            EntryRef::Occupied(entry) => entry.into_mut(),
            EntryRef::Vacant(entry) => {
                self.next_ref_counter += 1;
                let mut r = arrayvec::ArrayString::new();
                write!(&mut r, "e{}", self.next_ref_counter).expect("u32 reference fits");
                entry.insert_with_key(guide_id.into(), r)
            }
        };
        text.as_str()
    }

    pub(super) fn push_accessibility_child(
        &self,
        packet: &mut UiRenderPacket,
        parent_id: Option<&str>,
        node: AccessibilityNode,
    ) {
        self.push_accessibility_child_at(packet, None, parent_id, node);
    }

    fn push_accessibility_child_at(
        &self,
        packet: &mut UiRenderPacket,
        parent: Option<usize>,
        parent_id: Option<&str>,
        node: AccessibilityNode,
    ) {
        if node.focusable {
            packet.accessibility_tree.push(UiAccessibilityNode {
                id: node.dom_id.clone(),
                role: node.role.as_str().to_string(),
                label: node.name.clone(),
                value: node.value.clone(),
                checked: node.checked,
                expanded: node.expanded,
                actions: node.actions.clone(),
                bounds: node.bounds,
                focusable: node.focusable,
                focused: node.focused,
                disabled: node.disabled,
            });
        }
        if let Some(pid) = parent_id {
            // The ordinary recursive walk knows the parent's index. Standalone
            // fragments and synthesized children may not have a parent here.
            let nodes = &mut packet.accessibility_snapshot.nodes;
            let index = parent
                .filter(|&i| nodes.get(i).is_some_and(|n| n.dom_id == pid))
                .or_else(|| nodes.iter().position(|n| n.dom_id == pid || n.id == pid));
            if let Some(i) = index {
                let pnode = &mut nodes[i];
                pnode.children_ids.push(node.node_id);
                pnode.children_dom_ids.push(node.dom_id.clone());
            }
        }
        packet.accessibility_snapshot.nodes.push(node);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_subtree_hits_only(
        &mut self,
        taffy: &tf::TaffyTree<LayoutNodeContext>,
        nid: tf::NodeId,
        parent_access: Option<usize>,
        parent_node_id: Option<&str>,
        parent_x: f32,
        parent_y: f32,
        parent_clip: [f32; 4],
        parent_xf: Mat4,
        parent_footprint: &[[f32; 2]],
        parent_stencil: &mut StencilCoverage,
        is_retainer: bool,
        retainer_redrawn: bool,
        input_regions: &HashSet<String>,
        pending_hot_targets: &mut Vec<(usize, String)>,
        packet: &mut UiRenderPacket,
    ) {
        let Ok(lay) = taffy.layout(nid) else { return };
        let Some(ctx) = taffy.get_node_context(nid) else {
            return;
        };
        let mut ctx = std::borrow::Cow::Borrowed(ctx);
        let eff_scale = normalize_dpi_scale(self.dpi_scale);
        let snap = |v: f32| snap_dp_to_physical_px(v, eff_scale);
        if ctx
            .world_slot
            .is_some_and(|i| self.world_bindings.slot(i as usize).suppressed())
        {
            return;
        }
        let (raw_ax, raw_ay) = ctx.layout_origin(lay, parent_x, parent_y);
        let parent_xf = if ctx.screen_anchor.is_some() {
            Mat4::IDENTITY
        } else {
            parent_xf
        };
        let ax = snap(raw_ax);
        let ay = snap(raw_ay);
        let x1 = snap(raw_ax + lay.size.width);
        let y1 = snap(raw_ay + lay.size.height);
        let mut w = (x1 - ax).max(0.0);
        let mut h = (y1 - ay).max(0.0);
        if lay.size.width > 0.001 && lay.size.width <= 3.0 {
            w = snap_stroke_dp(lay.size.width, eff_scale);
        }
        if lay.size.height > 0.001 && lay.size.height <= 3.0 {
            h = snap_stroke_dp(lay.size.height, eff_scale);
        }
        let rect = [ax, ay, w, h];
        let world_xf = if ctx.style.transforms.is_empty() {
            parent_xf
        } else {
            parent_xf.mul_mat4(&build_node_transform_4x4(
                ax,
                ay,
                w,
                h,
                ctx.style.transform_origin,
                &ctx.style.transforms,
            ))
        };
        let first_hit = self.hit_entries.len();
        let group = ctx.style.layer == UiLayerMode::Retainer;
        let stencil = ctx.style.stencil_state();
        let bounds = Footprint {
            xf: &world_xf,
            rect,
            clip: parent_clip,
            parent: parent_footprint,
            dpi: self.dpi_scale,
        };
        let mask = parent_stencil.mask(stencil, bounds);
        let permits = mask.as_ref().is_none_or(|parts| !parts.is_empty());
        let parent_clip = if ctx.style.opacity <= 0.0 || (group && !permits) {
            [0.0; 4]
        } else {
            parent_clip
        };
        let footprint =
            group.then(|| retainer::clipped_quad(&world_xf, rect, parent_clip, parent_footprint));
        let inherited = footprint.as_deref().unwrap_or(parent_footprint);
        let mut local_stencil;
        let drawable = parent_clip[0] < parent_clip[2]
            && parent_clip[1] < parent_clip[3]
            && (!group || !inherited.is_empty());
        let group_opacity = ctx.style.opacity;
        let target_stencil = if group {
            ctx.to_mut().style.opacity = 1.0;
            local_stencil =
                parent_stencil.attachment(mask.clone(), stencil, inherited, self.dpi_scale);
            &mut local_stencil
        } else {
            &mut *parent_stencil
        };
        if drawable {
            target_stencil.write(
                if group {
                    UiStencilState::default()
                } else {
                    stencil
                },
                bounds,
                &ctx,
                &mask,
                self.time_s,
            );
        }
        let input_region = input_regions.contains(&ctx.node_id);
        // This walk emits the same parent-first accessibility tree as paint.
        let access_index = packet.accessibility_snapshot.nodes.len();
        self.record_hit_and_diagnostics(
            &ctx,
            Self::button_caption(taffy, nid, &ctx),
            parent_access,
            parent_node_id,
            rect,
            [raw_ax, raw_ay, lay.size.width, lay.size.height],
            if permits { parent_clip } else { [0.0; 4] },
            &world_xf,
            is_retainer,
            retainer_redrawn,
            None,
            input_region,
            pending_hot_targets,
            packet,
        );
        let child_clip = if group && inherited.is_empty() {
            [0.0; 4]
        } else if group || matches!(ctx.style.overflow, UiOverflow::Hidden | UiOverflow::Scroll) {
            let [x, y, w, h] = transform_rect_bounds(&world_xf, rect);
            intersect_rects(parent_clip, [x, y, x + w, y + h])
        } else {
            parent_clip
        };
        if mask.is_some() {
            for (_, hit) in &mut self.hit_entries[first_hit..] {
                hit.input_mask = mask.clone();
            }
        }
        let child_scroll_y = if ctx.tag.eq_ignore_ascii_case("VirtualList") {
            ctx.virtual_sub_offset_y
        } else if ctx.style.overflow == UiOverflow::Scroll {
            -*self.scroll_offsets.get(&ctx.node_id).unwrap_or(&0.0)
        } else {
            0.0
        };
        let enclosing_scope = target_stencil.scope;
        if !group {
            target_stencil.scope = enclosing_scope.including(stencil);
        }
        self.emit_overflow_tab_nodes(
            &ctx,
            rect,
            if permits { parent_clip } else { [0.0; 4] },
            &world_xf,
            packet,
            true,
        );
        if let Ok(mut children) = taffy.children(nid) {
            if children.len() >= 16 {
                let parent = &mut packet.accessibility_snapshot.nodes[access_index];
                parent.children_ids.reserve(children.len());
                parent.children_dom_ids.reserve(children.len());
            }
            children.sort_by_key(|&c| {
                taffy
                    .get_node_context(c)
                    .map(|x| x.style.z_index)
                    .unwrap_or(0)
            });
            for cid in children {
                self.record_subtree_hits_only(
                    taffy,
                    cid,
                    Some(access_index),
                    Some(ctx.node_id.as_str()),
                    raw_ax,
                    raw_ay + child_scroll_y,
                    child_clip,
                    world_xf,
                    inherited,
                    target_stencil,
                    false,
                    false,
                    input_regions,
                    pending_hot_targets,
                    packet,
                );
            }
        }
        self.emit_overflow_tab_nodes(
            &ctx,
            rect,
            if permits { parent_clip } else { [0.0; 4] },
            &world_xf,
            packet,
            false,
        );
        target_stencil.scope = enclosing_scope;
        if group {
            self.clip_group_input(first_hit, inherited);
            let painted = target_stencil.take_paint();
            parent_stencil.blit(stencil, painted, group_opacity, ctx.style.blend_mode);
        }
    }

    // A child group has already recorded the intersection with all its ancestors.
    // Keep the polygon in the hit entry so its lifetime follows the presented frame.
    pub(super) fn clip_group_input(&mut self, first_hit: usize, footprint: &[[f32; 2]]) {
        let mut shared = None;
        for (_, node) in &mut self.hit_entries[first_hit..] {
            if node.input_mask.is_none() {
                node.input_mask = Some(Arc::clone(shared.get_or_insert_with(|| {
                    Arc::new(stencil::Coverage::polygon(footprint, self.dpi_scale))
                })));
            }
        }
    }

    // Text and Label bodies stay escaped for the rich-text renderer. Decode
    // plain bodies once for observers. Attributes and edit values are already
    // plain strings, and real markup must keep its original escapes.
    fn plain_caption(text: &str) -> String {
        if text.contains('&') && !text.contains('<') {
            crate::rhui::decode_xml_entities(text)
        } else {
            text.to_owned()
        }
    }

    // Use the laid-out child so bindings and localization have resolved. Never
    // assign an arbitrary label when multiple children could name a button.
    fn button_caption<'a>(
        taffy: &'a tf::TaffyTree<LayoutNodeContext>,
        nid: tf::NodeId,
        ctx: &LayoutNodeContext,
    ) -> Option<&'a str> {
        if ctx.text.is_some() || !ctx.tag.eq_ignore_ascii_case("button") {
            return None;
        }
        let mut caption = None;
        for id in taffy::TraversePartialTree::child_ids(taffy, nid) {
            let Some(child) = taffy.get_node_context(id) else {
                continue;
            };
            if !(child.tag.eq_ignore_ascii_case("Text") || child.tag.eq_ignore_ascii_case("Label"))
                || child.style.opacity <= 0.0
            {
                continue;
            }
            let Some(text) = child.text.as_deref().filter(|s| !s.trim().is_empty()) else {
                continue;
            };
            let bounds = taffy.layout(id).ok()?.size;
            if bounds.width <= 0.0 || bounds.height <= 0.0 {
                continue;
            }
            if caption.replace(text).is_some() {
                return None;
            }
        }
        caption
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_hit_and_diagnostics(
        &mut self,
        ctx: &LayoutNodeContext,
        button_caption: Option<&str>,
        parent_access: Option<usize>,
        parent_node_id: Option<&str>,
        rect: [f32; 4],
        layout_rect: [f32; 4],
        clip: [f32; 4],
        world_xf: &Mat4,
        is_retainer: bool,
        retainer_redrawn: bool,
        text_fit_applied: Option<String>,
        input_region: bool,
        pending_hot_targets: &mut Vec<(usize, String)>,
        packet: &mut UiRenderPacket,
    ) -> usize {
        let contour = sample_hit_contour_points(
            rect[0],
            rect[1],
            rect[2],
            rect[3],
            ctx.style.chamfer_px,
            &ctx.style.hit_shape,
            world_xf,
        );
        let guide_id = ctx
            .guide_id
            .as_deref()
            .or(ctx.on_click.as_deref())
            .unwrap_or(&ctx.node_id);
        let stable_ref = crate::UiSnapshotText::from(self.ensure_node_ref(guide_id));
        let mut tag_buf = [0; 64];
        let tag_low = folded(&ctx.tag, &mut tag_buf);
        let is_popup_or_menu = {
            let tag_l = &tag_low;
            let mut id_buf = [0; 64];
            let id_l = folded(&ctx.node_id, &mut id_buf);
            let role = ctx.attrs.get("role");
            // Fixed ASCII markers in already folded UTF-8. Compare short
            // byte windows without constructing a substring searcher per node.
            fn has<const N: usize>(s: &str, part: &[u8; N]) -> bool {
                s.as_bytes().array_windows::<N>().any(|w| w == part)
            }
            fn popup(s: &str) -> bool {
                has(s, b"popup") || has(s, b"dropdown")
            }
            popup(tag_l)
                || has(tag_l, b"menu")
                || popup(&id_l)
                || has(&id_l, b"context_menu")
                || role.is_some_and(|r| {
                    r.eq_ignore_ascii_case("menu") || r.eq_ignore_ascii_case("popup")
                })
                || ctx.classes.iter().any(|c| {
                    let mut buf = [0; 64];
                    let cl = folded(c, &mut buf);
                    popup(&cl) || has(&cl, b"menu")
                })
        };
        let mut info = ComputedNodeInfo {
            id: ctx.node_id.clone(),
            tag: ctx.tag.clone(),
            rect,
            layout_rect: Some(layout_rect),
            hot_rect: rect,
            clip_rect: clip,
            world_transform: world_xf.cols,
            pointer_events: ctx.style.pointer_events,
            on_click: ctx.on_click.clone(),
            hit_contour: contour,
            is_retainer,
            retainer_redrawn,
            color_rgba: ctx.style.background_color,
            text: match tag_low.as_ref() {
                "text" | "label" => ctx.text.as_deref().map(Self::plain_caption),
                "button" if ctx.text.is_none() => button_caption.map(Self::plain_caption),
                _ => ctx.text.clone(),
            },
            guide_id: guide_id.to_owned(),
            guide_i18n_key: ctx.details().guide_i18n_key.clone(),
            text_en: ctx.details().text_en.clone(),
            reveal_chain: ctx.details().reveal_chain.clone(),
            stable_ref: stable_ref.as_str().to_owned(),
            is_popup_or_menu,
            resolved_asset: ctx.resolved_asset.clone(),
            text_fit_applied,
        };
        if info.text.is_none() {
            if let Some(raw) = &ctx.details().child_label {
                info.text = Some(self.view_model.interpolate_text(raw));
            }
        }

        // Semantic accessibility export, including the resolved child label.
        let disabled = ctx
            .attrs
            .get("disabled")
            .map(|v| v == "true")
            .unwrap_or(false);
        let focused = self.focused_id.as_deref() == Some(ctx.node_id.as_str());
        let explicit_expanded = ctx
            .attrs
            .get("aria-expanded")
            .or_else(|| ctx.attrs.get("expanded"))
            .map(|v| v == "true");
        let explicit_label = ctx
            .attrs
            .get("aria-label")
            .or_else(|| ctx.attrs.get("label"))
            .cloned();

        let (default_role, focusable, value, checked, expanded, mut actions) =
            match tag_low.as_ref() {
                "button" => (
                    "button",
                    true,
                    None,
                    None,
                    explicit_expanded,
                    vec!["focus".into(), "click".into(), "invoke".into()],
                ),
                "textinput" | "input" | "searchbox" => {
                    let val = self
                        .text_editors
                        .get(&ctx.node_id)
                        .map(|e| e.text().to_string())
                        .or_else(|| {
                            ctx.attrs
                                .get("__vm_key")
                                .and_then(|k| self.view_model.strings.get(k).cloned())
                        })
                        .unwrap_or_default();
                    (
                        "textbox",
                        true,
                        Some(val),
                        None,
                        None,
                        vec![
                            "focus".into(),
                            "click".into(),
                            "input_text".into(),
                            "select_text".into(),
                            "copy".into(),
                            "cut".into(),
                            "paste".into(),
                            "undo".into(),
                            "redo".into(),
                        ],
                    )
                }
                "richtexteditor" | "codeeditor" => {
                    let val = if tag_low == "codeeditor" {
                        self.code_editors
                            .get(&ctx.node_id)
                            .map(|c| c.editor.text().to_string())
                            .unwrap_or_default()
                    } else {
                        self.text_editors
                            .get(&ctx.node_id)
                            .map(|e| e.text().to_string())
                            .unwrap_or_default()
                    };
                    (
                        "multiline_textbox",
                        true,
                        Some(val),
                        None,
                        None,
                        vec![
                            "focus".into(),
                            "click".into(),
                            "input_text".into(),
                            "select_text".into(),
                            "copy".into(),
                            "cut".into(),
                            "paste".into(),
                            "undo".into(),
                            "redo".into(),
                        ],
                    )
                }
                "checkbox" | "toggle" => {
                    let chk = ctx
                        .on_click
                        .as_deref()
                        .and_then(|c| c.strip_prefix("ui.checkbox.toggle:"))
                        .map(|k| self.view_model.eval_bool(k))
                        .unwrap_or(false);
                    let r = if tag_low == "toggle" {
                        "switch"
                    } else {
                        "checkbox"
                    };
                    (
                        r,
                        true,
                        Some(chk.to_string()),
                        Some(chk),
                        None,
                        vec!["focus".into(), "click".into(), "toggle".into()],
                    )
                }
                "slider" => {
                    let cur_v = ctx
                        .attrs
                        .get("__slider_vm")
                        .and_then(|k| self.view_model.eval_float(k))
                        .unwrap_or(0.0);
                    (
                        "slider",
                        true,
                        Some(format!("{cur_v:.3}")),
                        None,
                        None,
                        vec!["focus".into(), "click".into(), "set_value".into()],
                    )
                }
                "dragnumber" => {
                    let val_s = ctx
                        .attrs
                        .get("__drag_val")
                        .cloned()
                        .unwrap_or_else(|| "0.00".into());
                    (
                        "slider",
                        true,
                        Some(val_s),
                        None,
                        None,
                        vec![
                            "focus".into(),
                            "click".into(),
                            "set_value".into(),
                            "increment".into(),
                            "decrement".into(),
                        ],
                    )
                }
                "colorpicker" => {
                    let hex_s = ctx
                        .attrs
                        .get("__color_hex")
                        .cloned()
                        .unwrap_or_else(|| "#DCE4F0".into());
                    let open = self
                        .open_color_picker
                        .as_ref()
                        .is_some_and(|p| p.picker_id == ctx.node_id);
                    (
                        "button",
                        true,
                        Some(hex_s),
                        None,
                        Some(open),
                        vec!["focus".into(), "click".into(), "expand".into()],
                    )
                }
                "splitter" => (
                    "panel",
                    true,
                    None,
                    None,
                    None,
                    vec!["focus".into(), "click".into()],
                ),
                "nodegraphcanvas" => (
                    "panel",
                    true,
                    self.node_graphs
                        .get(&ctx.node_id)
                        .map(|g| format!("nodes={}", g.nodes.len())),
                    None,
                    None,
                    vec!["focus".into(), "click".into(), "scroll".into()],
                ),
                "timelinecanvas" => (
                    "panel",
                    true,
                    self.timelines
                        .get(&ctx.node_id)
                        .map(|t| format!("playhead={:.2}", t.playhead_s)),
                    None,
                    None,
                    vec!["focus".into(), "click".into(), "scroll".into()],
                ),
                "select" | "combobox" => {
                    let cur_s = ctx.attrs.get("__select_val").cloned().unwrap_or_default();
                    let is_open = self
                        .open_combo_box
                        .as_ref()
                        .is_some_and(|c| c.node_id == ctx.node_id);
                    (
                        "combobox",
                        true,
                        Some(cur_s),
                        None,
                        Some(explicit_expanded.unwrap_or(is_open)),
                        vec!["focus".into(), "click".into(), "expand".into()],
                    )
                }
                "radiobutton" => {
                    let sel = ctx.attrs.get("__radio_selected").is_some_and(|v| v == "1");
                    (
                        "checkbox",
                        true,
                        ctx.attrs.get("__radio_val").cloned(),
                        Some(sel),
                        None,
                        vec!["focus".into(), "click".into()],
                    )
                }
                "splitbutton" => (
                    "button",
                    true,
                    None,
                    None,
                    None,
                    vec!["focus".into(), "click".into(), "invoke".into()],
                ),
                "segmentedcontrol" => (
                    "tab",
                    true,
                    ctx.attrs.get("__seg_val").cloned(),
                    None,
                    None,
                    vec!["focus".into(), "click".into()],
                ),
                "tabbar" => (
                    "tab",
                    true,
                    ctx.attrs.get("__active_tab").cloned(),
                    None,
                    None,
                    vec!["focus".into(), "click".into()],
                ),
                "collapsiblesection" => {
                    let exp = ctx.attrs.get("__section_expanded").is_none_or(|v| v != "0");
                    (
                        "button",
                        true,
                        ctx.attrs.get("title").cloned(),
                        None,
                        Some(exp),
                        vec!["focus".into(), "click".into(), "expand".into()],
                    )
                }
                "curveeditor" => (
                    "panel",
                    true,
                    None,
                    None,
                    None,
                    vec!["focus".into(), "click".into()],
                ),
                "colorramp" => (
                    "panel",
                    true,
                    None,
                    None,
                    None,
                    vec!["focus".into(), "click".into()],
                ),
                "progressring" | "progressbar" => (
                    "progressbar",
                    ctx.on_click.is_some(),
                    Some(
                        self.bound
                            .progress_label
                            .format(ctx.style.ring_fill * 100.0)
                            .clone(),
                    ),
                    None,
                    None,
                    if ctx.on_click.is_some() {
                        vec!["focus".into(), "click".into()]
                    } else {
                        Vec::new()
                    },
                ),
                "virtuallist" => (
                    "list",
                    true,
                    None,
                    None,
                    None,
                    vec!["focus".into(), "scroll".into()],
                ),
                "virtualrow" => (
                    "listitem",
                    ctx.on_click.is_some(),
                    None,
                    None,
                    None,
                    if ctx.on_click.is_some() {
                        vec!["focus".into(), "click".into()]
                    } else {
                        Vec::new()
                    },
                ),
                "virtualtreedatagrid" | "treedatagrid" => (
                    "treegrid",
                    true,
                    self.tree_grids
                        .get(&ctx.node_id)
                        .map(|g| format!("nodes={}", g.total_node_count())),
                    None,
                    Some(true),
                    vec!["focus".into(), "scroll".into(), "filter".into()],
                ),
                "image" | "texturepreview" => (
                    "image",
                    ctx.on_click.is_some(),
                    ctx.resolved_asset.clone(),
                    None,
                    None,
                    if ctx.on_click.is_some() {
                        vec!["focus".into(), "click".into()]
                    } else {
                        Vec::new()
                    },
                ),
                "text" | "label" => (
                    "label",
                    ctx.on_click.is_some(),
                    info.text.clone(),
                    None,
                    None,
                    if ctx.on_click.is_some() {
                        vec!["focus".into(), "click".into()]
                    } else {
                        Vec::new()
                    },
                ),
                _ => {
                    let r = if is_popup_or_menu {
                        "menu"
                    } else if ctx.on_click.is_some() {
                        "button"
                    } else {
                        "panel"
                    };
                    (
                        r,
                        ctx.on_click.is_some(),
                        None,
                        None,
                        explicit_expanded,
                        if ctx.on_click.is_some() {
                            vec!["focus".into(), "click".into()]
                        } else {
                            Vec::new()
                        },
                    )
                }
            };

        let mut numeric_value: Option<f32> = None;
        let mut numeric_min: Option<f32> = None;
        let mut numeric_max: Option<f32> = None;
        if tag_low == "slider" {
            let nv = ctx
                .attrs
                .get("__slider_vm")
                .and_then(|k| self.view_model.eval_float(k))
                .or_else(|| ctx.attrs.get("value").and_then(|s| s.parse::<f32>().ok()))
                .unwrap_or(0.0);
            let nmin = ctx
                .attrs
                .get("__slider_min")
                .or_else(|| ctx.attrs.get("min"))
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.0);
            let nmax = ctx
                .attrs
                .get("__slider_max")
                .or_else(|| ctx.attrs.get("max"))
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(1.0);
            numeric_value = Some(nv);
            numeric_min = Some(nmin);
            numeric_max = Some(nmax);
        } else if tag_low == "dragnumber" {
            let nv = ctx
                .attrs
                .get("__drag_vm")
                .and_then(|k| self.view_model.eval_float(k))
                .or_else(|| ctx.attrs.get("value").and_then(|s| s.parse::<f32>().ok()))
                .unwrap_or(0.0);
            let nmin = ctx
                .attrs
                .get("__drag_min")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(-100_000.0);
            let nmax = ctx
                .attrs
                .get("__drag_max")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(100_000.0);
            numeric_value = Some(nv);
            numeric_min = Some(nmin);
            numeric_max = Some(nmax);
        } else if tag_low == "progressring" || tag_low == "progressbar" {
            numeric_value = Some(ctx.style.ring_fill * 100.0);
            numeric_min = Some(0.0);
            numeric_max = Some(100.0);
        }

        if disabled {
            actions.clear();
        }
        let inferred_tag_role = match tag_low.as_ref() {
            "window" => Some(AccessibilityRole::Window),
            "dialog" | "modal" => Some(AccessibilityRole::Dialog),
            "tab" => Some(AccessibilityRole::Tab),
            "menuitem" => Some(AccessibilityRole::MenuItem),
            "livealert" | "alert" => Some(AccessibilityRole::LiveAlert),
            "listitem" => Some(AccessibilityRole::ListItem),
            "treeitem" => Some(AccessibilityRole::TreeItem),
            _ => None,
        };
        let role_enum = if let Some(explicit_r) = ctx.attrs.get("role") {
            AccessibilityRole::from_role_str(explicit_r)
        } else if ctx
            .attrs
            .get("aria-live")
            .map(|v| v != "off" && !v.is_empty())
            .unwrap_or(false)
        {
            AccessibilityRole::LiveAlert
        } else if let Some(ir) = inferred_tag_role {
            ir
        } else {
            AccessibilityRole::from_lowercase(default_role)
        };
        let eff_focusable = focusable
            || matches!(
                role_enum,
                AccessibilityRole::Button
                    | AccessibilityRole::CheckBox
                    | AccessibilityRole::Switch
                    | AccessibilityRole::Slider
                    | AccessibilityRole::TextInput
                    | AccessibilityRole::MultilineTextBox
                    | AccessibilityRole::Tab
                    | AccessibilityRole::MenuItem
            );
        let label = explicit_label
            .or_else(|| {
                if ctx.attrs.contains_key("__is_placeholder") {
                    ctx.attrs.get("placeholder").cloned()
                } else {
                    info.text.clone()
                }
            })
            .unwrap_or_else(|| ctx.node_id.clone());
        let description = ctx
            .attrs
            .get("aria-description")
            .or_else(|| ctx.attrs.get("description"))
            .or_else(|| ctx.attrs.get("title"))
            .cloned();
        let screen_bounds = transform_rect_bounds(world_xf, rect);
        let eff_scale = self.dpi_scale.clamp(0.5, 4.0);
        let phys_bounds = scale_rect(screen_bounds, eff_scale);
        let info = UiNodeSnapshot::from(info);
        let parent_dom_id = parent_node_id.map(|id| {
            // Subtree rebuilds can start without a parent in this packet.
            parent_access
                .and_then(|i| packet.accessibility_snapshot.nodes.get(i))
                .filter(|parent| parent.id == id)
                .map_or_else(|| id.into(), |parent| parent.id.clone())
        });
        self.push_accessibility_child_at(
            packet,
            parent_access,
            parent_node_id,
            AccessibilityNode {
                node_id: stable_accessibility_node_id(&ctx.node_id),
                dom_id: ctx.node_id.clone(),
                role: role_enum,
                label: crate::UiSnapshotText::for_node(&info, &label),
                name: label,
                value,
                description,
                bounds_px: phys_bounds,
                focusable: eff_focusable,
                focused,
                disabled,
                checked,
                numeric_value,
                numeric_min,
                numeric_max,
                parent_id: parent_node_id.map(stable_accessibility_node_id),
                children_ids: Vec::new(),
                id: crate::UiSnapshotText::for_node(&info, &info.id),
                guide_id: crate::UiSnapshotText::for_node(&info, guide_id),
                stable_ref,
                parent_dom_id,
                children_dom_ids: Vec::new(),
                expanded,
                selected: None,
                actions,
                bounds: screen_bounds,
                physical_bounds: phys_bounds,
            },
        );

        let idx = packet.nodes.len();
        if let Some(ref ht) = ctx.details().hot_target_id {
            pending_hot_targets.push((idx, ht.clone()));
        }
        packet.nodes.push(info.clone());
        self.push_hit_entry(info, &ctx.style, input_region);
        idx
    }

    pub(super) fn emit_overflow_tab_nodes(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        clip: [f32; 4],
        world_xf: &Mat4,
        packet: &mut UiRenderPacket,
        leading: bool,
    ) {
        let attr_key = if leading {
            "overflow-tabs-leading"
        } else {
            "overflow-tabs"
        };
        if let Some(ov_tabs) = ctx.attrs.get(attr_key) {
            for (ov_i, entry) in ov_tabs.split(',').enumerate() {
                let entry = entry.trim();
                if entry.is_empty() {
                    continue;
                }
                let (lbl, tab_w) = match entry.rsplit_once(':') {
                    Some((l, w_str)) => (l.trim(), w_str.trim().parse::<f32>().unwrap_or(80.0)),
                    None => (entry, 80.0),
                };
                if lbl.is_empty() {
                    continue;
                }
                let ov_rect = [rect[0], rect[1], tab_w.max(12.0), rect[3].max(12.0)];
                let ov_id = format!("{}_overflow_{}", ctx.node_id, ov_i);
                self.push_synthesized_node(
                    packet,
                    ComputedNodeInfo {
                        id: ov_id.clone(),
                        tag: "Tab".into(),
                        rect: ov_rect,
                        hot_rect: ov_rect,
                        clip_rect: clip,
                        world_transform: world_xf.cols,
                        pointer_events: false,
                        on_click: Some(format!("ui.tab.select:{}:{}", ctx.node_id, lbl)),
                        hit_contour: Vec::new(),
                        is_retainer: false,
                        retainer_redrawn: false,
                        color_rgba: [0.0; 4],
                        text: Some(lbl.to_string()),
                        guide_id: format!("ui.tab.select:{}:{}", ctx.node_id, lbl),
                        guide_i18n_key: None,
                        text_en: Some(lbl.to_string()),
                        reveal_chain: None,
                        stable_ref: ov_id,
                        is_popup_or_menu: false,
                        resolved_asset: None,
                        text_fit_applied: None,
                        layout_rect: None,
                    },
                );
            }
        }
    }

    pub(super) fn hash_subtree_state(
        &self,
        taffy: &tf::TaffyTree<LayoutNodeContext>,
        nid: tf::NodeId,
        world_xf: &Mat4,
        rect: [f32; 4],
        footprint: &[[f32; 2]],
        clip: [f32; 4],
        mask: &stencil::Mask,
        inputs: Option<&dyn crate::UiViewInputs>,
    ) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for value in world_xf
            .cols
            .iter()
            .flatten()
            .chain(&rect)
            .chain(footprint.iter().flatten())
            .chain(&clip)
        {
            value.to_bits().hash(&mut h);
        }
        self.dpi_scale.to_bits().hash(&mut h);
        mask.is_some().hash(&mut h);
        if let Some(coverage) = mask {
            coverage.hash_into(&mut h);
        }
        self.hash_node_rec(taffy, nid, inputs, &mut h);
        h.finish()
    }

    pub(super) fn hash_node_rec<H: Hasher>(
        &self,
        taffy: &tf::TaffyTree<LayoutNodeContext>,
        nid: tf::NodeId,
        inputs: Option<&dyn crate::UiViewInputs>,
        h: &mut H,
    ) {
        if let Ok(lay) = taffy.layout(nid) {
            lay.location.x.to_bits().hash(h);
            lay.location.y.to_bits().hash(h);
            lay.size.width.to_bits().hash(h);
            lay.size.height.to_bits().hash(h);
        }
        if let Some(ctx) = taffy.get_node_context(nid) {
            if ctx.style.opacity <= 0.0 {
                ctx.node_id.hash(h);
                ctx.style.opacity.to_bits().hash(h);
                return;
            }
            ctx.style.backdrop_blur.to_bits().hash(h);
            ctx.style.stencil_state().hash(h);
            ctx.style.z_index.hash(h);
            (ctx.style.overflow as u8).hash(h);
            self.scroll_offsets
                .get(&ctx.node_id)
                .map(|offset| offset.to_bits())
                .hash(h);
            self.scroll_offsets_x
                .get(&ctx.node_id)
                .map(|offset| offset.to_bits())
                .hash(h);
            let sb_active = matches!(
                self.pointer_capture,
                Some(ActivePointerCapture::ScrollBarThumb { ref node_id, .. }) if node_id == &ctx.node_id
            );
            sb_active.hash(h);
            ctx.virtual_sub_offset_y.to_bits().hash(h);
            if ctx.style.spring.is_some() {
                for axis in ["x", "y"] {
                    self.springs
                        .get(&format!("{}::{axis}", ctx.node_id))
                        .map(|s| s.value.to_bits())
                        .hash(h);
                }
            }
            ctx.node_id.hash(h);
            if ctx.tag.eq_ignore_ascii_case("TexturePreview") {
                let key = ctx
                    .attrs
                    .get("src")
                    .or_else(|| ctx.attrs.get("key"))
                    .map(String::as_str)
                    .unwrap_or("repro_preview");
                self.preview_versions.get(key).hash(h);
            }
            if self.allow_graph_textures
                && let Some(semantic) = ctx.attrs.get("graph-src")
            {
                semantic.hash(h);
                inputs.and_then(|view| view.color_extent(semantic)).hash(h);
            }
            if let Some(position) = ctx.screen_anchor {
                position.map(f32::to_bits).hash(h);
            }
            ctx.text.hash(h);
            ctx.resolved_asset.hash(h);
            ctx.tag.hash(h);
            (ctx.style.layer as u8).hash(h);
            ctx.style.blend_mode.hash(h);
            if ctx.tag.eq_ignore_ascii_case("Image") {
                let image_key = ctx.image_key();
                image_key.hash(h);
                image_key
                    .and_then(|k| self.dynamic_atlas.content_key(k))
                    .hash(h);
            }
            if let Some(text) = ctx.text.as_deref().filter(|text| text.contains("icon=")) {
                let spans = crate::text_atlas::parse_rich_spans(
                    text,
                    ctx.style.color,
                    ctx.style.font_size,
                    false,
                    0.,
                );
                for span in spans {
                    if let crate::text_atlas::RichSegment::Icon { id, .. } = span {
                        self.dynamic_atlas.content_key(&id).hash(h);
                    }
                }
            }

            self.env.active_locale.hash(h);
            self.last_locale_version.hash(h);
            for v in ctx.style.background_color {
                v.to_bits().hash(h);
            }
            for v in ctx.style.color {
                v.to_bits().hash(h);
            }
            for v in ctx.style.border_color {
                v.to_bits().hash(h);
            }
            ctx.style.border_width.to_bits().hash(h);
            ctx.style.chamfer_px.to_bits().hash(h);
            ctx.style.opacity.to_bits().hash(h);
            ctx.style.emissive.to_bits().hash(h);
            if !ctx.style.transforms.is_empty() {
                let transform = build_node_transform_4x4(
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    ctx.style.transform_origin,
                    &ctx.style.transforms,
                );
                for value in transform
                    .cols
                    .iter()
                    .flatten()
                    .chain(&ctx.style.transform_origin)
                {
                    value.to_bits().hash(h);
                }
            }
            for radius in ctx.style.border_radius {
                radius.to_bits().hash(h);
            }
            ctx.style.ring_fill.to_bits().hash(h);
            ctx.style.ring_thickness.to_bits().hash(h);
            ctx.style.ring_start_deg.to_bits().hash(h);
            for value in ctx
                .style
                .gradient
                .color0
                .iter()
                .chain(&ctx.style.gradient.color1)
            {
                value.to_bits().hash(h);
            }
            (ctx.style.gradient.kind as u8).hash(h);
            ctx.style.gradient.angle_deg.to_bits().hash(h);
            ctx.style.box_shadow.enabled.hash(h);
            ctx.style.box_shadow.inset.hash(h);
            for value in ctx.style.box_shadow.color.into_iter().chain([
                ctx.style.box_shadow.offset_x,
                ctx.style.box_shadow.offset_y,
                ctx.style.box_shadow.blur_px,
            ]) {
                value.to_bits().hash(h);
            }
            let grid = ctx.tag.eq_ignore_ascii_case("VirtualTreeDataGrid")
                || ctx.tag.eq_ignore_ascii_case("TreeDataGrid");
            let custom_txt = ctx.tag.eq_ignore_ascii_case("DragNumber")
                || ctx.tag.eq_ignore_ascii_case("ColorPicker");
            if ctx.text.is_some() || grid || custom_txt || ctx.tag.eq_ignore_ascii_case("RhMotion")
            {
                ctx.style.rtl.hash(h);
                self.atlas.engine.font_revision().hash(h);
            }
            if ctx.text.is_some() || grid || custom_txt {
                ctx.style.font_size.to_bits().hash(h);
                ctx.style.font_family.hash(h);
                ctx.style.font_render.hash(h);
            }
            if ctx.text.is_some() {
                if let Ok(layout) = taffy.layout(nid) {
                    for edge in [
                        layout.padding.left,
                        layout.padding.right,
                        layout.padding.top,
                        layout.padding.bottom,
                    ] {
                        edge.to_bits().hash(h);
                    }
                }
                ctx.details().compact_text.hash(h);
                ctx.style.font_weight.hash(h);
                ctx.style.letter_spacing.to_bits().hash(h);
                ctx.style.line_height.to_bits().hash(h);
                ctx.text_alignment().hash(h);
                (ctx.style.align_items == "center" || ctx.style.justify_content == "center")
                    .hash(h);
                (ctx.style.text_fit as u8).hash(h);
                ctx.style.text_outline_width.to_bits().hash(h);
                if ctx.style.text_outline_width > 0.0 {
                    ctx.style.text_outline_color.map(f32::to_bits).hash(h);
                }
                ctx.style.text_shadow.hash(h);
            }
            ctx.style.ui_material.hash(h);
            for v in ctx.style.material_params {
                v.to_bits().hash(h);
            }
            let rh_motion_animated = if ctx.tag.eq_ignore_ascii_case("RhMotion") {
                let asset_id = ctx
                    .resolved_asset
                    .as_deref()
                    .or_else(|| ctx.attrs.get("src").map(String::as_str))
                    .or_else(|| ctx.attrs.get("asset").map(String::as_str))
                    .unwrap_or(&ctx.node_id);
                if let Some(player) = self.motion_players.get(asset_id) {
                    player.static_state_signature().hash(h);
                    player.is_animating()
                } else {
                    false
                }
            } else {
                false
            };
            // If node has animated wave/shake, active shader material, or animating RhMotion, mix time so it redraws smoothly
            if rh_motion_animated
                || (1..=5).contains(&(material_name_to_id(ctx.style.ui_material.as_deref()) as u32))
                || ctx
                    .text
                    .as_deref()
                    .map(|t| t.contains("<wave") || t.contains("<shake"))
                    .unwrap_or(false)
            {
                self.time_s.to_bits().hash(h);
            }
            (self.focused_id.as_deref() == Some(ctx.node_id.as_str())).hash(h);
            if let Some(ed) = self.text_editors.get(&ctx.node_id) {
                ed.caret_utf8().hash(h);
                ed.anchor_utf8().hash(h);
                if let Some(comp) = ed.ime_composition() {
                    comp.preedit_text.hash(h);
                    comp.cursor_utf8.hash(h);
                    comp.selection_len.hash(h);
                }
            }
            if grid {
                let gkey = ctx.attrs.get("source").unwrap_or(&ctx.node_id);
                self.tree_grid_source_hashes.get(gkey).hash(h);
                self.pending_tree_grid_reveals.get(&ctx.node_id).hash(h);
                let grid_focus = self.focused_id.as_deref().filter(|fid| {
                    *fid == ctx.node_id.as_str()
                        || (fid.starts_with(ctx.node_id.as_str())
                            && fid[ctx.node_id.len()..].starts_with("_node_"))
                });
                grid_focus.hash(h);
                if let Some(g) = self
                    .tree_grids
                    .get(gkey)
                    .or_else(|| self.tree_grids.get(&ctx.node_id))
                {
                    g.total_node_count().hash(h);
                    g.search_filter().hash(h);
                    if let Some((sc, sd)) = g.active_sort() {
                        sc.hash(h);
                        (sd as u8).hash(h);
                    }
                    g.selected_node().hash(h);
                    g.selected_nodes().hash(h);
                    g.active_drop_target.map(|(n, m)| (n, m as u8)).hash(h);
                }
            }
            if ctx.tag.eq_ignore_ascii_case("TabBar") {
                ctx.attrs.get("__active_tab").hash(h);
                ctx.attrs.get("closable").hash(h);
                self.resolve_tab_bar_items(ctx).hash(h);
            } else if ctx.tag.eq_ignore_ascii_case("DragNumber") {
                ctx.attrs.get("__drag_val").hash(h);
                self.drag_number_edit
                    .as_ref()
                    .is_some_and(|e| e.node_id == ctx.node_id)
                    .hash(h);
            } else if ctx.tag.eq_ignore_ascii_case("Toggle")
                || ctx.tag.eq_ignore_ascii_case("Checkbox")
            {
                ctx.attrs.get("__toggle_checked").hash(h);
            } else if ctx.tag.eq_ignore_ascii_case("ColorPicker") {
                ctx.attrs.get("__color_hex").hash(h);
            } else if ctx.tag.eq_ignore_ascii_case("NodeGraphCanvas") {
                let gkey = ctx.attrs.get("__graph_key").unwrap_or(&ctx.node_id);
                if let Some(g) = self.node_graphs.get(gkey) {
                    g.nodes.len().hash(h);
                    g.wires.len().hash(h);
                    g.selected_node.hash(h);
                    g.pan[0].to_bits().hash(h);
                    g.pan[1].to_bits().hash(h);
                    g.zoom.to_bits().hash(h);
                }
            } else if ctx.tag.eq_ignore_ascii_case("TimelineCanvas") {
                let tkey = ctx.attrs.get("__timeline_key").unwrap_or(&ctx.node_id);
                if let Some(t) = self.timelines.get(tkey) {
                    t.playhead_s.to_bits().hash(h);
                    t.tracks.len().hash(h);
                    t.view_start_s.to_bits().hash(h);
                    t.pixels_per_sec.to_bits().hash(h);
                }
            } else if ctx.tag.eq_ignore_ascii_case("VectorMesh") {
                for attr in [
                    "kind",
                    "source",
                    "particles",
                    "points",
                    "values",
                    "tris",
                    "tris-source",
                    "segs",
                    "segs-source",
                    "dots",
                    "dots-source",
                    "grid",
                    "floor-y",
                    "emitter",
                    "fill-color",
                    "center-color",
                    "stroke-color",
                    "grid-color",
                    "vertex-dot-color",
                    "stroke-width",
                    "vertex-dot-radius",
                    "grid-rings",
                    "emissive",
                ] {
                    ctx.attrs.get(attr).hash(h);
                }
                for src_attr in ["source", "tris-source", "segs-source", "dots-source"] {
                    if let Some(src) = ctx.attrs.get(src_attr) {
                        self.view_model.strings.get(src.trim()).hash(h);
                    }
                }
                for interp_attr in ["particles", "points", "values", "tris", "segs", "dots"] {
                    if let Some(raw) = ctx.attrs.get(interp_attr) {
                        self.view_model.interpolate_text(raw).hash(h);
                    }
                }
            }
        }
        if let Ok(children) = taffy.children(nid) {
            children.len().hash(h);
            for c in children {
                self.hash_node_rec(taffy, c, inputs, h);
            }
        }
    }

    /// Emits the system-reserved top-layer `GuideOverlayLayer` strictly above all popups/menus:
    /// 1. `UiPassCommand::GuideSpotlightMask` (`ui_guide_spotlight.slang` analytical non-rectangular cutout)
    /// 2. Dual-Kawase frosted glass tooltip card with automatic popup/menu avoidance (`overlap_area == 0`)
    ///    and 5 interactive buttons (`上一步` / `下一步` / `AI代点` / `重置` / `退出`)
    /// 3. Non-blocking numbered highlight boxes (`[1]`, `[2]`, `[3]` + polygon contours)
    pub(super) fn emit_guide_overlay_commands(&mut self, packet: &mut UiRenderPacket) {
        self.overlay_buttons.clear();
        let vw = self.env.viewport_w.max(1.0);
        let vh = self.env.viewport_h.max(1.0);
        let full_clip = [0.0, 0.0, vw, vh];

        if self.guide_overlay.active {
            // Live-sync target cutout geometry if bound to an active UI node or VirtualTarget
            if !self.guide_overlay.target_guide_id.is_empty() {
                let target_q = self.guide_overlay.target_guide_id.clone();
                if let Some((node, style)) = self.hit_entries.iter().find(|(n, _)| {
                    n.guide_id == target_q || n.id == target_q || n.stable_ref == target_q
                }) {
                    self.guide_overlay.cutout_rect = node.hot_rect;
                    if style.chamfer_px > 0.5 && self.guide_overlay.cutout_shape_kind == 0 {
                        self.guide_overlay.cutout_shape_kind = 1;
                        self.guide_overlay.cutout_radius_or_chamfer = style.chamfer_px;
                    } else if node.tag.eq_ignore_ascii_case("ProgressRing")
                        && self.guide_overlay.cutout_shape_kind == 0
                    {
                        self.guide_overlay.cutout_shape_kind = 2;
                        self.guide_overlay.cutout_ring_inner =
                            (1.0 - style.ring_thickness * 2.0).clamp(0.45, 0.82);
                    }
                } else if let Some(vt) = packet
                    .virtual_targets
                    .iter()
                    .find(|v| v.guide_id == target_q)
                {
                    self.guide_overlay.cutout_rect = vt.screen_rect;
                    if vt.contour_pts.len() >= 3 {
                        self.guide_overlay.cutout_shape_kind = 3;
                        self.guide_overlay.cutout_contour = vt.contour_pts.clone();
                    }
                }
            }

            // 1. Dispatch Vulkan Compute `ui_guide_spotlight.slang` non-rectangular spotlight cutout!
            let gpu_params = self.guide_overlay.to_gpu_params(vw, vh, self.time_s);
            packet
                .commands
                .push(UiPassCommand::GuideSpotlightMask(gpu_params));

            // 2. Compute auto-avoiding tooltip rect (NEVER covers open popups/menus, target cutout, OR active highlights!)
            let mut avoid_rects: Vec<[f32; 4]> = packet
                .nodes
                .iter()
                .filter(|n| n.is_popup_or_menu && n.rect[2] > 2.0 && n.rect[3] > 2.0)
                .map(|n| n.rect)
                .collect();
            for hl in &self.guide_overlay.highlights {
                if hl.rect[2] > 1.0 && hl.rect[3] > 1.0 {
                    avoid_rects.push([
                        hl.rect[0] - 4.0,
                        (hl.rect[1] - 30.0).max(0.0),
                        hl.rect[2].max(220.0) + 8.0,
                        hl.rect[3] + 34.0,
                    ]);
                }
            }
            let bubble_w = 356.0f32.min((vw - 32.0).max(220.0));
            let bubble_h = if self.guide_overlay.deviation_banner.is_some() {
                208.0
            } else {
                172.0
            };
            let (tooltip_rect, placement) = solve_tooltip_avoidance_rect(
                self.guide_overlay.cutout_rect,
                bubble_w,
                bubble_h,
                vw,
                vh,
                &avoid_rects,
            );
            self.guide_overlay.tooltip_rect = tooltip_rect;
            self.guide_overlay.tooltip_placement = placement;

            // Dual-Kawase backdrop blur strictly under the glass tooltip card
            if self.quality_tier != UiQualityTier::ForwardLiteLow {
                packet.commands.push(UiPassCommand::BackdropBlur {
                    rect: tooltip_rect,
                    radius_px: 14.0,
                    shared_quarter_res: self.quality_tier == UiQualityTier::ForwardLiteHigh,
                });
                packet.retainer_stats.kawase_blur_passes += 1;
            }

            let [bx, by, bw, bh] = tooltip_rect;
            let accent = if self.guide_overlay.pulse_color[3] > 0.01 {
                self.guide_overlay.pulse_color
            } else {
                [0.0, 0.94, 1.0, 1.0]
            };

            // Frosted Glass Tooltip Card SDF
            let push_sdf = |packet: &mut UiRenderPacket, inst: UiSdfInstance| {
                let first = packet.sdf_instances.len() as u32;
                packet.sdf_instances.push(inst);
                match packet.commands.last_mut() {
                    Some(UiPassCommand::DrawSdfRange {
                        count,
                        blend_mode,
                        stencil,
                        ..
                    }) if *blend_mode == UiBlendMode::Normal
                        && *stencil == UiStencilState::default() =>
                    {
                        *count += 1;
                    }
                    _ => packet.commands.push(UiPassCommand::DrawSdfRange {
                        first,
                        count: 1,
                        blend_mode: UiBlendMode::Normal,
                        stencil: UiStencilState::default(),
                    }),
                }
            };

            push_sdf(
                packet,
                UiSdfInstance {
                    rect: tooltip_rect,
                    radii: [12.0; 4],
                    color0: [0.06, 0.10, 0.17, 0.86],
                    color1: [0.04, 0.07, 0.13, 0.92],
                    border_color: accent,
                    shadow_color: [0.0, 0.0, 0.0, 0.65],
                    shape_params: [1.8, 0.0, 0.0, 1.0],
                    shadow_grad: [std::f32::consts::FRAC_PI_2, 0.0, 10.0, 22.0],
                    extra_fx: [1.25, 1.0, 0.1, 0.0],
                    mat_ctrl: [0.0, self.time_s, 0.0, 0.0],
                    comp_ctrl: [
                        if self.quality_tier == UiQualityTier::ForwardLiteLow {
                            -1.0
                        } else {
                            14.0
                        },
                        1.0,
                        0.0,
                        0.0,
                    ],
                    clip_rect: full_clip,
                    transform: Mat4::IDENTITY.cols,
                    color2: [0.0; 4],
                    border_color1: [0.0; 4],
                    optical_fx: [0.0, 1.0, 0.0, 0.0],
                },
            );

            // Top neon accent header stripe
            push_sdf(
                packet,
                UiSdfInstance {
                    rect: [bx + 14.0, by + 12.0, 4.0, 22.0],
                    radii: [2.0; 4],
                    color0: accent,
                    color1: accent,
                    border_color: [0.0; 4],
                    shadow_color: [0.0; 4],
                    shape_params: [0.0, 0.0, 0.0, 0.0],
                    shadow_grad: [0.0; 4],
                    extra_fx: [1.8, 1.0, 0.1, 0.0],
                    mat_ctrl: [0.0, self.time_s, 0.0, 0.0],
                    comp_ctrl: [0.0, 1.0, 0.0, 0.0],
                    clip_rect: full_clip,
                    transform: Mat4::IDENTITY.cols,
                    color2: [0.0; 4],
                    border_color1: [0.0; 4],
                    optical_fx: [0.0, 1.0, 0.0, 0.0],
                },
            );

            // Step badge pill
            let step_total = self.guide_overlay.step_total.max(1);
            let step_num = (self.guide_overlay.step_index + 1).min(step_total);
            let step_badge = format!("STEP {step_num}/{step_total}");
            push_sdf(
                packet,
                UiSdfInstance {
                    rect: [bx + bw - 96.0, by + 11.0, 82.0, 22.0],
                    radii: [11.0; 4],
                    color0: [accent[0] * 0.22, accent[1] * 0.22, accent[2] * 0.28, 0.95],
                    color1: [accent[0] * 0.22, accent[1] * 0.22, accent[2] * 0.28, 0.95],
                    border_color: [accent[0], accent[1], accent[2], 0.75],
                    shadow_color: [0.0; 4],
                    shape_params: [1.0, 0.0, 0.0, 0.0],
                    shadow_grad: [0.0; 4],
                    extra_fx: [0.0, 1.0, 0.1, 0.0],
                    mat_ctrl: [0.0; 4],
                    comp_ctrl: [0.0, 1.0, 0.0, 0.0],
                    clip_rect: full_clip,
                    transform: Mat4::IDENTITY.cols,
                    color2: [0.0; 4],
                    border_color1: [0.0; 4],
                    optical_fx: [0.0, 1.0, 0.0, 0.0],
                },
            );

            // Deviation warning banner if user clicked outside cutout!
            if self.guide_overlay.deviation_banner.is_some() {
                push_sdf(
                    packet,
                    UiSdfInstance {
                        rect: [bx + 14.0, by + bh - 76.0, bw - 28.0, 26.0],
                        radii: [6.0; 4],
                        color0: [0.42, 0.12, 0.08, 0.94],
                        color1: [0.34, 0.08, 0.06, 0.94],
                        border_color: [1.0, 0.42, 0.28, 0.95],
                        shadow_color: [0.0; 4],
                        shape_params: [1.2, 0.0, 0.0, 0.0],
                        shadow_grad: [0.0; 4],
                        extra_fx: [0.8, 1.0, 0.1, 0.0],
                        mat_ctrl: [0.0; 4],
                        comp_ctrl: [0.0, 1.0, 0.0, 0.0],
                        clip_rect: full_clip,
                        transform: Mat4::IDENTITY.cols,
                        color2: [0.0; 4],
                        border_color1: [0.0; 4],
                        optical_fx: [0.0, 1.0, 0.0, 0.0],
                    },
                );
            }

            // 5 interactive tooltip buttons: 上一步 / 下一步 / AI代点 / 重置 / 退出
            let btn_specs = [
                (
                    "guide_btn_prev",
                    "guide.control:prev",
                    "上一步",
                    [0.14, 0.20, 0.30, 0.95],
                ),
                (
                    "guide_btn_next",
                    "guide.control:next",
                    "下一步",
                    [0.14, 0.20, 0.30, 0.95],
                ),
                (
                    "guide_btn_do",
                    "guide.control:do_step",
                    "AI代点",
                    [0.04, 0.42, 0.56, 0.96],
                ),
                (
                    "guide_btn_rst",
                    "guide.control:restart",
                    "重置",
                    [0.18, 0.19, 0.24, 0.95],
                ),
                (
                    "guide_btn_stop",
                    "guide.control:stop",
                    "退出",
                    [0.30, 0.13, 0.16, 0.95],
                ),
            ];
            let btn_gap = 6.0f32;
            let btn_w = (bw - 28.0 - btn_gap * 4.0) / 5.0;
            let btn_h = 26.0f32;
            let btn_y = by + bh - 38.0;
            for (i, (bid, cmd, _lbl, bg)) in btn_specs.iter().enumerate() {
                let rx = bx + 14.0 + (i as f32) * (btn_w + btn_gap);
                let brect = [rx, btn_y, btn_w, btn_h];
                self.overlay_buttons
                    .push(((*bid).to_string(), (*cmd).to_string(), brect));
                push_sdf(
                    packet,
                    UiSdfInstance {
                        rect: brect,
                        radii: [6.0; 4],
                        color0: *bg,
                        color1: *bg,
                        border_color: if i == 2 {
                            accent
                        } else {
                            [0.32, 0.44, 0.58, 0.72]
                        },
                        shadow_color: [0.0; 4],
                        shape_params: [1.0, 0.0, 0.0, 0.0],
                        shadow_grad: [0.0; 4],
                        extra_fx: [0.0, 1.0, 0.1, 0.0],
                        mat_ctrl: [0.0; 4],
                        comp_ctrl: [0.0, 1.0, 0.0, 0.0],
                        clip_rect: full_clip,
                        transform: Mat4::IDENTITY.cols,
                        color2: [0.0; 4],
                        border_color1: [0.0; 4],
                        optical_fx: [0.0, 1.0, 0.0, 0.0],
                    },
                );
            }

            // Emit MSDF rich text inside the tooltip bubble
            let title = if self.guide_overlay.tooltip_title.is_empty() {
                "AI 引导指引".to_string()
            } else {
                self.guide_overlay.tooltip_title.clone()
            };
            let body = if self.guide_overlay.tooltip_body.is_empty() {
                format!("请操作目标控件：{}", self.guide_overlay.target_guide_id)
            } else {
                self.guide_overlay.tooltip_body.clone()
            };
            self.emit_overlay_msdf_text(
                packet,
                &title,
                bx + 26.0,
                by + 13.0,
                bw - 128.0,
                [0.95, 0.98, 1.0, 1.0],
                15.0,
                true,
                full_clip,
            );
            self.emit_overlay_msdf_text(
                packet,
                &step_badge,
                bx + bw - 88.0,
                by + 15.0,
                74.0,
                accent,
                11.5,
                true,
                full_clip,
            );
            self.emit_overlay_msdf_text(
                packet,
                &body,
                bx + 16.0,
                by + 46.0,
                bw - 32.0,
                [0.84, 0.91, 0.98, 0.96],
                13.0,
                false,
                full_clip,
            );
            if let Some(ref banner) = self.guide_overlay.deviation_banner.clone() {
                self.emit_overlay_msdf_text(
                    packet,
                    banner,
                    bx + 22.0,
                    by + bh - 70.0,
                    bw - 44.0,
                    [1.0, 0.86, 0.78, 1.0],
                    11.5,
                    true,
                    full_clip,
                );
            }
            for (i, (_bid, _cmd, lbl, _bg)) in btn_specs.iter().enumerate() {
                let rx = bx + 14.0 + (i as f32) * (btn_w + btn_gap);
                self.emit_overlay_msdf_text(
                    packet,
                    lbl,
                    rx + 6.0,
                    btn_y + 6.0,
                    btn_w - 8.0,
                    [0.96, 0.98, 1.0, 1.0],
                    11.5,
                    i == 2,
                    full_clip,
                );
            }
        }

        // 3. Emit non-blocking numbered highlight callouts (`guide.ui_highlight`)
        if self.guide_overlay.highlights.is_empty() {
            return;
        }
        // Collect header / top-bar / tooltip rects so numbered badges NEVER overlap titles or sibling badges!
        let mut badge_avoid_rects: Vec<[f32; 4]> = Vec::new();
        badge_avoid_rects.push([0.0, 0.0, vw, 42.0]); // Top editor toolbar
        if self.guide_overlay.active && self.guide_overlay.tooltip_rect[2] > 1.0 {
            badge_avoid_rects.push(self.guide_overlay.tooltip_rect);
        }
        for n in &packet.nodes {
            let is_hdr = n.tag.eq_ignore_ascii_case("Text")
                && (n.id.contains("hdr")
                    || n.id.contains("title")
                    || n.text
                        .as_deref()
                        .map(|t| t.contains("·") || t.contains("Studio") || t.contains("状态"))
                        .unwrap_or(false)
                    || n.rect[3] <= 24.0);
            if is_hdr && n.rect[2] > 10.0 && n.rect[3] > 4.0 {
                badge_avoid_rects.push(n.rect);
            }
        }
        let rect_overlap_area = |a: [f32; 4], b: [f32; 4]| -> f32 {
            let ix0 = a[0].max(b[0]);
            let iy0 = a[1].max(b[1]);
            let ix1 = (a[0] + a[2]).min(b[0] + b[2]);
            let iy1 = (a[1] + a[3]).min(b[1] + b[3]);
            if ix1 > ix0 && iy1 > iy0 {
                (ix1 - ix0) * (iy1 - iy0)
            } else {
                0.0
            }
        };

        let highlights = self.guide_overlay.highlights.clone();
        for hl in &highlights {
            let [hx, hy, hw, hh] = hl.rect;
            if hw < 1.0 || hh < 1.0 {
                continue;
            }
            let accent = if hl.accent_rgba[3] > 0.01 {
                hl.accent_rgba
            } else {
                [1.0, 0.78, 0.18, 1.0]
            };

            if hl.shape_kind == 3 && hl.contour_pts.len() >= 3 {
                // Draw anti-aliased polygon wireframe segments using `.rhmotion` vector GPU pipeline (core + 1.25px AA feather)!
                let v_base = packet.vector_vertices.len() as u32;
                let n = hl.contour_pts.len();
                let half_t = 1.6f32;
                let aa_t = 1.25f32;
                for i in 0..n {
                    let a = hl.contour_pts[i];
                    let b = hl.contour_pts[(i + 1) % n];
                    let dx = b[0] - a[0];
                    let dy = b[1] - a[1];
                    let len = (dx * dx + dy * dy).sqrt().max(1e-4);
                    let nx = -dy / len;
                    let ny = dx / len;
                    let mk = |pt: [f32; 2], off: f32, ea: f32| UiVectorVertex {
                        pos: [pt[0] + nx * off, pt[1] + ny * off],
                        uv: [0.5, 0.5],
                        color: accent,
                        edge_alpha: ea,
                        emissive: 1.8,
                        material_id: 0.0,
                        _pad: 0.0,
                    };
                    let a_in_l = mk(a, -half_t, 1.0);
                    let a_in_r = mk(a, half_t, 1.0);
                    let b_in_l = mk(b, -half_t, 1.0);
                    let b_in_r = mk(b, half_t, 1.0);
                    let a_out_l = mk(a, -(half_t + aa_t), 0.0);
                    let a_out_r = mk(a, half_t + aa_t, 0.0);
                    let b_out_l = mk(b, -(half_t + aa_t), 0.0);
                    let b_out_r = mk(b, half_t + aa_t, 0.0);
                    packet.vector_vertices.extend_from_slice(&[
                        a_in_l, b_in_l, b_in_r, a_in_l, b_in_r, a_in_r, a_out_l, b_out_l, b_in_l,
                        a_out_l, b_in_l, a_in_l, a_in_r, b_in_r, b_out_r, a_in_r, b_out_r, a_out_r,
                    ]);
                }
                let v_cnt = packet.vector_vertices.len() as u32 - v_base;
                if v_cnt > 0 {
                    let bi = packet.vector_batches.len() as u32;
                    packet.vector_batches.push(UiVectorBatch {
                        first_vertex: v_base,
                        vertex_count: v_cnt,
                        clip_rect: full_clip,
                        material_name: None,
                        material_params: [0.0; 8],
                        blend_additive: false,
                        transform: Mat4::IDENTITY.cols,
                    });
                    packet.commands.push(UiPassCommand::DrawVectorBatch {
                        batch_index: bi,
                        stencil: UiStencilState::default(),
                    });
                }
            } else {
                let first = packet.sdf_instances.len() as u32;
                let sdf_shape = match hl.shape_kind {
                    1 => 1.0,
                    2 => 2.0,
                    _ => 0.0,
                };
                packet.sdf_instances.push(UiSdfInstance {
                    rect: hl.rect,
                    radii: [hl.shape_param.max(6.0); 4],
                    color0: [accent[0], accent[1], accent[2], 0.12],
                    color1: [accent[0], accent[1], accent[2], 0.04],
                    border_color: accent,
                    shadow_color: [accent[0], accent[1], accent[2], 0.45],
                    shape_params: [
                        2.6,
                        if hl.shape_kind == 1 {
                            hl.shape_param
                        } else {
                            0.0
                        },
                        sdf_shape,
                        1.0,
                    ],
                    shadow_grad: [0.0, 0.0, 0.0, 10.0],
                    extra_fx: [1.6, 1.0, 0.16, 0.0],
                    mat_ctrl: [0.0, self.time_s, 0.0, 0.0],
                    comp_ctrl: [0.0, 1.0, 0.0, 0.0],
                    clip_rect: full_clip,
                    transform: Mat4::IDENTITY.cols,
                    color2: [0.0; 4],
                    border_color1: [0.0; 4],
                    optical_fx: [0.0, 1.0, 0.0, 0.0],
                });
                packet.commands.push(UiPassCommand::DrawSdfRange {
                    first,
                    count: 1,
                    blend_mode: UiBlendMode::Normal,
                    stencil: UiStencilState::default(),
                });
            }

            // Numbered badge pill `[N] Label` with automatic header & sibling-badge overlap avoidance!
            let badge_txt = if hl.label.is_empty() {
                format!("[{}]", hl.badge_num)
            } else {
                format!("[{}] {}", hl.badge_num, hl.label)
            };
            let pill_w = (badge_txt.chars().count() as f32 * 8.6 + 18.0).clamp(32.0, 260.0);
            let pill_h = 22.0f32;
            let clamp_cand = |x: f32, y: f32| -> [f32; 4] {
                [
                    x.clamp(6.0, (vw - pill_w - 6.0).max(6.0)),
                    y.clamp(6.0, (vh - pill_h - 6.0).max(6.0)),
                    pill_w,
                    pill_h,
                ]
            };
            let candidates = [
                clamp_cand(hx, hy - pill_h - 6.0), // Above-left (preferred when clear)
                clamp_cand(hx, hy + hh + 6.0),     // Below-left (avoids headers above!)
                clamp_cand(hx + hw + 8.0, hy),     // Right-top
                clamp_cand(hx - pill_w - 8.0, hy), // Left-top
                clamp_cand(hx + hw - pill_w, hy - pill_h - 6.0), // Above-right
                clamp_cand(hx + hw - pill_w, hy + hh + 6.0), // Below-right
                clamp_cand(hx + hw + 8.0, hy + hh - pill_h), // Right-bottom
            ];
            let mut best_rect = candidates[0];
            let mut best_score = f32::INFINITY;
            for (ci, cand) in candidates.iter().enumerate() {
                let mut penalty = (ci as f32) * 1.5; // Gentle tie-breaker favoring above -> below -> right
                for av in &badge_avoid_rects {
                    penalty += rect_overlap_area(*cand, *av) * 10.0;
                }
                // Also avoid covering other highlight boxes
                for other_hl in &highlights {
                    penalty += rect_overlap_area(*cand, other_hl.rect) * 2.0;
                }
                if penalty < best_score {
                    best_score = penalty;
                    best_rect = *cand;
                }
            }
            let [pill_x, pill_y, _, _] = best_rect;
            badge_avoid_rects.push(best_rect);
            let first = packet.sdf_instances.len() as u32;
            packet.sdf_instances.push(UiSdfInstance {
                rect: [pill_x, pill_y, pill_w, pill_h],
                radii: [11.0; 4],
                color0: [0.05, 0.09, 0.15, 0.94],
                color1: [0.05, 0.09, 0.15, 0.94],
                border_color: accent,
                shadow_color: [0.0; 4],
                shape_params: [1.5, 0.0, 0.0, 0.0],
                shadow_grad: [0.0; 4],
                extra_fx: [1.2, 1.0, 0.1, 0.0],
                mat_ctrl: [0.0; 4],
                comp_ctrl: [0.0, 1.0, 0.0, 0.0],
                clip_rect: full_clip,
                transform: Mat4::IDENTITY.cols,
                color2: [0.0; 4],
                border_color1: [0.0; 4],
                optical_fx: [0.0, 1.0, 0.0, 0.0],
            });
            packet.commands.push(UiPassCommand::DrawSdfRange {
                first,
                count: 1,
                blend_mode: UiBlendMode::Normal,
                stencil: UiStencilState::default(),
            });
            self.emit_overlay_msdf_text(
                packet,
                &badge_txt,
                pill_x + 8.0,
                pill_y + 3.0,
                pill_w - 12.0,
                accent,
                12.0,
                true,
                full_clip,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_positioned_glyphs(
        packet: &mut UiRenderPacket,
        glyphs: &[PositionedGlyph],
        ox: f32,
        oy: f32,
        clip_rect: [f32; 4],
        transform: [[f32; 4]; 4],
        dpi_scale: f32,
        stencil: UiStencilState,
    ) {
        let scale = normalize_dpi_scale(dpi_scale);
        let ox_snap = snap_dp_to_physical_px(ox, scale);
        let oy_snap = snap_dp_to_physical_px(oy, scale);
        let pure_translation = mat4_is_pure_translation(&Mat4 { cols: transform });
        let (sdf_ox, sdf_oy) = if pure_translation {
            (ox_snap, oy_snap)
        } else {
            (ox, oy)
        };
        for g in glyphs {
            match g.track {
                GlyphRenderTrack::Coverage => {
                    let first = packet.coverage_glyphs.len() as u32;
                    packet.coverage_glyphs.push(UiMsdfGlyphInstance {
                        rect: [
                            ox_snap + g.x0,
                            oy_snap + g.y0,
                            ox_snap + g.x1,
                            oy_snap + g.y1,
                        ],
                        uv: [g.uv_min[0], g.uv_min[1], g.uv_max[0], g.uv_max[1]],
                        color_top: g.color_top,
                        color_bot: g.color_bot,
                        outline_color: g.outline_color,
                        params: [g.px_range, g.bold_bias, g.outline_width, g.emissive],
                        clip_rect,
                        transform,
                    });
                    match packet.commands.last_mut() {
                        Some(UiPassCommand::DrawCoverageRange {
                            count,
                            stencil: prev_st,
                            ..
                        }) if *prev_st == stencil => *count += 1,
                        _ => packet.commands.push(UiPassCommand::DrawCoverageRange {
                            first,
                            count: 1,
                            stencil,
                        }),
                    }
                }
                GlyphRenderTrack::SdfR8 => {
                    let first = packet.sdf_r8_glyphs.len() as u32;
                    packet.sdf_r8_glyphs.push(UiMsdfGlyphInstance {
                        rect: [sdf_ox + g.x0, sdf_oy + g.y0, sdf_ox + g.x1, sdf_oy + g.y1],
                        uv: [g.uv_min[0], g.uv_min[1], g.uv_max[0], g.uv_max[1]],
                        color_top: g.color_top,
                        color_bot: g.color_bot,
                        outline_color: g.outline_color,
                        params: [g.px_range, g.bold_bias, g.outline_width, g.emissive],
                        clip_rect,
                        transform,
                    });
                    match packet.commands.last_mut() {
                        Some(UiPassCommand::DrawSdfR8TextRange {
                            count,
                            stencil: prev_st,
                            ..
                        }) if *prev_st == stencil => *count += 1,
                        _ => packet.commands.push(UiPassCommand::DrawSdfR8TextRange {
                            first,
                            count: 1,
                            stencil,
                        }),
                    }
                }
                GlyphRenderTrack::Msdf => {
                    let first = packet.msdf_glyphs.len() as u32;
                    packet.msdf_glyphs.push(UiMsdfGlyphInstance {
                        rect: [sdf_ox + g.x0, sdf_oy + g.y0, sdf_ox + g.x1, sdf_oy + g.y1],
                        uv: [g.uv_min[0], g.uv_min[1], g.uv_max[0], g.uv_max[1]],
                        color_top: g.color_top,
                        color_bot: g.color_bot,
                        outline_color: g.outline_color,
                        params: [g.px_range, g.bold_bias, g.outline_width, g.emissive],
                        clip_rect,
                        transform,
                    });
                    match packet.commands.last_mut() {
                        Some(UiPassCommand::DrawMsdfRange {
                            count,
                            stencil: prev_st,
                            ..
                        }) if *prev_st == stencil => *count += 1,
                        _ => packet.commands.push(UiPassCommand::DrawMsdfRange {
                            first,
                            count: 1,
                            stencil,
                        }),
                    }
                }
                GlyphRenderTrack::GpuVector => {
                    let first = packet.vector_glyphs.len() as u32;
                    let allow_stem = (g.vector_flags & 1) != 0 && pure_translation;
                    let flags = (g.vector_flags & !1) | u32::from(allow_stem);
                    // Snap vertical origin to physical pixel for axis-aligned horizontal stems,
                    // while preserving subpixel horizontal kerning!
                    let (vx, vy) = if allow_stem { (ox, oy_snap) } else { (ox, oy) };
                    packet.vector_glyphs.push(UiVectorGlyphInstance {
                        rect: [vx + g.x0, vy + g.y0, vx + g.x1, vy + g.y1],
                        em_uv: [g.uv_min[0], g.uv_min[1], g.uv_max[0], g.uv_max[1]],
                        color_top: g.color_top,
                        color_bot: g.color_bot,
                        meta: [
                            g.vector_curve_offset,
                            flags,
                            g.vector_stem_offset,
                            g.vector_meta_em_ppem,
                        ],
                        params: [g.emissive, 0.0, 0.0, 0.0],
                        clip_rect,
                        transform,
                    });
                    match packet.commands.last_mut() {
                        Some(UiPassCommand::DrawVectorGlyphRange {
                            count,
                            stencil: prev_st,
                            ..
                        }) if *prev_st == stencil => *count += 1,
                        _ => packet.commands.push(UiPassCommand::DrawVectorGlyphRange {
                            first,
                            count: 1,
                            stencil,
                        }),
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn emit_overlay_msdf_text(
        &mut self,
        packet: &mut UiRenderPacket,
        text: &str,
        x: f32,
        y: f32,
        max_w: f32,
        color: [f32; 4],
        font_size: f32,
        bold: bool,
        clip: [f32; 4],
    ) {
        let laid = layout_rich_text(
            &mut self.atlas,
            &mut self.coverage_atlas,
            text,
            Some(max_w.max(24.0)),
            color,
            font_size,
            1.28,
            rh_text::FontFamilyKind::Ui,
            if bold { 600 } else { 400 },
            0.0,
            0.0,
            "left",
            false,
            self.dpi_scale,
            true,
            self.time_s,
            None,
        );
        Self::push_positioned_glyphs(
            packet,
            &laid.glyphs,
            x,
            y,
            clip,
            Mat4::IDENTITY.cols,
            self.dpi_scale,
            UiStencilState::default(),
        );
    }
}
