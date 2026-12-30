use super::*;

impl UniversalUiRuntime {
    /// Precision top-to-bottom non-rectangular hit-test using inverted 4x4 node matrices + all 5 strategies!
    /// Defaults to `InputOrigin::Human` for backwards compatibility.
    pub fn hit_test_click(&mut self, px: f32, py: f32) -> UiHitResult {
        self.hit_test_click_with_origin(px, py, InputOrigin::Human)
    }

    /// Dual-channel hit-test (`InputOrigin::Human | Agent`, `RL-G01`: NEVER moves OS cursor!).
    /// Enforces `GuideOverlayLayer` spotlight pass-through inside cutout & off-target deviation alert for Human clicks.
    /// In `dev-tools` builds, armed `InputOrigin::TestHarness` traverses the exact same pipeline as `Human`.
    pub fn hit_test_click_with_origin(
        &mut self,
        px: f32,
        py: f32,
        origin: InputOrigin,
    ) -> UiHitResult {
        if self.is_rejected_unarmed_harness(origin) {
            return UiHitResult {
                blocked_3d_scene: false,
                hit_element_id: None,
                hit_guide_id: None,
                dispatched_command: None,
                local_pos: [px, py],
                origin,
                cursor_moved: false,
                user_deviated: false,
            };
        }
        let res = self.hit_test_click_with_origin_inner(px, py, origin);
        #[cfg(feature = "dev-tools")]
        if origin == InputOrigin::TestHarness {
            self.last_harness_hit = Some(res.clone());
        }
        res
    }

    pub(super) fn hit_test_click_with_origin_inner(
        &mut self,
        px: f32,
        py: f32,
        origin: InputOrigin,
    ) -> UiHitResult {
        self.sync_vm_input_channels();
        self.bump_ui_epoch();
        if self.is_human_or_armed_harness(origin) {
            self.active_tooltip.reset();
        }
        let Some([px, py]) = self.presented_point(px, py) else {
            return UiHitResult {
                blocked_3d_scene: false,
                hit_element_id: None,
                hit_guide_id: None,
                dispatched_command: None,
                local_pos: [px, py],
                origin,
                cursor_moved: false,
                user_deviated: false,
            };
        };
        // 1. Check GuideOverlayLayer tooltip buttons first (always clickable on top!)
        let buttons = self
            .presented_pointer_frame
            .as_ref()
            .map_or(&self.overlay_buttons, |f| &f.overlay_buttons);
        for (bid, cmd, rect) in buttons {
            if px >= rect[0] && py >= rect[1] && px <= rect[0] + rect[2] && py <= rect[1] + rect[3]
            {
                let bid_c = bid.clone();
                let cmd_c = cmd.clone();
                let local = [px - rect[0], py - rect[1]];
                self.push_guide_event(
                    "guide.overlay_button",
                    serde_json::json!({
                        "button_id": bid_c,
                        "command": cmd_c,
                        "origin": origin,
                    }),
                );
                return UiHitResult {
                    blocked_3d_scene: true,
                    hit_element_id: Some(bid_c.clone()),
                    hit_guide_id: Some(bid_c),
                    dispatched_command: Some(cmd_c),
                    local_pos: local,
                    origin,
                    cursor_moved: false,
                    user_deviated: false,
                };
            }
        }

        // 2. Spotlight pass-through vs off-target deviation guard for Human clicks!
        let guide = self
            .presented_pointer_frame
            .as_ref()
            .map_or(&self.guide_overlay, |f| &f.guide);
        if guide.active && self.is_human_or_armed_harness(origin) {
            if !guide.point_inside_cutout(px, py) && !guide.point_inside_tooltip(px, py) {
                let target_gid = guide.target_guide_id.clone();
                self.guide_overlay.deviation_banner =
                    Some("请点击高亮目标区内，或点【AI代点】由助手执行".into());
                self.push_guide_event(
                    "guide.user_deviated",
                    serde_json::json!({
                        "x": px,
                        "y": py,
                        "target_guide_id": target_gid,
                        "origin": origin,
                    }),
                );
                return UiHitResult {
                    blocked_3d_scene: true,
                    hit_element_id: None,
                    hit_guide_id: None,
                    dispatched_command: None,
                    local_pos: [px, py],
                    origin,
                    cursor_moved: false,
                    user_deviated: true,
                };
            }
        }

        // 2a. Global cascading ContextMenu popover on top of UI!
        if let Some(menu) = self.open_context_menu.clone() {
            self.wait_for_menu_motion = None;
            if menu.contains_point(px, py) {
                if let Some(it) = menu.hit_test_item(px, py) {
                    if it.submenu.is_empty() {
                        let cmd = it
                            .command
                            .clone()
                            .unwrap_or_else(|| format!("ui.context_menu.select:{}", it.id));
                        self.push_widget_event(cmd.clone());
                        self.open_context_menu = None;
                        self.view_model.strings.remove("__rh.context_menu_json");
                        self.invalidate_ui_state();
                        return UiHitResult {
                            blocked_3d_scene: true,
                            hit_element_id: Some(it.id),
                            hit_guide_id: None,
                            dispatched_command: Some(cmd),
                            local_pos: [px, py],
                            origin,
                            cursor_moved: false,
                            user_deviated: false,
                        };
                    }
                    // Touch and keyboard-driven pointers need not move before
                    // clicking. Identify the branch while reserving commands for leaves.
                    if let Some(active) = &mut self.open_context_menu {
                        active.update_indented_hover(
                            px,
                            py,
                            self.env.viewport_w,
                            self.env.viewport_h,
                            &mut self.menu_indents,
                            wave1_widgets::menu_measurer(
                                &mut self.atlas,
                                &mut self.coverage_atlas,
                                self.dpi_scale,
                                self.time_s,
                            ),
                        );
                    }
                    self.invalidate_ui_state();
                    return UiHitResult {
                        blocked_3d_scene: true,
                        hit_element_id: Some(it.id),
                        hit_guide_id: None,
                        dispatched_command: None,
                        local_pos: [px, py],
                        origin,
                        cursor_moved: false,
                        user_deviated: false,
                    };
                }
                return UiHitResult {
                    blocked_3d_scene: true,
                    hit_element_id: Some("__context_menu".into()),
                    hit_guide_id: None,
                    dispatched_command: None,
                    local_pos: [px, py],
                    origin,
                    cursor_moved: false,
                    user_deviated: false,
                };
            } else {
                self.open_context_menu = None;
                self.view_model.strings.remove("__rh.context_menu_json");
                self.invalidate_ui_state();
            }
        }

        // 2a2. Floating `<Select>` / `<ComboBox>` dropdown popover!
        let mut closed_combo_id: Option<String> = None;
        if let Some(mut pop) = self.open_combo_box.clone() {
            pop.compute_rects_scaled(
                self.env.viewport_w,
                self.env.viewport_h,
                normalize_dpi_scale(self.dpi_scale),
            );
            let [ppx, ppy, ppw, pph] = pop.popover_rect;
            if px >= ppx && py >= ppy && px <= ppx + ppw && py <= ppy + pph {
                if pop.searchable {
                    let sr = pop.search_rect;
                    if px >= sr[0] && py >= sr[1] && px <= sr[0] + sr[2] && py <= sr[1] + sr[3] {
                        self.focused_id = Some(format!("__combo_search__{}", pop.node_id));
                        self.focus_ring_visible = true;
                        return UiHitResult {
                            blocked_3d_scene: true,
                            hit_element_id: Some(format!("{}__search", pop.node_id)),
                            hit_guide_id: None,
                            dispatched_command: None,
                            local_pos: [px - sr[0], py - sr[1]],
                            origin,
                            cursor_moved: false,
                            user_deviated: false,
                        };
                    }
                }
                let lr = pop.list_rect;
                if px >= lr[0] && py >= lr[1] && px <= lr[0] + lr[2] && py <= lr[1] + lr[3] {
                    let idx =
                        (((py - lr[1] + pop.scroll_y) / pop.row_height).floor()).max(0.0) as usize;
                    let filtered = pop.filtered_options();
                    if let Some(opt) = filtered.get(idx).cloned() {
                        let cmd = self.select_combo_box_option(&opt, true);
                        return UiHitResult {
                            blocked_3d_scene: true,
                            hit_element_id: Some(pop.node_id),
                            hit_guide_id: None,
                            dispatched_command: cmd,
                            local_pos: [px - ppx, py - ppy],
                            origin,
                            cursor_moved: false,
                            user_deviated: false,
                        };
                    }
                }
                return UiHitResult {
                    blocked_3d_scene: true,
                    hit_element_id: Some(pop.node_id),
                    hit_guide_id: None,
                    dispatched_command: None,
                    local_pos: [px - ppx, py - ppy],
                    origin,
                    cursor_moved: false,
                    user_deviated: false,
                };
            } else {
                closed_combo_id = Some(pop.node_id.clone());
                self.open_combo_box = None;
                self.invalidate_ui_state();
            }
        }

        // 2b. Floating ColorPicker popover on top of normal UI!
        let mut closed_picker_id: Option<String> = None;
        if let Some(mut pop) = self.open_color_picker.clone() {
            pop.compute_rects_scaled(
                self.env.viewport_w,
                self.env.viewport_h,
                normalize_dpi_scale(self.dpi_scale),
            );
            let [ppx, ppy, ppw, pph] = pop.popover_rect;
            if px >= ppx && py >= ppy && px <= ppx + ppw && py <= ppy + pph {
                let er = pop.eyedropper_rect;
                if px >= er[0] && py >= er[1] && px <= er[0] + er[2] && py <= er[1] + er[3] {
                    let cmd = format!("ui.color.eyedropper:{}", pop.picker_id);
                    self.push_widget_event(cmd.clone());
                    return UiHitResult {
                        blocked_3d_scene: true,
                        hit_element_id: Some(format!("{}_eyedropper", pop.picker_id)),
                        hit_guide_id: None,
                        dispatched_command: Some(cmd),
                        local_pos: [px - ppx, py - ppy],
                        origin,
                        cursor_moved: false,
                        user_deviated: false,
                    };
                }
                let ar_sw = pop.add_swatch_rect;
                if px >= ar_sw[0]
                    && py >= ar_sw[1]
                    && px <= ar_sw[0] + ar_sw[2]
                    && py <= ar_sw[1] + ar_sw[3]
                {
                    let hex = pop.hex_string();
                    if let Some(p_mut) = self.open_color_picker.as_mut() {
                        if !p_mut.swatches.contains(&hex) {
                            p_mut.swatches.push(hex.clone());
                        }
                    }
                    if !self.color_swatches.contains(&hex) {
                        self.color_swatches.push(hex.clone());
                    }
                    let cmd = format!("ui.color.swatch_add:{}:{hex}", pop.picker_id);
                    self.push_widget_event(cmd.clone());
                    self.invalidate_ui_state();
                    return UiHitResult {
                        blocked_3d_scene: true,
                        hit_element_id: Some(format!("{}_swatch_add", pop.picker_id)),
                        hit_guide_id: None,
                        dispatched_command: Some(cmd),
                        local_pos: [px - ppx, py - ppy],
                        origin,
                        cursor_moved: false,
                        user_deviated: false,
                    };
                }
                for (si, sr) in pop.swatch_rects.iter().enumerate() {
                    if px >= sr[0] && py >= sr[1] && px <= sr[0] + sr[2] && py <= sr[1] + sr[3] {
                        if let Some(sw_hex) = pop.swatches.get(si).cloned() {
                            if let Some(rgba) = parse_css_color(&sw_hex) {
                                let (h, s, v) = rgb_to_hsv(rgba[0], rgba[1], rgba[2]);
                                if let Some(p_mut) = self.open_color_picker.as_mut() {
                                    p_mut.hue = h;
                                    p_mut.sat = s;
                                    p_mut.val = v;
                                    p_mut.alpha = rgba[3];
                                }
                                self.view_model
                                    .set_string(pop.vm_key.clone(), sw_hex.clone());
                                let cmd = format!("ui.color.commit:{}:{}", pop.vm_key, sw_hex);
                                self.push_widget_event(cmd.clone());
                                self.invalidate_ui_state();
                                return UiHitResult {
                                    blocked_3d_scene: true,
                                    hit_element_id: Some(pop.picker_id),
                                    hit_guide_id: None,
                                    dispatched_command: Some(cmd),
                                    local_pos: [px - ppx, py - ppy],
                                    origin,
                                    cursor_moved: false,
                                    user_deviated: false,
                                };
                            }
                        }
                    }
                }
                let cr = pop.close_rect;
                if px >= cr[0] && py >= cr[1] && px <= cr[0] + cr[2] && py <= cr[1] + cr[3] {
                    let cmd = format!("ui.color.close:{}:{}", pop.picker_id, pop.vm_key);
                    self.open_color_picker = None;
                    self.invalidate_ui_state();
                    return UiHitResult {
                        blocked_3d_scene: true,
                        hit_element_id: Some(format!("{}_close", pop.picker_id)),
                        hit_guide_id: None,
                        dispatched_command: Some(cmd),
                        local_pos: [px - ppx, py - ppy],
                        origin,
                        cursor_moved: false,
                        user_deviated: false,
                    };
                }
                let hr = pop.hex_input_rect;
                if px >= hr[0] && py >= hr[1] && px <= hr[0] + hr[2] && py <= hr[1] + hr[3] {
                    let hex_id = format!("__color_hex__{}", pop.picker_id);
                    let hex = pop.hex_string();
                    let mut ed = RichTextEditor::with_text(hex_id.clone(), false, &hex);
                    ed.handle_key_combo("Ctrl+A", self.clipboard.as_ref());
                    self.text_editors.insert(hex_id.clone(), ed);
                    self.focused_id = Some(hex_id.clone());
                    self.focus_ring_visible = true;
                    self.refresh_focused_editor_ime_area();
                    self.sync_os_ime_window_state();
                    self.invalidate_ui_state();
                    return UiHitResult {
                        blocked_3d_scene: true,
                        hit_element_id: Some(hex_id),
                        hit_guide_id: None,
                        dispatched_command: None,
                        local_pos: [px - hr[0], py - hr[1]],
                        origin,
                        cursor_moved: false,
                        user_deviated: false,
                    };
                }
                if let Some((vm_k, hex)) = self.update_open_color_picker_point(px, py, false) {
                    let cmd = format!("ui.color.change:{vm_k}:{hex}");
                    return UiHitResult {
                        blocked_3d_scene: true,
                        hit_element_id: Some(pop.picker_id.clone()),
                        hit_guide_id: None,
                        dispatched_command: Some(cmd),
                        local_pos: [px - ppx, py - ppy],
                        origin,
                        cursor_moved: false,
                        user_deviated: false,
                    };
                }
                return UiHitResult {
                    blocked_3d_scene: true,
                    hit_element_id: Some(pop.picker_id.clone()),
                    hit_guide_id: None,
                    dispatched_command: None,
                    local_pos: [px - ppx, py - ppy],
                    origin,
                    cursor_moved: false,
                    user_deviated: false,
                };
            } else {
                let hex = pop.hex_string();
                self.push_widget_event(format!("ui.color.commit:{}:{}", pop.vm_key, hex));
                closed_picker_id = Some(pop.picker_id.clone());
                self.open_color_picker = None;
                self.invalidate_ui_state();
            }
        }

        // 2c. Scrollbars block underlying widget clicks and capture drag cleanly!
        if let Some(ActivePointerCapture::ScrollBarThumb { ref node_id, .. }) = self.pointer_capture
        {
            let nid = node_id.clone();
            if self.drag_number_edit.is_some() {
                self.commit_drag_number_edit(false);
            }
            return UiHitResult {
                blocked_3d_scene: true,
                hit_element_id: Some(nid),
                hit_guide_id: None,
                dispatched_command: None,
                local_pos: [px, py],
                origin,
                cursor_moved: false,
                user_deviated: false,
            };
        }
        if let Some(sb) = self
            .scrollbar_hits
            .iter()
            .rev()
            .find(|s| s.contains_point(px, py))
        {
            let sb_nid = sb.node_id.clone();
            if self.drag_number_edit.is_some() {
                self.commit_drag_number_edit(false);
            }
            return UiHitResult {
                blocked_3d_scene: true,
                hit_element_id: Some(sb_nid),
                hit_guide_id: None,
                dispatched_command: None,
                local_pos: [px, py],
                origin,
                cursor_moved: false,
                user_deviated: false,
            };
        }

        // 3. Regular 4x4 non-rectangular UI hit-test (top-to-bottom)
        let matched = self
            .pointer_target([px, py])
            .map(|(_, info, style, local)| {
                let pad = resolve_padding_px(style, info.rect[2], info.rect[3]);
                let left_in =
                    self.editor_left_inset_for_node(&info.id, &info.tag, style, info.rect);
                (
                    info.id.clone(),
                    info.tag.clone(),
                    info.guide_id.clone(),
                    info.on_click.clone(),
                    info.rect,
                    local,
                    pad,
                    left_in,
                )
            });
        if let Some((id, tag, gid, cmd, hit_rect, local, pad, left_in)) = matched {
            if self
                .drag_number_edit
                .as_ref()
                .is_some_and(|e| e.node_id != id)
            {
                self.commit_drag_number_edit(false);
            }
            let prev_focus = self.focused_id.clone();
            self.focused_id = Some(id.clone());
            let tag_low = tag.to_ascii_lowercase();
            self.focus_ring_visible = matches!(
                tag_low.as_str(),
                "textinput" | "searchbox" | "richtexteditor"
            );
            // The host emits Down then Click. Do not replace the anchor (or a double-click selection).
            let mut selected_all_on_focus = self.editor_drag_id.as_deref() == Some(id.as_str());
            if prev_focus.as_deref() != Some(id.as_str()) {
                if let Some(pf) = prev_focus.as_deref() {
                    if let Some(ed) = self.text_editors.get(pf) {
                        if !ed.multiline {
                            let txt = ed.text().to_string();
                            if let Some(vm_k) = self.focused_vm_key(pf) {
                                self.view_model.set_string(vm_k.clone(), txt.clone());
                                self.push_widget_event(format!("ui.input.commit:{vm_k}:{txt}"));
                            }
                            self.text_editors.remove(pf);
                        }
                    }
                }
                if tag_low == "textinput" || tag_low == "searchbox" {
                    let vm_key = self
                        .focused_vm_key(&id)
                        .unwrap_or_else(|| format!("Vm.Input_{id}"));
                    let cur_vm = self
                        .view_model
                        .strings
                        .get(&vm_key)
                        .cloned()
                        .unwrap_or_default();
                    let mut ed = RichTextEditor::with_text(id.clone(), false, &cur_vm);
                    let sel_all = self
                        .template
                        .as_ref()
                        .and_then(|t| find_template_attr(t, &id, "select-on-focus"))
                        .is_some_and(|v| v == "true" || v == "1");
                    if sel_all && !cur_vm.is_empty() {
                        ed.select_all();
                        selected_all_on_focus = true;
                    }
                    self.text_editors.insert(id.clone(), ed);
                    self.refresh_focused_editor_ime_area();
                }
                self.sync_os_ime_window_state();
            }
            // Right-click (RMB) context menu emission on regular nodes
            if self.is_human_or_armed_harness(origin)
                && self.pointer_button == 3
                && tag_low != "nodegraphcanvas"
                && tag_low != "colorramp"
            {
                if let Some(ref sel_cmd) = cmd {
                    if let Some(rest) = sel_cmd.strip_prefix("ui.treegrid.select:") {
                        let parts: Vec<&str> = rest.splitn(3, ':').collect();
                        if parts.len() >= 2 {
                            if let Ok(nid) = parts[1].parse::<u32>() {
                                if let Some(grid) = self.tree_grids.get_mut(parts[0]) {
                                    if !grid.multi_select || !grid.is_selected(nid) {
                                        grid.select_with_modifiers(nid, false, false);
                                        self.push_widget_event(sel_cmd.clone());
                                        self.invalidate_ui_state();
                                    }
                                }
                            }
                        }
                    }
                }
                let cm_cmd = format!("ui.context_menu.open:{id}:{px:.1}:{py:.1}");
                self.push_widget_event(cm_cmd.clone());
                return UiHitResult {
                    blocked_3d_scene: true,
                    hit_element_id: Some(id),
                    hit_guide_id: Some(gid),
                    dispatched_command: Some(cm_cmd),
                    local_pos: local,
                    origin,
                    cursor_moved: false,
                    user_deviated: false,
                };
            }
            // SearchBox trailing '×' clear button click
            let mut override_cmd: Option<String> = None;
            if tag_low == "searchbox" && local[0] >= hit_rect[2] - 24.0 && hit_rect[2] > 44.0 {
                let vm_key_opt = self.focused_vm_key(&id);
                if let Some(ed) = self.text_editors.get_mut(&id) {
                    if !ed.text().is_empty() {
                        ed.set_text_silent("");
                    }
                }
                if let Some(vm_key) = vm_key_opt {
                    self.view_model.set_string(vm_key.clone(), String::new());
                    let clear_cmd = format!("ui.search.clear:{id}:{vm_key}");
                    self.push_widget_event(clear_cmd.clone());
                    self.push_widget_event(format!("ui.input.change:{vm_key}:"));
                    self.invalidate_ui_state();
                    override_cmd = Some(clear_cmd);
                }
            } else if tag_low == "dragnumber" && local[0] >= hit_rect[2] - 20.0 {
                if let Some(link_key) = self
                    .template
                    .as_ref()
                    .and_then(|t| find_template_attr(t, &id, "link-key"))
                {
                    if !link_key.trim().is_empty() {
                        let next = !self.view_model.eval_bool(&link_key);
                        self.view_model.set_bool(link_key.clone(), next);
                        let link_cmd = format!("ui.dragnumber.link_toggle:{link_key}:{next}");
                        self.push_widget_event(link_cmd.clone());
                        self.invalidate_ui_state();
                        override_cmd = Some(link_cmd);
                    }
                }
            }
            if !selected_all_on_focus {
                if let Some(ed) = self.text_editors.get_mut(&id) {
                    let fs = ed.font_size;
                    let lh = ed.line_height;
                    let x_adj = local[0] - left_in;
                    ed.pointer_down(x_adj, local[1] - pad[0], self.input_shift_held, fs, lh);
                    self.refresh_focused_editor_ime_area();
                }
            }
            let mut code_fold_evt: Option<String> = None;
            let mut code_diag_evt: Option<String> = None;
            if let Some(ce) = self.code_editors.get_mut(&id) {
                let gw = ce.gutter_width(hit_rect[2]);
                if local[0] <= gw {
                    let lh = (ce.editor.font_size * ce.editor.line_height).max(12.0);
                    let row =
                        ((local[1] - 4.0 + ce.editor.scroll_y).max(0.0) / lh).floor() as usize;
                    if let Some(&line_idx) = ce.visible_line_indices().get(row) {
                        if ce.toggle_fold(line_idx) {
                            code_fold_evt = Some(format!("ui.code.fold:{id}:{line_idx}"));
                        }
                    }
                    if let Some(diag) = ce.diagnostic_at_point(hit_rect, px, py).cloned() {
                        code_diag_evt = Some(format!(
                            "ui.code.diagnostic_click:{id}:{}:{}",
                            diag.line, diag.message
                        ));
                    }
                    self.invalidate_ui_state();
                } else {
                    let fs = ce.editor.font_size;
                    let lh = ce.editor.line_height;
                    ce.editor.pointer_down(
                        (local[0] - gw - 6.0).max(0.0),
                        (local[1] - 4.0).max(0.0),
                        self.input_shift_held,
                        fs,
                        lh,
                    );
                }
            }
            if let Some(e) = code_fold_evt {
                self.push_widget_event(e);
            }
            if let Some(e) = code_diag_evt {
                self.push_widget_event(e);
            }
            let mut returned_cmd = override_cmd.or_else(|| cmd.clone());
            if closed_picker_id.as_deref() == Some(id.as_str())
                || closed_combo_id.as_deref() == Some(id.as_str())
            {
                returned_cmd = None;
            } else if returned_cmd.as_deref() == cmd.as_deref() {
                if let Some(ref c) = cmd {
                    let pending = self.widget_events.len();
                    self.apply_builtin_widget_action(c, local[0], hit_rect[2].max(1.0));
                    if c.starts_with("ui.splitbutton.hit:")
                        || c.starts_with("ui.tabbar.hit:")
                        || ((c.starts_with("ui.treegrid.select:")
                            || c.starts_with("ui.treegrid.clear_selection:"))
                            && self.widget_events.len() > pending
                            && self
                                .widget_events
                                .last()
                                .is_some_and(|event| event.starts_with("ui.tree.multi_select:")))
                    {
                        if let Some(last) = self.widget_events.last() {
                            returned_cmd = Some(last.clone());
                        }
                    }
                }
            }
            if self.guide_overlay.active && self.guide_overlay.target_guide_id == gid {
                self.guide_overlay.deviation_banner = None;
            }
            self.push_guide_event(
                "guide.ui_click",
                serde_json::json!({
                    "id": id,
                    "guide_id": gid,
                    "command": cmd,
                    "origin": origin,
                    "cursor_moved": false,
                }),
            );
            return UiHitResult {
                blocked_3d_scene: true,
                hit_element_id: Some(id),
                hit_guide_id: Some(gid),
                dispatched_command: returned_cmd,
                local_pos: local,
                origin,
                cursor_moved: false,
                user_deviated: false,
            };
        }

        // Clicking/right-clicking outside all UI elements (e.g. 3D viewport) must commit and blur any active input!
        self.commit_and_blur_focused_input();

        // 4. Check registered self-drawn surface VirtualTargets (Viewport3D, RhMotion, Repro, Curve)
        let targets = match &self.presented_pointer_frame {
            Some(frame) => std::borrow::Cow::Borrowed(frame.virtual_targets.as_slice()),
            None => std::borrow::Cow::Owned(self.all_virtual_targets()),
        };
        let hit = targets
            .iter()
            .find(|vt| {
                if !vt.visible {
                    return false;
                }
                if vt.contour_pts.len() >= 3 {
                    crate::guide_primitives::guide_point_in_polygon(px, py, &vt.contour_pts)
                } else {
                    px >= vt.screen_rect[0]
                        && py >= vt.screen_rect[1]
                        && px <= vt.screen_rect[0] + vt.screen_rect[2]
                        && py <= vt.screen_rect[1] + vt.screen_rect[3]
                }
            })
            .cloned();
        if let Some(vt) = hit {
            if self.guide_overlay.active && self.guide_overlay.target_guide_id == vt.guide_id {
                self.guide_overlay.deviation_banner = None;
            }
            let cmd = format!("virtual.click:{}", vt.guide_id);
            self.push_guide_event(
                "guide.virtual_click",
                serde_json::json!({
                    "guide_id": vt.guide_id,
                    "surface_id": vt.surface_id,
                    "kind": vt.kind,
                    "origin": origin,
                    "cursor_moved": false,
                }),
            );
            return UiHitResult {
                blocked_3d_scene: false,
                hit_element_id: Some(vt.guide_id.clone()),
                hit_guide_id: Some(vt.guide_id),
                dispatched_command: Some(cmd),
                local_pos: [px - vt.screen_rect[0], py - vt.screen_rect[1]],
                origin,
                cursor_moved: false,
                user_deviated: false,
            };
        }

        UiHitResult {
            blocked_3d_scene: false,
            hit_element_id: None,
            hit_guide_id: None,
            dispatched_command: None,
            local_pos: [px, py],
            origin,
            cursor_moved: false,
            user_deviated: false,
        }
    }

    pub fn update_hover(&mut self, px: f32, py: f32) -> Option<String> {
        self.update_hover_with_origin(px, py, InputOrigin::Human)
    }

    pub(super) fn apply_human_hover(&mut self, px: f32, py: f32, hit: Option<String>) {
        self.human_cursor = [px, py];
        self.human_hover_id = hit.clone();
        if let Some(ref mut menu) = self.open_context_menu {
            if self.wait_for_menu_motion.is_none_or(|[x, y]| {
                (px - x).abs().max((py - y).abs()) * menu.dpi_scale >= 0.5
            }) {
                self.wait_for_menu_motion = None;
                menu.update_indented_hover(
                    px,
                    py,
                    self.env.viewport_w,
                    self.env.viewport_h,
                    &mut self.menu_indents,
                    wave1_widgets::menu_measurer(
                        &mut self.atlas,
                        &mut self.coverage_atlas,
                        self.dpi_scale,
                        self.time_s,
                    ),
                );
            }
        }
        if let Some(ref mut combo) = self.open_combo_box {
            let lr = combo.list_rect;
            if px >= lr[0] && py >= lr[1] && px <= lr[0] + lr[2] && py <= lr[1] + lr[3] {
                let idx =
                    (((py - lr[1] + combo.scroll_y) / combo.row_height).floor()).max(0.0) as usize;
                let cnt = combo.filtered_options().len();
                combo.hovered_index = (idx < cnt).then_some(idx);
            } else {
                combo.hovered_index = None;
            }
        }
        self.update_tooltip_for_hover(hit.as_deref());
        if self.editor_drag_id.is_some() {
            let _ = self.editor_pointer_drag(px, py);
        }
    }

    /// Dual-channel independent hover update (`RL-G01`):
    /// `InputOrigin::Agent` updates ONLY `agent_hover_id` & `agent_cursor`, NEVER clobbering `human_hover_id` or moving OS cursor!
    /// Armed `InputOrigin::TestHarness` (`dev-tools` only) drives the exact same hover state as `InputOrigin::Human`.
    pub fn update_hover_with_origin(
        &mut self,
        px: f32,
        py: f32,
        origin: InputOrigin,
    ) -> Option<String> {
        if self.is_rejected_unarmed_harness(origin) {
            return None;
        }
        let prev_hovered = self.hovered_id.clone();
        let prev_human = self.human_hover_id.clone();
        let prev_agent = self.agent_hover_id.clone();
        let prev_tip_id = self.active_tooltip.node_id.clone();
        let prev_tip_vis = self.active_tooltip.visible;
        let cursor = [px, py];
        let hit = self
            .presented_point(px, py)
            .and_then(|point| self.pointer_target(point))
            .map(|(_, info, _, _)| info.id.clone());
        match origin {
            InputOrigin::Human => self.apply_human_hover(px, py, hit.clone()),
            #[cfg(feature = "dev-tools")]
            InputOrigin::TestHarness => self.apply_human_hover(px, py, hit.clone()),
            InputOrigin::Agent => {
                self.agent_cursor = cursor;
                self.agent_hover_id = hit.clone();
            }
        }
        self.hovered_id = self
            .human_hover_id
            .clone()
            .or_else(|| self.agent_hover_id.clone());
        if self.hovered_id != prev_hovered
            || self.human_hover_id != prev_human
            || self.agent_hover_id != prev_agent
            || self.pointer_capture.is_some()
            || self.open_combo_box.is_some()
            || self.open_context_menu.is_some()
            || self.active_tooltip.node_id != prev_tip_id
            || self.active_tooltip.visible != prev_tip_vis
        {
            self.bump_ui_epoch();
        }
        hit
    }

    /// Pushes an assertive/polite screen-reader announcement onto the semantic accessibility tree
    /// (`UIAutomation` LiveSetting / `NSAccessibilityPostNotification` / `aria-live`).
    pub fn announce_live_region(&mut self, message: &str) {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            return;
        }
        self.live_announcements.push(trimmed.to_string());
        if self.live_announcements.len() > 32 {
            let drain = self.live_announcements.len() - 32;
            self.live_announcements.drain(..drain);
        }
        self.a11y_tree_revision = self.a11y_tree_revision.wrapping_add(1).max(1);
        self.last_packet.accessibility_snapshot.tree_revision = self.a11y_tree_revision;
        self.last_packet
            .accessibility_snapshot
            .live_announcements
            .push(trimmed.to_string());
    }

    pub fn clear_live_announcements(&mut self) {
        self.live_announcements.clear();
        self.last_packet
            .accessibility_snapshot
            .live_announcements
            .clear();
    }

    /// Executes an OS Accessibility action (`Focus`, `Blur`, `FocusNext`, `FocusPrev`, `Invoke`,
    /// `Toggle`, `SetValue`, `SetNumericValue`, `Increment`, `Decrement`) directly against the
    /// live UI widget tree and synchronizes reactive `UiViewModel` & IME state.
    pub fn perform_accessibility_action(
        &mut self,
        node_id: u64,
        action: AccessibilityAction,
    ) -> Result<AccessibilityActionResult, String> {
        self.bump_ui_epoch();
        if self.last_packet.accessibility_snapshot.nodes.is_empty() && self.template.is_some() {
            self.build_frame(0.0);
        }
        match action {
            AccessibilityAction::FocusNext | AccessibilityAction::FocusPrev => {
                let ring: Vec<(u64, String)> = self
                    .last_packet
                    .accessibility_snapshot
                    .nodes
                    .iter()
                    .filter(|n| n.focusable && !n.disabled)
                    .map(|n| (n.node_id, n.dom_id.clone()))
                    .collect();
                if ring.is_empty() {
                    return Err("no focusable enabled nodes in accessibility tree".into());
                }
                let cur_id = self
                    .focused_id
                    .as_deref()
                    .map(stable_accessibility_node_id)
                    .or(if node_id != 0 { Some(node_id) } else { None });
                let next_idx = if let Some(cid) = cur_id {
                    if let Some(pos) = ring.iter().position(|(id, _)| *id == cid) {
                        if action == AccessibilityAction::FocusNext {
                            (pos + 1) % ring.len()
                        } else if pos == 0 {
                            ring.len() - 1
                        } else {
                            pos - 1
                        }
                    } else if action == AccessibilityAction::FocusNext {
                        0
                    } else {
                        ring.len() - 1
                    }
                } else if action == AccessibilityAction::FocusNext {
                    0
                } else {
                    ring.len() - 1
                };
                let (next_nid, next_dom) = ring[next_idx].clone();
                self.focus_widget(Some(&next_dom));
                self.build_frame(0.0);
                return Ok(AccessibilityActionResult {
                    handled: true,
                    node_id: next_nid,
                    dom_id: next_dom.clone(),
                    focused_node_id: Some(next_nid),
                    focused_dom_id: Some(next_dom),
                    tree_revision: self.a11y_tree_revision,
                    ..Default::default()
                });
            }
            AccessibilityAction::Blur => {
                let prev_dom = self.focused_id.clone().unwrap_or_default();
                self.focus_widget(None);
                self.build_frame(0.0);
                return Ok(AccessibilityActionResult {
                    handled: true,
                    node_id,
                    dom_id: prev_dom,
                    focused_node_id: None,
                    focused_dom_id: None,
                    tree_revision: self.a11y_tree_revision,
                    ..Default::default()
                });
            }
            _ => {}
        }

        let target = self
            .last_packet
            .accessibility_snapshot
            .find_by_node_id(node_id)
            .cloned()
            .ok_or_else(|| format!("accessibility node_id {node_id} not found"))?;
        if target.disabled {
            return Err(format!(
                "accessibility node '{}' ({node_id}) is disabled",
                target.dom_id
            ));
        }

        let dom_id = target.dom_id.clone();
        match action {
            AccessibilityAction::Focus => {
                if !target.focusable {
                    return Err(format!("node '{dom_id}' is not focusable"));
                }
                self.focus_widget(Some(&dom_id));
                self.build_frame(0.0);
                Ok(AccessibilityActionResult {
                    handled: true,
                    node_id,
                    dom_id: dom_id.clone(),
                    focused_node_id: Some(node_id),
                    focused_dom_id: Some(dom_id),
                    tree_revision: self.a11y_tree_revision,
                    ..Default::default()
                })
            }
            AccessibilityAction::Invoke => {
                self.focus_widget(Some(&dom_id));
                let cmd_opt = self
                    .hit_entries
                    .iter()
                    .find(|(i, _)| i.id == dom_id)
                    .and_then(|(i, _)| i.on_click.clone());
                let width = target.bounds[2].max(1.0);
                if let Some(ref c) = cmd_opt {
                    self.apply_builtin_widget_action(c, width * 0.5, width);
                }
                self.push_guide_event(
                    "a11y.invoke",
                    serde_json::json!({
                        "node_id": node_id,
                        "dom_id": dom_id,
                        "command": cmd_opt,
                    }),
                );
                self.build_frame(0.0);
                let updated = self
                    .last_packet
                    .accessibility_snapshot
                    .find_by_node_id(node_id);
                Ok(AccessibilityActionResult {
                    handled: true,
                    node_id,
                    dom_id: dom_id.clone(),
                    focused_node_id: self.last_packet.accessibility_snapshot.focused_node_id,
                    focused_dom_id: self.focused_id.clone(),
                    dispatched_command: cmd_opt,
                    value: updated.and_then(|n| n.value.clone()),
                    numeric_value: updated.and_then(|n| n.numeric_value),
                    checked: updated.and_then(|n| n.checked),
                    tree_revision: self.a11y_tree_revision,
                })
            }
            AccessibilityAction::Toggle => {
                self.focus_widget(Some(&dom_id));
                let cmd_opt = self
                    .hit_entries
                    .iter()
                    .find(|(i, _)| i.id == dom_id)
                    .and_then(|(i, _)| i.on_click.clone());
                if let Some(ref c) = cmd_opt {
                    self.apply_builtin_widget_action(c, 0.5, 1.0);
                } else {
                    let fallback_key = format!("Vm.Check_{dom_id}");
                    let next = !self.view_model.eval_bool(&fallback_key);
                    self.view_model.set_bool(fallback_key, next);
                    self.invalidate_ui_state();
                }
                self.build_frame(0.0);
                let updated_chk = self
                    .last_packet
                    .accessibility_snapshot
                    .find_by_node_id(node_id)
                    .and_then(|n| n.checked);
                Ok(AccessibilityActionResult {
                    handled: true,
                    node_id,
                    dom_id: dom_id.clone(),
                    focused_node_id: Some(node_id),
                    focused_dom_id: Some(dom_id),
                    dispatched_command: cmd_opt,
                    checked: updated_chk,
                    value: updated_chk.map(|b| b.to_string()),
                    tree_revision: self.a11y_tree_revision,
                    ..Default::default()
                })
            }
            AccessibilityAction::SetValue { value } => {
                self.focus_widget(Some(&dom_id));
                let vm_key = self
                    .focused_vm_key(&dom_id)
                    .unwrap_or_else(|| format!("Vm.Input_{dom_id}"));
                let multiline = target.role == AccessibilityRole::MultilineTextBox;
                self.text_editors.insert(
                    dom_id.clone(),
                    RichTextEditor::with_text(dom_id.clone(), multiline, &value),
                );
                self.view_model.set_string(vm_key, value.clone());
                self.refresh_focused_editor_ime_area();
                self.sync_os_ime_window_state();
                self.invalidate_ui_state();
                self.build_frame(0.0);
                Ok(AccessibilityActionResult {
                    handled: true,
                    node_id,
                    dom_id: dom_id.clone(),
                    focused_node_id: Some(node_id),
                    focused_dom_id: Some(dom_id),
                    value: Some(value),
                    tree_revision: self.a11y_tree_revision,
                    ..Default::default()
                })
            }
            AccessibilityAction::SetNumericValue { .. }
            | AccessibilityAction::Increment
            | AccessibilityAction::Decrement => {
                let min_v = target.numeric_min.unwrap_or(0.0);
                let max_v = target.numeric_max.unwrap_or(1.0);
                let cur_v = target.numeric_value.unwrap_or(min_v);
                let step = self
                    .template
                    .as_ref()
                    .and_then(|tpl| find_template_attr(tpl, &dom_id, "step"))
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or_else(|| ((max_v - min_v).abs() * 0.1).max(0.01));
                let next_v = match action {
                    AccessibilityAction::SetNumericValue { value: v } => v,
                    AccessibilityAction::Increment => cur_v + step,
                    AccessibilityAction::Decrement => cur_v - step,
                    _ => cur_v,
                }
                .clamp(min_v.min(max_v), min_v.max(max_v));

                let cmd_opt = self
                    .hit_entries
                    .iter()
                    .find(|(i, _)| i.id == dom_id)
                    .and_then(|(i, _)| i.on_click.clone());
                let vm_key = cmd_opt
                    .as_deref()
                    .and_then(|c| c.strip_prefix("ui.slider.set:"))
                    .and_then(|r| r.split(':').next())
                    .map(str::to_string)
                    .or_else(|| {
                        cmd_opt
                            .as_deref()
                            .and_then(|c| c.strip_prefix("ui.dragnumber.edit:"))
                            .and_then(|r| r.split_once(':').map(|(_, k)| k.to_string()))
                    })
                    .unwrap_or_else(|| format!("Vm.Slider_{dom_id}"));
                self.view_model.set_float(vm_key.clone(), next_v);
                if cmd_opt
                    .as_deref()
                    .is_some_and(|c| c.starts_with("ui.dragnumber."))
                {
                    self.push_widget_event(format!("ui.dragnumber.commit:{vm_key}:{next_v:.6}"));
                }
                self.focus_widget(Some(&dom_id));
                self.invalidate_ui_state();
                self.build_frame(0.0);
                Ok(AccessibilityActionResult {
                    handled: true,
                    node_id,
                    dom_id: dom_id.clone(),
                    focused_node_id: Some(node_id),
                    focused_dom_id: Some(dom_id),
                    dispatched_command: cmd_opt,
                    value: Some(format!("{next_v:.3}")),
                    numeric_value: Some(next_v),
                    checked: None,
                    tree_revision: self.a11y_tree_revision,
                })
            }
            AccessibilityAction::Blur
            | AccessibilityAction::FocusNext
            | AccessibilityAction::FocusPrev => unreachable!(),
        }
    }
}
