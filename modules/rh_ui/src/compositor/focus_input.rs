use super::*;

impl UniversalUiRuntime {
    fn navigate_context_menu(&mut self, key: &str) -> Option<String> {
        let menu = self.open_context_menu.as_mut()?;
        let level = menu.levels.last_mut()?;
        let current = level.hovered_index;
        let scale = menu.dpi_scale;
        let count = level.items.len();
        let mut command = "ui.context_menu.navigate".to_string();
        match key {
            "home" | "end" | "up" | "arrowup" | "down" | "arrowdown" => {
                let back = matches!(key, "end" | "up" | "arrowup");
                let start = match key {
                    "home" => 0,
                    "end" => count.saturating_sub(1),
                    _ if back => current.unwrap_or(count) + count.saturating_sub(1),
                    _ => current.map_or(0, |i| i + 1),
                };
                let next = (0..count)
                    .map(|i| if back { (start + count - i) % count } else { (start + i) % count })
                    .find(|&i| !level.items[i].disabled && !level.items[i].separator);
                level.hovered_index = next;
                if let Some(i) = next {
                    level.reveal_row(i, scale);
                }
            }
            "arrowleft" | "left" => {
                if menu.levels.len() > 1 {
                    menu.levels.pop();
                }
            }
            "arrowright" | "right" | "enter" | "return" => {
                if let Some(i) = current.filter(|&i| !level.items[i].disabled && !level.items[i].separator) {
                    let item = &level.items[i];
                    if !item.submenu.is_empty() {
                        level.reveal_row(i, scale);
                        let [x, y, w, h] = level.item_rects[i];
                        let depth = menu.levels.len();
                        menu.update_indented_hover(
                            x + w * 0.5, y + h * 0.5, self.env.viewport_w, self.env.viewport_h,
                            &mut self.menu_indents,
                            wave1_widgets::menu_measurer(
                                &mut self.atlas,
                                &mut self.coverage_atlas,
                                self.dpi_scale,
                                self.time_s,
                            ),
                        );
                        if let Some(child) = menu.levels.get_mut(depth) {
                            child.hovered_index = child.items.iter().position(|it| !it.disabled && !it.separator);
                            if let Some(first) = child.hovered_index {
                                child.reveal_row(first, scale);
                            }
                        }
                    } else if matches!(key, "enter" | "return") {
                        command = item.command.clone().unwrap_or_else(|| format!("ui.context_menu.select:{}", item.id));
                        self.push_widget_event(command.clone());
                        self.open_context_menu = None;
                        self.view_model.strings.remove("__rh.context_menu_json");
                        self.last_context_menu_json_hash = None;
                    }
                }
            }
            _ => return None,
        }
        // A stationary mouse is sampled every frame. Only real motion should
        // replace keyboard focus or reopen a submenu after Left.
        self.wait_for_menu_motion = Some(self.human_cursor);
        self.invalidate_ui_state();
        Some(command)
    }

    /// Dispatches a keyboard combo directly into the UI shortcut bus tagged with `InputOrigin`
    /// without spoofing OS hardware device IDs or moving the system mouse cursor (`RL-G01`).
    pub fn dispatch_key_with_origin(
        &mut self,
        key_combo: &str,
        origin: InputOrigin,
    ) -> KeyDispatchReceipt {
        let norm = key_combo.trim();
        if self.is_rejected_unarmed_harness(origin) {
            return KeyDispatchReceipt {
                key_combo: norm.into(),
                origin,
                cursor_moved: false,
                focused_id: self.focused_id.clone(),
                matched_command: None,
                accepted: false,
            };
        }
        self.bump_ui_epoch();
        let norm_low = norm.to_ascii_lowercase();

        // Priority Esc dismissal: ContextMenu -> ComboBox -> ColorPicker -> DragNumberEdit -> CodeEditor Find -> Text focus
        if norm_low == "esc" || norm_low == "escape" {
            if self.open_context_menu.take().is_some() {
                self.view_model.strings.remove("__rh.context_menu_json");
                self.last_context_menu_json_hash = None;
                self.invalidate_ui_state();
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: self.focused_id.clone(),
                    matched_command: Some("ui.context_menu.dismiss".into()),
                    accepted: true,
                };
            }
            if self.open_combo_box.take().is_some() {
                self.invalidate_ui_state();
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: self.focused_id.clone(),
                    matched_command: Some("ui.select.close".into()),
                    accepted: true,
                };
            }
            if let Some(pop) = self.open_color_picker.take() {
                let hex = pop.hex_string();
                self.push_widget_event(format!("ui.color.commit:{}:{}", pop.vm_key, hex));
                self.invalidate_ui_state();
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: self.focused_id.clone(),
                    matched_command: Some("ui.color.close".into()),
                    accepted: true,
                };
            }
            if self.drag_number_edit.is_some() {
                self.commit_drag_number_edit(true);
                self.focus_widget(None);
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: None,
                    matched_command: Some("ui.dragnumber.cancel".into()),
                    accepted: true,
                };
            }
            if let Some(cap) = self.pointer_capture.take() {
                if let ActivePointerCapture::TreeRowDrag { grid_id, .. } = cap {
                    if let Some(grid) = self.tree_grids.get_mut(&grid_id) {
                        grid.active_drop_target = None;
                    }
                    self.invalidate_ui_state();
                }
                self.active_id = None;
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: self.focused_id.clone(),
                    matched_command: Some("ui.drag.cancel".into()),
                    accepted: true,
                };
            }
            if let Some(fid) = self.focused_id.clone() {
                if let Some(ce) = self.code_editors.get_mut(&fid) {
                    if ce.find_open {
                        ce.close_find();
                        self.invalidate_ui_state();
                        return KeyDispatchReceipt {
                            key_combo: norm.into(),
                            origin,
                            cursor_moved: false,
                            focused_id: self.focused_id.clone(),
                            matched_command: Some("ui.code.close_find".into()),
                            accepted: true,
                        };
                    }
                }
            }
            if self.is_text_input_focused() {
                if self.focused_id.as_ref().is_some_and(|id| {
                    self.template
                        .as_ref()
                        .and_then(|t| find_template_attr(t, id, "escape-keeps-focus"))
                        .as_deref()
                        == Some("true")
                }) {
                    return KeyDispatchReceipt {
                        key_combo: norm.into(),
                        origin,
                        cursor_moved: false,
                        focused_id: self.focused_id.clone(),
                        matched_command: None,
                        accepted: true,
                    };
                }
                self.focus_widget(None);
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: None,
                    matched_command: Some("ui.input.blur".into()),
                    accepted: true,
                };
            }
        }

        if let Some(command) = self.navigate_context_menu(&norm_low) {
            return KeyDispatchReceipt {
                key_combo: norm.into(),
                origin,
                cursor_moved: false,
                focused_id: self.focused_id.clone(),
                matched_command: Some(command),
                accepted: true,
            };
        }

        // Open ComboBox keyboard navigation (Up / Down / Enter)
        if let Some(ref mut combo) = self.open_combo_box {
            let cnt = combo.filtered_options().len();
            if norm_low == "up" || norm_low == "arrowup" {
                if cnt > 0 {
                    combo.highlighted_index = combo.highlighted_index.saturating_sub(1);
                }
                self.invalidate_ui_state();
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: self.focused_id.clone(),
                    matched_command: Some("ui.select.nav_up".into()),
                    accepted: true,
                };
            } else if norm_low == "down" || norm_low == "arrowdown" {
                if cnt > 0 {
                    combo.highlighted_index = (combo.highlighted_index + 1).min(cnt - 1);
                }
                self.invalidate_ui_state();
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: self.focused_id.clone(),
                    matched_command: Some("ui.select.nav_down".into()),
                    accepted: true,
                };
            } else if norm_low == "enter" || norm_low == "return" {
                let opt = combo
                    .filtered_options()
                    .get(combo.highlighted_index)
                    .cloned();
                if let Some(val) = opt {
                    let cmd = self.select_combo_box_option(&val, true);
                    return KeyDispatchReceipt {
                        key_combo: norm.into(),
                        origin,
                        cursor_moved: false,
                        focused_id: self.focused_id.clone(),
                        matched_command: cmd,
                        accepted: true,
                    };
                }
            }
        }

        if norm_low == "tab" || norm_low == "shift+tab" {
            // If CodeEditor is focused, Tab/Shift+Tab indents code!
            if let Some(fid) = self.focused_id.clone() {
                if let Some(ce) = self.code_editors.get_mut(&fid) {
                    let cb = self.clipboard.clone();
                    if ce.handle_key_combo(norm, cb.as_ref()) {
                        let updated = ce.editor.text().to_string();
                        if let Some(vm_key) = self.focused_vm_key(&fid) {
                            self.view_model.set_string(vm_key, updated);
                        }
                        self.invalidate_ui_state();
                        return KeyDispatchReceipt {
                            key_combo: norm.into(),
                            origin,
                            cursor_moved: false,
                            focused_id: self.focused_id.clone(),
                            matched_command: Some(format!("code.indent:{norm}")),
                            accepted: true,
                        };
                    }
                }
            }
            let act = if norm_low == "tab" {
                AccessibilityAction::FocusNext
            } else {
                AccessibilityAction::FocusPrev
            };
            let matched = self
                .perform_accessibility_action(0, act)
                .ok()
                .and_then(|r| r.focused_dom_id.map(|id| format!("a11y.focus:{id}")));
            return KeyDispatchReceipt {
                key_combo: norm.to_string(),
                origin,
                cursor_moved: false,
                focused_id: self.focused_id.clone(),
                matched_command: matched,
                accepted: true,
            };
        }

        if let Some(gp_act) = GamepadNavAction::from_key_str(&norm_low) {
            let evs = self.dispatch_gamepad_nav(gp_act);
            return KeyDispatchReceipt {
                key_combo: norm.to_string(),
                origin,
                cursor_moved: false,
                focused_id: self.focused_id.clone(),
                matched_command: evs.into_iter().next(),
                accepted: true,
            };
        }

        // Focused CodeEditor shortcuts (Ctrl+F, Ctrl+H, F3, navigation, etc.)
        if let Some(fid) = self.focused_id.clone() {
            if let Some(ce) = self.code_editors.get_mut(&fid) {
                let cb = self.clipboard.clone();
                if ce.handle_key_combo(norm, cb.as_ref()) {
                    let updated = ce.editor.text().to_string();
                    if let Some(vm_key) = self.focused_vm_key(&fid) {
                        self.view_model.set_string(vm_key, updated);
                    }
                    self.invalidate_ui_state();
                    return KeyDispatchReceipt {
                        key_combo: norm.into(),
                        origin,
                        cursor_moved: false,
                        focused_id: self.focused_id.clone(),
                        matched_command: Some(format!("code.key:{norm}")),
                        accepted: true,
                    };
                }
            }
        }

        // Focused CurveEditor / ColorRamp Delete key
        if (norm_low == "delete" || norm_low == "del") && self.focused_id.is_some() {
            let fid = self.focused_id.clone().unwrap();
            if let Some(curve) = self.curve_editors.get_mut(&fid) {
                let evs = curve.delete_selected_keyframes();
                for e in &evs {
                    self.push_widget_event(e.clone());
                }
                self.invalidate_ui_state();
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: Some(fid),
                    matched_command: evs.into_iter().next(),
                    accepted: true,
                };
            }
            if let Some(ramp) = self.color_ramps.get_mut(&fid) {
                let evs = ramp.delete_selected_stop();
                for e in &evs {
                    self.push_widget_event(e.clone());
                }
                self.invalidate_ui_state();
                return KeyDispatchReceipt {
                    key_combo: norm.into(),
                    origin,
                    cursor_moved: false,
                    focused_id: Some(fid),
                    matched_command: evs.into_iter().next(),
                    accepted: true,
                };
            }
        }

        // Focused TreeDataGrid / TreeRow keyboard navigation (Up/Down/Home/End/F2)
        if let Some(fid) = self.focused_id.clone() {
            let grid_key_opt = if self.tree_grids.contains_key(&fid) {
                Some(fid.clone())
            } else if let Some((base, _)) = fid.split_once("_node_") {
                if self.tree_grids.contains_key(base) {
                    Some(base.to_string())
                } else {
                    self.template
                        .as_ref()
                        .and_then(|t| find_template_attr(t, base, "source"))
                        .filter(|s| self.tree_grids.contains_key(s))
                }
            } else {
                self.template
                    .as_ref()
                    .and_then(|t| find_template_attr(t, &fid, "source"))
                    .filter(|s| self.tree_grids.contains_key(s))
            };
            if let Some(gkey) = grid_key_opt {
                if norm_low == "f2" {
                    if let Some(nid) = self.tree_grids.get(&gkey).and_then(|g| g.selected_node()) {
                        let cmd = format!("ui.tree.rename_start:{gkey}:{nid}");
                        self.push_widget_event(cmd.clone());
                        return KeyDispatchReceipt {
                            key_combo: norm.into(),
                            origin,
                            cursor_moved: false,
                            focused_id: Some(fid),
                            matched_command: Some(cmd),
                            accepted: true,
                        };
                    }
                } else if matches!(
                    norm_low.as_str(),
                    "up" | "arrowup" | "down" | "arrowdown" | "home" | "end"
                ) {
                    if let Some(nid) = self
                        .tree_grids
                        .get_mut(&gkey)
                        .and_then(|g| g.navigate_selection(norm, self.input_shift_held))
                    {
                        let cmd = format!("ui.treegrid.select:{gkey}:{nid}");
                        self.push_widget_event(cmd.clone());
                        self.invalidate_ui_state();
                        return KeyDispatchReceipt {
                            key_combo: norm.into(),
                            origin,
                            cursor_moved: false,
                            focused_id: Some(fid),
                            matched_command: Some(cmd),
                            accepted: true,
                        };
                    }
                } else if matches!(
                    norm_low.as_str(),
                    "left" | "arrowleft" | "right" | "arrowright" | "enter" | "return"
                ) {
                    let act = match norm_low.as_str() {
                        "left" | "arrowleft" => GamepadNavAction::Left,
                        "right" | "arrowright" => GamepadNavAction::Right,
                        _ => GamepadNavAction::Confirm,
                    };
                    if let Some(evs) = self
                        .tree_grids
                        .get_mut(&gkey)
                        .map(|g| g.handle_gamepad_nav(act))
                    {
                        let first = evs.first().cloned();
                        for e in evs {
                            self.push_widget_event(e);
                        }
                        if first.is_some() {
                            self.invalidate_ui_state();
                            return KeyDispatchReceipt {
                                key_combo: norm.into(),
                                origin,
                                cursor_moved: false,
                                focused_id: Some(fid),
                                matched_command: first,
                                accepted: true,
                            };
                        }
                    }
                }
            }
        }

        let editor_consumed = self.handle_editor_key_combo(norm);
        let matched_command = if editor_consumed {
            Some(format!("editor.text_key:{norm}"))
        } else if (norm_low == "enter" || norm_low == "return" || norm_low == "space")
            && self
                .focused_id
                .as_deref()
                .and_then(|fid| self.last_packet.accessibility_snapshot.find_by_id(fid))
                .map(|n| {
                    matches!(
                        n.role,
                        AccessibilityRole::Button
                            | AccessibilityRole::CheckBox
                            | AccessibilityRole::Switch
                            | AccessibilityRole::MenuItem
                            | AccessibilityRole::Tab
                    )
                })
                .unwrap_or(false)
        {
            let fnid = self
                .focused_id
                .as_deref()
                .map(stable_accessibility_node_id)
                .unwrap_or(0);
            self.perform_accessibility_action(fnid, AccessibilityAction::Invoke)
                .ok()
                .and_then(|r| r.dispatched_command)
        } else {
            match norm_low.as_str() {
                "ctrl+s" | "cmd+s" => Some("file.save".to_string()),
                "ctrl+z" | "cmd+z" => Some("edit.undo".to_string()),
                "ctrl+y" | "ctrl+shift+z" => Some("edit.redo".to_string()),
                "f5" | "space" => Some("play.toggle".to_string()),
                "f6" => Some("render.toggle_pause".to_string()),
                "escape" | "esc" => Some("guide.control:stop".to_string()),
                "enter" | "return" => Some("guide.control:next".to_string()),
                _ => None,
            }
        };
        self.push_guide_event(
            "guide.key_event",
            serde_json::json!({
                "key_combo": norm,
                "origin": origin,
                "matched_command": matched_command,
                "focused_id": self.focused_id,
                "cursor_moved": false,
            }),
        );
        KeyDispatchReceipt {
            key_combo: norm.to_string(),
            origin,
            cursor_moved: false,
            focused_id: self.focused_id.clone(),
            matched_command,
            accepted: true,
        }
    }

    pub(super) fn update_open_color_picker_point(
        &mut self,
        px: f32,
        py: f32,
        commit: bool,
    ) -> Option<(String, String)> {
        let dpi = normalize_dpi_scale(self.dpi_scale);
        let pop = self.open_color_picker.as_mut()?;
        pop.compute_rects_scaled(self.env.viewport_w, self.env.viewport_h, dpi);
        let sv = pop.sv_rect;
        let hr = pop.hue_rect;
        let ar = pop.alpha_rect;
        let hdrr = pop.hdr_rect;
        let mut hdr_evt: Option<(String, f32)> = None;
        let changed = if px >= sv[0] && py >= sv[1] && px <= sv[0] + sv[2] && py <= sv[1] + sv[3] {
            pop.sat = ((px - sv[0]) / sv[2].max(1.0)).clamp(0.0, 1.0);
            pop.val = (1.0 - (py - sv[1]) / sv[3].max(1.0)).clamp(0.0, 1.0);
            true
        } else if px >= hr[0] && py >= hr[1] && px <= hr[0] + hr[2] && py <= hr[1] + hr[3] {
            pop.hue = (((px - hr[0]) / hr[2].max(1.0)).clamp(0.0, 1.0)) * 359.9;
            true
        } else if px >= ar[0] && py >= ar[1] && px <= ar[0] + ar[2] && py <= ar[1] + ar[3] {
            pop.alpha = ((px - ar[0]) / ar[2].max(1.0)).clamp(0.0, 1.0);
            true
        } else if pop.hdr
            && px >= hdrr[0]
            && py >= hdrr[1]
            && px <= hdrr[0] + hdrr[2]
            && py <= hdrr[1] + hdrr[3]
        {
            pop.hdr_intensity = (((px - hdrr[0]) / hdrr[2].max(1.0)).clamp(0.0, 1.0)) * 8.0;
            hdr_evt = Some((pop.vm_key.clone(), pop.hdr_intensity));
            true
        } else {
            false
        };
        if !changed {
            return None;
        }
        let vm_key = pop.vm_key.clone();
        let hex = pop.hex_string();
        if let Some((vm_k, intensity)) = hdr_evt {
            self.view_model
                .set_float(format!("{vm_k}.HdrIntensity"), intensity);
            self.push_widget_event(format!("ui.color.hdr:{vm_k}:{intensity:.3}"));
        }
        self.view_model.set_string(vm_key.clone(), hex.clone());
        let evt = if commit {
            format!("ui.color.commit:{vm_key}:{hex}")
        } else {
            format!("ui.color.change:{vm_key}:{hex}")
        };
        self.push_widget_event(evt);
        self.invalidate_ui_state();
        Some((vm_key, hex))
    }

    pub(super) fn commit_drag_number_edit(&mut self, cancel: bool) -> Option<String> {
        let edit = self.drag_number_edit.take()?;
        let out_cmd = if cancel {
            self.view_model
                .set_float(edit.vm_key.clone(), edit.original_val);
            self.push_widget_event(format!(
                "ui.dragnumber.change:{}:{:.6}",
                edit.vm_key, edit.original_val
            ));
            None
        } else {
            let parsed = self
                .text_editors
                .get(&edit.node_id)
                .and_then(|ed| eval_math_expr(ed.text()))
                .unwrap_or(edit.original_val);
            let lo = edit.min_v.min(edit.max_v);
            let hi = edit.min_v.max(edit.max_v);
            let clamped = if parsed.is_finite() {
                parsed.clamp(lo, hi)
            } else {
                edit.original_val
            };
            self.view_model.set_float(edit.vm_key.clone(), clamped);
            let cmd = format!("ui.dragnumber.commit:{}:{clamped:.6}", edit.vm_key);
            self.push_widget_event(cmd.clone());
            Some(cmd)
        };
        self.text_editors.remove(&edit.node_id);
        self.invalidate_ui_state();
        out_cmd
    }

    /// Commits any active inline `<DragNumber>` or single-line `<TextInput>` / `<SearchBox>` edit
    /// and clears UI keyboard focus + OS IME state (e.g. when clicking/right-clicking the 3D scene).
    pub(super) fn commit_and_blur_focused_input(&mut self) {
        let committed_dn = self.commit_drag_number_edit(false).is_some();
        let prev_focus = self.focused_id.take();
        if let Some(ref prev_fid) = prev_focus {
            if let Some(ed) = self.text_editors.get(prev_fid) {
                if !ed.multiline {
                    let txt = ed.text().to_string();
                    if let Some(vm_k) = self.focused_vm_key(prev_fid) {
                        self.view_model.set_string(vm_k.clone(), txt.clone());
                        self.push_widget_event(format!("ui.input.commit:{vm_k}:{txt}"));
                    }
                    self.text_editors.remove(prev_fid);
                }
            }
        }
        if prev_focus.is_some() || committed_dn || self.focus_ring_visible {
            self.focus_ring_visible = false;
            self.active_ime_area = None;
            self.editor_drag_id = None;
            self.editor_press = None;
            self.sync_os_ime_window_state();
            self.invalidate_ui_state();
        }
    }

    pub(super) fn apply_builtin_widget_action(&mut self, cmd: &str, local_x: f32, width: f32) {
        if let Some(vm_key) = cmd.strip_prefix("ui.checkbox.toggle:") {
            let next = !self.view_model.eval_bool(vm_key);
            self.view_model.set_bool(vm_key.to_string(), next);
            self.push_widget_event(format!("ui.checkbox.changed:{vm_key}:{next}"));
            self.invalidate_ui_state();
        } else if let Some(rest) = cmd.strip_prefix("ui.select.open:") {
            if let Some((node_id, vm_key)) = rest.split_once(':') {
                self.open_combo_box_for_node(node_id, vm_key);
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.select.set:") {
            if let Some((vm_key, val)) = rest.split_once(':') {
                self.view_model
                    .set_string(vm_key.to_string(), val.to_string());
                self.push_widget_event(cmd.to_string());
                self.push_widget_event(format!("ui.select.changed:{vm_key}:{val}"));
                self.invalidate_ui_state();
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.select.cycle:") {
            if let Some((vm_key, opts_csv)) = rest.split_once(':') {
                let opts: Vec<&str> = opts_csv
                    .split(',')
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .collect();
                if !opts.is_empty() {
                    let cur = self
                        .view_model
                        .strings
                        .get(vm_key)
                        .map(String::as_str)
                        .unwrap_or(opts[0]);
                    let pos = opts.iter().position(|&o| o == cur).unwrap_or(0);
                    let next = opts[(pos + 1) % opts.len()];
                    self.view_model
                        .set_string(vm_key.to_string(), next.to_string());
                    self.push_widget_event(format!("ui.select.changed:{vm_key}:{next}"));
                    self.invalidate_ui_state();
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.slider.set:") {
            let parts: Vec<&str> = rest.split(':').collect();
            if parts.len() >= 3 {
                let vm_key = parts[0];
                let min_v = parts[1].parse::<f32>().unwrap_or(0.0);
                let max_v = parts[2].parse::<f32>().unwrap_or(1.0);
                let ratio = (local_x / width.max(1.0)).clamp(0.0, 1.0);
                let val = min_v + (max_v - min_v) * ratio;
                self.view_model.set_float(vm_key.to_string(), val);
                self.push_widget_event(format!("ui.slider.change:{vm_key}:{val:.6}"));
                self.invalidate_ui_state();
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.color.toggle:") {
            if let Some((picker_id, vm_key)) = rest.split_once(':') {
                if self
                    .open_color_picker
                    .as_ref()
                    .is_some_and(|p| p.picker_id == picker_id)
                {
                    if let Some(pop) = self.open_color_picker.take() {
                        self.push_widget_event(format!(
                            "ui.color.commit:{}:{}",
                            pop.vm_key,
                            pop.hex_string()
                        ));
                    }
                } else {
                    let anchor_rect = self
                        .pointer_entries()
                        .iter()
                        .find(|(i, _)| i.id == picker_id)
                        .map(|(i, _)| i.rect)
                        .unwrap_or([self.env.viewport_w * 0.5, 160.0, 120.0, 24.0]);
                    let hex = self
                        .view_model
                        .strings
                        .get(vm_key)
                        .cloned()
                        .unwrap_or_else(|| "#DCE4F0".to_string());
                    let rgba = parse_color_or_default(&hex, [0.86, 0.89, 0.94, 1.0]);
                    let hdr = self
                        .template
                        .as_ref()
                        .and_then(|tpl| find_template_attr(tpl, picker_id, "hdr"))
                        .map(|v| v == "true")
                        .unwrap_or(false);
                    let mut pop = OpenColorPickerState::from_rgba_scaled(
                        picker_id.to_string(),
                        vm_key.to_string(),
                        anchor_rect,
                        hdr,
                        rgba,
                        self.env.viewport_w,
                        self.env.viewport_h,
                        self.dpi_scale,
                    );
                    if !self.color_swatches.is_empty() {
                        pop.swatches = self.color_swatches.clone();
                        pop.compute_rects_scaled(
                            self.env.viewport_w,
                            self.env.viewport_h,
                            self.dpi_scale,
                        );
                    }
                    self.open_color_picker = Some(pop);
                }
                self.invalidate_ui_state();
            }
        } else if let Some(grid_id) = cmd.strip_prefix("ui.treegrid.clear_selection:") {
            // Opt-in background hit. Row actions, modified clicks and context menus keep their own routing.
            if self.pointer_button == 1
                && !self.input_ctrl_held
                && !self.input_shift_held
                && !self.input_alt_held
            {
                if let Some(grid) = self.tree_grids.get_mut(grid_id).filter(|g| g.multi_select) {
                    grid.select_node(None);
                    self.push_widget_event(format!("ui.tree.multi_select:{grid_id}:"));
                    self.invalidate_ui_state();
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.treegrid.toggle:") {
            if let Some((grid_id, nid_s)) = rest.split_once(':') {
                if let Ok(nid) = nid_s.parse::<u32>() {
                    if let Some(grid) = self.tree_grids.get_mut(grid_id) {
                        grid.toggle_expand(nid);
                        self.push_widget_event(cmd.to_string());
                        self.invalidate_ui_state();
                    }
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.treegrid.sort:") {
            if let Some((grid_id, col_s)) = rest.split_once(':') {
                if let Ok(col_idx) = col_s.parse::<usize>() {
                    if let Some(grid) = self.tree_grids.get_mut(grid_id) {
                        grid.cycle_sort_column(col_idx);
                        self.push_widget_event(cmd.to_string());
                        self.invalidate_ui_state();
                    }
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.treegrid.select:") {
            let parts: Vec<&str> = rest.splitn(3, ':').collect();
            if parts.len() >= 2 {
                if let Ok(nid) = parts[1].parse::<u32>() {
                    if let Some(grid) = self.tree_grids.get_mut(parts[0]) {
                        grid.select_with_modifiers(
                            nid,
                            self.input_ctrl_held,
                            self.input_shift_held,
                        );
                        let event = if grid.multi_select
                            && (self.input_ctrl_held || self.input_shift_held)
                        {
                            // Use the grid's visible projection for ranges. Put the primary last,
                            // even when the user Shift-clicked backwards. Empty means deselect all.
                            let primary = grid.selected_node();
                            let items = grid
                                .selected_nodes()
                                .iter()
                                .copied()
                                .filter(|&i| Some(i) != primary)
                                .chain(primary)
                                .filter_map(|i| grid.node(i).map(|n| n.semantic_id.as_str()))
                                .collect::<Vec<_>>()
                                .join(",");
                            format!("ui.tree.multi_select:{}:{items}", parts[0])
                        } else {
                            cmd.to_string()
                        };
                        self.push_widget_event(event);
                        self.invalidate_ui_state();
                    }
                }
            }
        } else if cmd.starts_with("ui.treegrid.vis:") {
            self.push_widget_event(cmd.to_string());
            self.invalidate_ui_state();
        } else if let Some(rest) = cmd.strip_prefix("ui.radio.select:") {
            if let Some((vm_key, val)) = rest.split_once(':') {
                self.view_model
                    .set_string(vm_key.to_string(), val.to_string());
                self.push_widget_event(format!("ui.radio.changed:{vm_key}:{val}"));
                self.invalidate_ui_state();
            }
        } else if let Some(node_id) = cmd.strip_prefix("ui.splitbutton.hit:") {
            let (pcmd, mcmd) = self
                .template
                .as_ref()
                .map(|t| {
                    (
                        find_template_attr(t, node_id, "primary-cmd"),
                        find_template_attr(t, node_id, "menu-cmd"),
                    )
                })
                .unwrap_or((None, None));
            let div_x = (width - 24.0).max(width * 0.65);
            if local_x >= div_x {
                let ev = mcmd.unwrap_or_else(|| format!("ui.splitbutton.menu:{node_id}"));
                self.push_widget_event(ev);
            } else {
                let ev = pcmd.unwrap_or_else(|| format!("ui.splitbutton.primary:{node_id}"));
                self.push_widget_event(ev);
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.segmented.hit:") {
            if let Some((node_id, vm_key)) = rest.split_once(':') {
                if let Some(opts_csv) = self
                    .template
                    .as_ref()
                    .and_then(|t| find_template_attr(t, node_id, "options"))
                {
                    let opts: Vec<&str> = opts_csv
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !opts.is_empty() {
                        let idx = ((local_x / width.max(1.0)) * opts.len() as f32)
                            .floor()
                            .clamp(0.0, (opts.len() - 1) as f32)
                            as usize;
                        let val = opts[idx];
                        self.view_model
                            .set_string(vm_key.to_string(), val.to_string());
                        self.push_widget_event(format!("ui.segmented.changed:{vm_key}:{val}"));
                        self.invalidate_ui_state();
                    }
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.section.toggle:") {
            if let Some((node_id, exp_key)) = rest.split_once(':') {
                let cur = if let Some(&b) = self.view_model.bools.get(exp_key) {
                    b
                } else {
                    self.template
                        .as_ref()
                        .and_then(|t| find_template_attr(t, node_id, "expanded"))
                        .map(|v| v != "false" && v != "0")
                        .unwrap_or(true)
                };
                let next = !cur;
                self.view_model.set_bool(exp_key.to_string(), next);
                self.push_widget_event(format!("ui.section.toggled:{node_id}:{next}"));
                self.invalidate_ui_state();
            }
        } else if let Some(rest) = cmd.strip_prefix("ui.tabbar.hit:") {
            if let Some((node_id, vm_key)) = rest.split_once(':') {
                let closable = self
                    .template
                    .as_ref()
                    .and_then(|t| find_template_attr(t, node_id, "closable"))
                    .is_some_and(|v| v == "true");
                let tabs = self.resolve_tab_bar_node(node_id);
                if !tabs.is_empty() {
                    let spans = Self::compute_tab_bar_spans(width, &tabs, closable);
                    let idx = spans
                        .iter()
                        .position(|(ox, tw)| local_x >= *ox && local_x <= *ox + *tw)
                        .unwrap_or_else(|| if local_x <= 0.0 { 0 } else { tabs.len() - 1 });
                    let tab_name = tabs[idx].clone();
                    let (tab_ox, tab_w) = spans[idx];
                    let in_tab_x = local_x - tab_ox;
                    let is_close = (closable && in_tab_x >= tab_w - 20.0 && tab_w > 40.0)
                        || self.pointer_button == 2;
                    if is_close {
                        self.push_widget_event(format!("tab.close:{node_id}:{tab_name}"));
                    } else {
                        self.view_model
                            .set_string(vm_key.to_string(), tab_name.clone());
                        self.push_widget_event(format!("tab.select:{node_id}:{tab_name}"));
                    }
                    self.invalidate_ui_state();
                }
            }
        }
    }

    /// Origin-tagged pointer down/up wrapper that rejects unarmed `InputOrigin::TestHarness` calls.
    pub fn set_pointer_down_with_origin(
        &mut self,
        px: f32,
        py: f32,
        down: bool,
        origin: InputOrigin,
    ) -> Option<String> {
        if self.is_rejected_unarmed_harness(origin) {
            return None;
        }
        self.set_pointer_down(px, py, down)
    }

    /// Dev-only synthetic pointer driver (`InputOrigin::TestHarness`) traversing the exact same
    /// hover/focus/hit-test/`ui.context_menu.open:` pipeline as `InputOrigin::Human`.
    #[cfg(feature = "dev-tools")]
    pub fn dispatch_test_harness_pointer(
        &mut self,
        action: &str,
        px: f32,
        py: f32,
        button: u32,
    ) -> Result<UiHitResult, String> {
        if !self.test_harness_armed {
            return Err("test_harness_not_armed".into());
        }
        let btn_code = match button {
            2 => 2u32,
            3 | 4 => 3u32,
            _ => 1u32,
        };
        self.pointer_button = btn_code;
        self.view_model
            .set_string("__rh.pointer_button".to_string(), btn_code.to_string());
        match action {
            "move" | "hover" => {
                if self.pointer_is_down {
                    let _ =
                        self.set_pointer_down_with_origin(px, py, true, InputOrigin::TestHarness);
                }
                let hovered = self.update_hover_with_origin(px, py, InputOrigin::TestHarness);
                Ok(UiHitResult {
                    blocked_3d_scene: hovered.is_some(),
                    hit_element_id: hovered,
                    hit_guide_id: None,
                    dispatched_command: None,
                    local_pos: [px, py],
                    origin: InputOrigin::TestHarness,
                    cursor_moved: false,
                    user_deviated: false,
                })
            }
            "down" => {
                let _ = self.update_hover_with_origin(px, py, InputOrigin::TestHarness);
                let _ = self.set_pointer_down_with_origin(px, py, true, InputOrigin::TestHarness);
                Ok(self.hit_test_click_with_origin(px, py, InputOrigin::TestHarness))
            }
            "up" => {
                let _ = self.set_pointer_down_with_origin(px, py, false, InputOrigin::TestHarness);
                let hovered = self.update_hover_with_origin(px, py, InputOrigin::TestHarness);
                Ok(UiHitResult {
                    blocked_3d_scene: hovered.is_some(),
                    hit_element_id: hovered,
                    hit_guide_id: None,
                    dispatched_command: None,
                    local_pos: [px, py],
                    origin: InputOrigin::TestHarness,
                    cursor_moved: false,
                    user_deviated: false,
                })
            }
            "click" => {
                let _ = self.update_hover_with_origin(px, py, InputOrigin::TestHarness);
                let _ = self.set_pointer_down_with_origin(px, py, true, InputOrigin::TestHarness);
                let hit = self.hit_test_click_with_origin(px, py, InputOrigin::TestHarness);
                let _ = self.set_pointer_down_with_origin(px, py, false, InputOrigin::TestHarness);
                let _ = self.update_hover_with_origin(px, py, InputOrigin::TestHarness);
                Ok(hit)
            }
            other => Err(format!("unknown_harness_pointer_action:{other}")),
        }
    }

    // Row hit records carry the actual data source and visible node. The container
    // id can differ from the source, and scroll offsets are already applied.
    fn row_drop_target(
        &self,
        key: &str,
        src: u32,
        point: [f32; 2],
    ) -> Option<(u32, crate::tree_data_grid::TreeDropMode)> {
        let (_, row, _, local) = self.pointer_target(point)?;
        let mut parts = row
            .on_click
            .as_deref()?
            .strip_prefix("ui.treegrid.select:")?
            .splitn(3, ':');
        if parts.next()? != key || !(0.25..=0.75).contains(&(local[1] / row.rect[3])) {
            return None;
        }
        let dst = parts.next()?.parse::<u32>().ok()?;
        let grid = self.tree_grids.get(key)?;
        if grid.node(dst)?.semantic_id != parts.next()?
            || !grid.can_reparent(src, dst)
            || grid.node(src)?.parent == Some(dst)
        {
            return None;
        }
        Some((dst, crate::tree_data_grid::TreeDropMode::Inside))
    }

    /// Updates `:active` press state, starts mouse-drag selection inside `<RichTextEditor>` / `<TextInput>`,
    /// and drives continuous scrubbing across `<DragNumber>`, `<Slider>`, `<ColorPicker>`, `<Splitter>`, `<NodeGraphCanvas>`, and `<TimelineCanvas>`.
    pub fn set_pointer_down(&mut self, px: f32, py: f32, down: bool) -> Option<String> {
        self.sync_vm_input_channels();
        if down {
            self.active_tooltip.reset();
        }
        if down && self.editor_drag_id.is_some() {
            // Held moves are delivered through this entry point as well as hover.
            self.editor_pointer_drag(px, py);
            return self.editor_drag_id.clone();
        }
        if !down {
            if self.editor_drag_id.is_some() {
                self.editor_pointer_drag(px, py);
            }
            self.editor_drag_id = None;
            self.editor_press = None;
            let prev = self.active_id.take();
            if let Some(cap) = self.pointer_capture.take() {
                match cap {
                    ActivePointerCapture::DragNumber {
                        node_id,
                        vm_key,
                        current_val,
                        initial_val,
                        min_v,
                        max_v,
                        precision,
                        moved_beyond_3px,
                        ..
                    } => {
                        if !moved_beyond_3px {
                            let text = format_drag_number(current_val, precision);
                            let mut ed = RichTextEditor::with_text(node_id.clone(), false, &text);
                            ed.handle_key_combo("Ctrl+A", self.clipboard.as_ref());
                            self.text_editors.insert(node_id.clone(), ed);
                            self.focused_id = Some(node_id.clone());
                            self.focus_ring_visible = true;
                            self.drag_number_edit = Some(DragNumberEditState {
                                node_id,
                                vm_key,
                                original_val: initial_val,
                                min_v,
                                max_v,
                                precision,
                            });
                            self.refresh_focused_editor_ime_area();
                            self.sync_os_ime_window_state();
                        } else {
                            self.view_model.set_float(vm_key.clone(), current_val);
                            self.push_widget_event(format!(
                                "ui.dragnumber.commit:{vm_key}:{current_val:.6}"
                            ));
                        }
                        self.invalidate_ui_state();
                    }
                    ActivePointerCapture::Slider {
                        vm_key, last_val, ..
                    } => {
                        self.push_widget_event(format!("ui.slider.commit:{vm_key}:{last_val:.6}"));
                    }
                    ActivePointerCapture::ColorPickerPad { vm_key, .. }
                    | ActivePointerCapture::ColorPickerHue { vm_key, .. }
                    | ActivePointerCapture::ColorPickerAlpha { vm_key, .. }
                    | ActivePointerCapture::ColorPickerHdr { vm_key, .. } => {
                        if let Some(pop) = &self.open_color_picker {
                            let hex = pop.hex_string();
                            self.push_widget_event(format!("ui.color.commit:{vm_key}:{hex}"));
                        }
                        self.invalidate_ui_state();
                    }
                    ActivePointerCapture::Splitter {
                        node_id,
                        last_px,
                        last_py,
                        start_px,
                        start_py,
                    } => {
                        self.push_widget_event(format!(
                            "ui.splitter.commit:{node_id}:{:.2}:{:.2}",
                            last_px - start_px,
                            last_py - start_py
                        ));
                    }
                    ActivePointerCapture::ScrollBarThumb { .. } => {
                        self.invalidate_ui_state();
                    }
                    ActivePointerCapture::TreeColumnResize {
                        grid_id, col_index, ..
                    } => {
                        self.push_widget_event(format!("ui.tree.col_resize:{grid_id}:{col_index}"));
                        self.invalidate_ui_state();
                    }
                    ActivePointerCapture::TreeRowDrag {
                        grid_id,
                        src_node_id,
                        active,
                        ..
                    } => {
                        let released = self
                            .presented_point(px, py)
                            .and_then(|point| self.row_drop_target(&grid_id, src_node_id, point));
                        let drop_res = if let Some(grid) = self.tree_grids.get_mut(&grid_id) {
                            let target = grid.active_drop_target.take();
                            if active {
                                if let Some((dst_id, mode)) = target {
                                    if grid.drop_on_row {
                                        if released == target {
                                            grid.node(src_node_id).zip(grid.node(dst_id)).map(
                                                |(src, dst)| {
                                                    format!(
                                                        "ui.tree.reparent:{grid_id}:{}:{}:inside",
                                                        src.semantic_id, dst.semantic_id
                                                    )
                                                },
                                            )
                                        } else {
                                            None
                                        }
                                    } else if grid.reparent_node(src_node_id, dst_id, mode) {
                                        let mode_s = match mode {
                                            crate::tree_data_grid::TreeDropMode::Above => "above",
                                            crate::tree_data_grid::TreeDropMode::Inside => "inside",
                                            crate::tree_data_grid::TreeDropMode::Below => "below",
                                        };
                                        Some(format!(
                                            "ui.tree.reparent:{grid_id}:{src_node_id}:{dst_id}:{mode_s}"
                                        ))
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if let Some(evt) = drop_res {
                            self.push_widget_event(evt);
                        }
                        self.invalidate_ui_state();
                    }
                    ActivePointerCapture::NodeGraph { graph_id, rect, .. } => {
                        if let Some([lx, ly]) = self.presented_point(px, py) {
                            let mut evs = Vec::new();
                            if let Some(g) = self.node_graphs.get_mut(&graph_id) {
                                evs = g.pointer_up(rect, lx, ly);
                            }
                            for e in evs {
                                self.push_widget_event(e);
                            }
                            self.invalidate_ui_state();
                        }
                    }
                    ActivePointerCapture::Timeline { timeline_id, .. } => {
                        let playhead_opt = if let Some(tl) = self.timelines.get_mut(&timeline_id) {
                            tl.pointer_up();
                            Some(tl.playhead_s)
                        } else {
                            None
                        };
                        if let Some(ph) = playhead_opt {
                            self.push_widget_event(format!(
                                "ui.timeline.commit:{timeline_id}:{ph:.3}"
                            ));
                            self.invalidate_ui_state();
                        }
                    }
                    ActivePointerCapture::CurveEditor { curve_id, .. } => {
                        let (evs, json_opt) = if let Some(c) = self.curve_editors.get_mut(&curve_id)
                        {
                            let evs = c.pointer_up();
                            let j = if !evs.is_empty() {
                                Some(c.to_json_string())
                            } else {
                                None
                            };
                            (evs, j)
                        } else {
                            (Vec::new(), None)
                        };
                        for e in evs {
                            self.push_widget_event(e);
                        }
                        if let Some(j) = json_opt {
                            if let Some(src_k) = self
                                .template
                                .as_ref()
                                .and_then(|t| find_template_attr(t, &curve_id, "source"))
                            {
                                self.view_model.set_string(src_k, j);
                            }
                        }
                        self.invalidate_ui_state();
                    }
                    ActivePointerCapture::ColorRamp { ramp_id, .. } => {
                        let (evs, json_opt) = if let Some(r) = self.color_ramps.get_mut(&ramp_id) {
                            let evs = r.pointer_up();
                            let j = if !evs.is_empty() {
                                Some(r.to_json_string())
                            } else {
                                None
                            };
                            (evs, j)
                        } else {
                            (Vec::new(), None)
                        };
                        for e in evs {
                            self.push_widget_event(e);
                        }
                        if let Some(j) = json_opt {
                            if let Some(src_k) = self
                                .template
                                .as_ref()
                                .and_then(|t| find_template_attr(t, &ramp_id, "source"))
                            {
                                self.view_model.set_string(src_k, j);
                            }
                        }
                        self.invalidate_ui_state();
                    }
                    ActivePointerCapture::TabDrag {
                        tabbar_id,
                        from_index,
                        start_px,
                        tab_rects,
                        ..
                    } => {
                        if let Some([lx, _ly]) = self.presented_point(px, py) {
                            if (lx - start_px).abs() >= 12.0 && !tab_rects.is_empty() {
                                let to_index = tab_rects
                                    .iter()
                                    .position(|r| lx >= r[0] && lx <= r[0] + r[2])
                                    .unwrap_or_else(|| {
                                        if lx < tab_rects[0][0] {
                                            0
                                        } else {
                                            tab_rects.len() - 1
                                        }
                                    });
                                if to_index != from_index {
                                    self.push_widget_event(format!(
                                        "tab.reorder:{tabbar_id}:{from_index}:{to_index}"
                                    ));
                                    if let Some(tkey) = self.template.as_ref().and_then(|t| {
                                        find_template_attr(t, &tabbar_id, "tabs")
                                            .or_else(|| find_template_attr(t, &tabbar_id, "items"))
                                    }) {
                                        let key_clean = tkey
                                            .trim_start_matches('{')
                                            .trim_end_matches('}')
                                            .trim();
                                        if let Some(list) = self.view_model.lists.get_mut(key_clean)
                                        {
                                            if from_index < list.len() && to_index < list.len() {
                                                let item = list.remove(from_index);
                                                list.insert(to_index, item);
                                            }
                                        } else if let Some(csv) =
                                            self.view_model.strings.get_mut(key_clean)
                                        {
                                            let mut items: Vec<String> = csv
                                                .split(',')
                                                .map(|s| s.trim().to_string())
                                                .filter(|s| !s.is_empty())
                                                .collect();
                                            if from_index < items.len() && to_index < items.len() {
                                                let item = items.remove(from_index);
                                                items.insert(to_index, item);
                                                *csv = items.join(",");
                                            }
                                        }
                                    }
                                    self.invalidate_ui_state();
                                }
                            }
                        }
                    }
                }
            }
            return prev;
        }

        let Some([px, py]) = self.presented_point(px, py) else {
            self.active_id = None;
            self.editor_drag_id = None;
            self.pointer_capture = None;
            return None;
        };

        // Continue an active drag capture while pointer is held down
        if let Some(mut cap) = self.pointer_capture.take() {
            let active_ret = self.active_id.clone();
            match &mut cap {
                ActivePointerCapture::DragNumber {
                    vm_key,
                    start_px,
                    start_py,
                    last_px,
                    current_val,
                    min_v,
                    max_v,
                    step,
                    moved_beyond_3px,
                    ..
                } => {
                    let dx = px - *last_px;
                    *last_px = px;
                    if (px - *start_px).abs() > 3.0 || (py - *start_py).abs() > 3.0 {
                        *moved_beyond_3px = true;
                    }
                    if *moved_beyond_3px && dx.abs() > 0.001 {
                        let mult = if self.input_shift_held {
                            0.1
                        } else if self.input_ctrl_held {
                            10.0
                        } else {
                            1.0
                        };
                        let lo = (*min_v).min(*max_v);
                        let hi = (*min_v).max(*max_v);
                        *current_val = (*current_val + dx * (*step) * mult).clamp(lo, hi);
                        self.view_model.set_float(vm_key.clone(), *current_val);
                        self.push_widget_event(format!(
                            "ui.dragnumber.change:{vm_key}:{:.6}",
                            *current_val
                        ));
                        self.invalidate_ui_state();
                    }
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::Slider {
                    vm_key,
                    rect,
                    min_v,
                    max_v,
                    last_val,
                    ..
                } => {
                    let ratio = ((px - rect[0]) / rect[2].max(1.0)).clamp(0.0, 1.0);
                    let next = *min_v + (*max_v - *min_v) * ratio;
                    if (next - *last_val).abs() > 1e-5 {
                        *last_val = next;
                        self.view_model.set_float(vm_key.clone(), next);
                        self.push_widget_event(format!("ui.slider.change:{vm_key}:{next:.6}"));
                        self.invalidate_ui_state();
                    }
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::ColorPickerPad { .. }
                | ActivePointerCapture::ColorPickerHue { .. }
                | ActivePointerCapture::ColorPickerAlpha { .. }
                | ActivePointerCapture::ColorPickerHdr { .. } => {
                    self.update_open_color_picker_point(px, py, false);
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::Splitter {
                    node_id,
                    last_px,
                    last_py,
                    ..
                } => {
                    let dx = px - *last_px;
                    let dy = py - *last_py;
                    if dx.abs() > 0.05 || dy.abs() > 0.05 {
                        *last_px = px;
                        *last_py = py;
                        self.push_widget_event(format!(
                            "ui.splitter.drag:{node_id}:{dx:.2}:{dy:.2}"
                        ));
                    }
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::ScrollBarThumb {
                    node_id,
                    vertical,
                    start_mouse,
                    start_scroll,
                    max_scroll,
                    track_rect,
                    thumb_rect,
                } => {
                    let travel = if *vertical {
                        (track_rect[3] - thumb_rect[3]).max(1.0)
                    } else {
                        (track_rect[2] - thumb_rect[2]).max(1.0)
                    };
                    let delta = if *vertical { py } else { px } - *start_mouse;
                    let next_scroll =
                        (*start_scroll + (delta / travel) * (*max_scroll)).clamp(0.0, *max_scroll);
                    if *vertical {
                        self.scroll_offsets.insert(node_id.clone(), next_scroll);
                        if let Some(ed) = self.text_editors.get_mut(node_id) {
                            ed.scroll_y = next_scroll;
                        }
                        if let Some(ce) = self.code_editors.get_mut(node_id) {
                            ce.editor.scroll_y = next_scroll;
                        }
                    } else {
                        self.scroll_offsets_x.insert(node_id.clone(), next_scroll);
                    }
                    self.invalidate_ui_state();
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::TreeColumnResize {
                    grid_id,
                    col_index,
                    start_px,
                    start_width,
                } => {
                    let next_w = *start_width + (px - *start_px);
                    if let Some(grid) = self.tree_grids.get_mut(grid_id) {
                        grid.resize_column(*col_index, next_w);
                    }
                    self.invalidate_ui_state();
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::TreeRowDrag {
                    grid_id,
                    src_node_id,
                    start_py,
                    active,
                } => {
                    if (py - *start_py).abs() > 5.0 {
                        *active = true;
                    }
                    if *active
                        && self
                            .tree_grids
                            .get(grid_id.as_str())
                            .is_some_and(|g| g.drop_on_row)
                    {
                        let row_target = self.row_drop_target(grid_id, *src_node_id, [px, py]);
                        if let Some(grid) = self.tree_grids.get_mut(grid_id.as_str()) {
                            grid.active_drop_target = row_target;
                        }
                        self.invalidate_ui_state();
                    } else if *active {
                        let grid_rect = self
                            .pointer_entries()
                            .iter()
                            .find(|(i, _)| {
                                let gk = i
                                    .on_click
                                    .as_deref()
                                    .and_then(|c| c.strip_prefix("ui.treegrid.hit:"))
                                    .unwrap_or(&i.id);
                                gk == grid_id.as_str()
                                    && matches!(
                                        i.tag.to_ascii_lowercase().as_str(),
                                        "virtualtreedatagrid" | "treedatagrid"
                                    )
                            })
                            .map(|(i, _)| i.rect);
                        if let Some(rect) = grid_rect {
                            let scroll_y = *self.scroll_offsets.get(grid_id).unwrap_or(&0.0);
                            if let Some(grid) = self.tree_grids.get_mut(grid_id) {
                                let target = grid.compute_drop_target(rect, scroll_y, py);
                                grid.active_drop_target =
                                    target.filter(|(dst, _)| *dst != *src_node_id);
                            }
                            self.invalidate_ui_state();
                        }
                    }
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::NodeGraph {
                    graph_id,
                    rect,
                    last_px,
                    last_py,
                    moved,
                    ..
                } => {
                    let dx = px - *last_px;
                    let dy = py - *last_py;
                    if dx.abs() > 0.05 || dy.abs() > 0.05 {
                        *last_px = px;
                        *last_py = py;
                        *moved = true;
                        let mut evs = Vec::new();
                        if let Some(g) = self.node_graphs.get_mut(graph_id) {
                            evs = g.pointer_move(*rect, px, py, dx, dy);
                        }
                        for e in evs {
                            self.push_widget_event(e);
                        }
                        self.invalidate_ui_state();
                    }
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::Timeline {
                    timeline_id,
                    rect,
                    last_px,
                    ..
                } => {
                    let dx = px - *last_px;
                    if dx.abs() > 0.05 {
                        *last_px = px;
                        let mut evs = Vec::new();
                        if let Some(tl) = self.timelines.get_mut(timeline_id) {
                            evs = tl.pointer_move(*rect, px, dx);
                        }
                        for e in evs {
                            self.push_widget_event(e);
                        }
                        self.invalidate_ui_state();
                    }
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::CurveEditor {
                    curve_id,
                    rect,
                    last_px,
                    last_py,
                } => {
                    let dx = px - *last_px;
                    let dy = py - *last_py;
                    if dx.abs() > 0.05 || dy.abs() > 0.05 {
                        *last_px = px;
                        *last_py = py;
                        let evs = self
                            .curve_editors
                            .get_mut(curve_id)
                            .map(|c| c.pointer_move(*rect, px, py, dx, dy))
                            .unwrap_or_default();
                        for e in evs {
                            self.push_widget_event(e);
                        }
                        self.invalidate_ui_state();
                    }
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::ColorRamp { ramp_id, rect } => {
                    let evs = self
                        .color_ramps
                        .get_mut(ramp_id)
                        .map(|r| r.pointer_move(*rect, px))
                        .unwrap_or_default();
                    for e in evs {
                        self.push_widget_event(e);
                    }
                    self.invalidate_ui_state();
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
                ActivePointerCapture::TabDrag { .. } => {
                    self.pointer_capture = Some(cap);
                    return active_ret;
                }
            }
        }

        // Initial press inside open ContextMenu or ComboBox overlay
        if let Some(ref menu) = self.open_context_menu {
            if menu.levels.iter().any(|lvl| {
                let r = lvl.rect;
                px >= r[0] && py >= r[1] && px <= r[0] + r[2] && py <= r[1] + r[3]
            }) {
                self.active_id = Some("__context_menu__".into());
                return Some("__context_menu__".into());
            }
        }
        if let Some(ref combo) = self.open_combo_box {
            let pr = combo.popover_rect;
            if px >= pr[0] && py >= pr[1] && px <= pr[0] + pr[2] && py <= pr[1] + pr[3] {
                self.active_id = Some(combo.node_id.clone());
                return Some(combo.node_id.clone());
            }
        }

        // Initial press inside floating ColorPicker popover
        if let Some(mut pop) = self.open_color_picker.clone() {
            pop.compute_rects_scaled(
                self.env.viewport_w,
                self.env.viewport_h,
                normalize_dpi_scale(self.dpi_scale),
            );
            let sv = pop.sv_rect;
            let hr = pop.hue_rect;
            let ar = pop.alpha_rect;
            let hdrr = pop.hdr_rect;
            if px >= sv[0] && py >= sv[1] && px <= sv[0] + sv[2] && py <= sv[1] + sv[3] {
                self.active_id = Some(pop.picker_id.clone());
                self.pointer_capture = Some(ActivePointerCapture::ColorPickerPad {
                    picker_id: pop.picker_id.clone(),
                    vm_key: pop.vm_key.clone(),
                    pad_rect: sv,
                });
                self.update_open_color_picker_point(px, py, false);
                return Some(pop.picker_id);
            } else if px >= hr[0] && py >= hr[1] && px <= hr[0] + hr[2] && py <= hr[1] + hr[3] {
                self.active_id = Some(pop.picker_id.clone());
                self.pointer_capture = Some(ActivePointerCapture::ColorPickerHue {
                    picker_id: pop.picker_id.clone(),
                    vm_key: pop.vm_key.clone(),
                    bar_rect: hr,
                });
                self.update_open_color_picker_point(px, py, false);
                return Some(pop.picker_id);
            } else if px >= ar[0] && py >= ar[1] && px <= ar[0] + ar[2] && py <= ar[1] + ar[3] {
                self.active_id = Some(pop.picker_id.clone());
                self.pointer_capture = Some(ActivePointerCapture::ColorPickerAlpha {
                    picker_id: pop.picker_id.clone(),
                    vm_key: pop.vm_key.clone(),
                    bar_rect: ar,
                });
                self.update_open_color_picker_point(px, py, false);
                return Some(pop.picker_id);
            } else if pop.hdr
                && hdrr[2] > 0.0
                && px >= hdrr[0]
                && py >= hdrr[1]
                && px <= hdrr[0] + hdrr[2]
                && py <= hdrr[1] + hdrr[3]
            {
                self.active_id = Some(pop.picker_id.clone());
                self.pointer_capture = Some(ActivePointerCapture::ColorPickerHdr {
                    picker_id: pop.picker_id.clone(),
                    vm_key: pop.vm_key.clone(),
                    bar_rect: hdrr,
                });
                self.update_open_color_picker_point(px, py, false);
                return Some(pop.picker_id);
            }
        }

        // Initial press on a proportional ScrollBar track or thumb!
        if let Some(sb) = self
            .scrollbar_hits
            .iter()
            .rev()
            .find(|s| s.contains_point(px, py))
            .cloned()
        {
            self.active_id = Some(sb.node_id.clone());
            let in_thumb = sb.contains_thumb(px, py);
            let cur_scroll = if sb.vertical {
                *self.scroll_offsets.get(&sb.node_id).unwrap_or(&0.0)
            } else {
                *self.scroll_offsets_x.get(&sb.node_id).unwrap_or(&0.0)
            };
            let click_pos = if sb.vertical { py } else { px };
            if in_thumb {
                self.pointer_capture = Some(ActivePointerCapture::ScrollBarThumb {
                    node_id: sb.node_id.clone(),
                    vertical: sb.vertical,
                    start_mouse: click_pos,
                    start_scroll: cur_scroll,
                    max_scroll: sb.max_scroll,
                    track_rect: sb.track_rect,
                    thumb_rect: sb.thumb_rect,
                });
            } else {
                let (track_start, track_len, thumb_len) = if sb.vertical {
                    (sb.track_rect[1], sb.track_rect[3], sb.thumb_rect[3])
                } else {
                    (sb.track_rect[0], sb.track_rect[2], sb.thumb_rect[2])
                };
                let travel = (track_len - thumb_len).max(1.0);
                let ratio = ((click_pos - track_start - thumb_len * 0.5) / travel).clamp(0.0, 1.0);
                let next_scroll = (ratio * sb.max_scroll).clamp(0.0, sb.max_scroll);
                if sb.vertical {
                    self.scroll_offsets.insert(sb.node_id.clone(), next_scroll);
                    if let Some(ed) = self.text_editors.get_mut(&sb.node_id) {
                        ed.scroll_y = next_scroll;
                    }
                    if let Some(ce) = self.code_editors.get_mut(&sb.node_id) {
                        ce.editor.scroll_y = next_scroll;
                    }
                } else {
                    self.scroll_offsets_x
                        .insert(sb.node_id.clone(), next_scroll);
                }
                self.pointer_capture = Some(ActivePointerCapture::ScrollBarThumb {
                    node_id: sb.node_id.clone(),
                    vertical: sb.vertical,
                    start_mouse: click_pos,
                    start_scroll: next_scroll,
                    max_scroll: sb.max_scroll,
                    track_rect: sb.track_rect,
                    thumb_rect: sb.thumb_rect,
                });
                self.invalidate_ui_state();
            }
            return Some(sb.node_id);
        }

        let hit_match = self
            .pointer_target([px, py])
            .map(|(_, info, style, local)| {
                let pad = resolve_padding_px(style, info.rect[2], info.rect[3]);
                let left_in =
                    self.editor_left_inset_for_node(&info.id, &info.tag, style, info.rect);
                let node_rtl = self
                    .persistent_layout
                    .node_ids
                    .get(info.id.as_str())
                    .and_then(|&nid| self.persistent_layout.taffy.get_node_context(nid))
                    .map(|c| c.style.rtl)
                    .unwrap_or(self.force_rtl);
                (
                    info.id.clone(),
                    info.tag.clone(),
                    info.on_click.clone(),
                    local,
                    info.rect,
                    [left_in, pad[0]],
                    (
                        style.font_size,
                        style.line_height,
                        style.font_family,
                        style.font_weight,
                        style.letter_spacing,
                        node_rtl,
                    ),
                )
            });
        if let Some((id, tag, cmd_opt, local, rect, pad_lt, font)) = hit_match {
            let tag_low = tag.to_ascii_lowercase();
            let same_node = self.last_click_node.as_deref() == Some(id.as_str());
            let near_pos = (px - self.last_click_pos[0]).hypot(py - self.last_click_pos[1]) <= 6.0;
            let fast = (self.time_s - self.last_click_time_s).abs() <= 0.45;
            let streak = if same_node && near_pos && fast {
                self.click_streak.saturating_add(1).min(3)
            } else {
                1
            };
            self.last_click_time_s = self.time_s;
            self.last_click_pos = [px, py];
            self.last_click_node = Some(id.clone());
            self.click_streak = streak;

            self.active_id = Some(id.clone());
            if matches!(tag_low.as_str(), "textinput" | "input" | "searchbox")
                && (self.focused_id.as_deref() != Some(&id) || !self.text_editors.contains_key(&id))
            {
                let key = self.focused_vm_key(&id).unwrap_or_default();
                let value = self
                    .view_model
                    .strings
                    .get(&key)
                    .cloned()
                    .unwrap_or_default();
                let mut ed = RichTextEditor::with_text(id.clone(), false, &value);
                ed.font_size = font.0;
                ed.line_height = font.1;
                ed.set_base_rtl(font.5);
                ed.shape_for_input(&self.atlas.engine, &value, font.0, font.2, font.3, font.4);
                if let Some(prev) = &self.focused_id {
                    if self.text_editors.get(prev).is_some_and(|ed| !ed.multiline) {
                        self.text_editors.remove(prev);
                    }
                }
                self.text_editors.insert(id.clone(), ed);
            }
            if self.text_editors.contains_key(&id) {
                let was_focused = self.focused_id.as_deref() == Some(id.as_str());
                let sel_all = !was_focused
                    && (tag_low == "textinput" || tag_low == "searchbox")
                    && self
                        .template
                        .as_ref()
                        .and_then(|t| find_template_attr(t, &id, "select-on-focus"))
                        .is_some_and(|v| v == "true" || v == "1");
                self.focused_id = Some(id.clone());
                self.focus_ring_visible = matches!(
                    tag_low.as_str(),
                    "textinput" | "searchbox" | "richtexteditor"
                );
                self.editor_drag_id = Some(id.clone());
                if let Some(ed) = self.text_editors.get_mut(&id) {
                    ed.set_base_rtl(font.5);
                    let (fs, lh) = (ed.font_size, ed.line_height);
                    let lx = (local[0] - pad_lt[0]).max(0.0);
                    let ly = (local[1] - pad_lt[1]).max(0.0);
                    ed.pointer_down(lx, ly, self.input_shift_held, fs, lh);
                    self.editor_press = Some(([px, py], ed.anchor_utf8()));
                    if sel_all && !self.input_shift_held {
                        ed.select_all();
                    } else if streak >= 3 {
                        ed.triple_click_select_line(lx, ly, fs, lh);
                    } else if streak == 2 {
                        ed.double_click_select_word(lx, ly, fs, lh);
                    }
                }
                self.refresh_focused_editor_ime_area();
                self.sync_os_ime_window_state();
            } else if self.code_editors.contains_key(&id) {
                self.focused_id = Some(id.clone());
                self.focus_ring_visible = true;
                self.editor_drag_id = Some(id.clone());
                let extend = self.input_shift_held;
                let mut toggled_fold = false;
                if let Some(ce) = self.code_editors.get_mut(&id) {
                    let gw = ce.gutter_width(rect[2]);
                    let fs = ce.editor.font_size;
                    let lh_mult = ce.editor.line_height;
                    let lh_px = (fs * lh_mult).max(12.0);
                    if local[0] <= gw {
                        let vis = ce.visible_line_indices();
                        let vis_row = ((local[1] - 4.0 + ce.editor.scroll_y) / lh_px)
                            .floor()
                            .max(0.0) as usize;
                        if let Some(&line_idx) = vis.get(vis_row) {
                            toggled_fold = ce.toggle_fold(line_idx);
                        }
                    } else {
                        let lx = (local[0] - gw - 6.0).max(0.0);
                        let ly = (local[1] - 4.0).max(0.0);
                        if streak >= 3 {
                            ce.editor.triple_click_select_line(lx, ly, fs, lh_mult);
                        } else if streak == 2 {
                            ce.editor.double_click_select_word(lx, ly, fs, lh_mult);
                        } else {
                            ce.editor.pointer_down(lx, ly, extend, fs, lh_mult);
                        }
                    }
                }
                if toggled_fold {
                    self.invalidate_ui_state();
                }
                self.refresh_focused_editor_ime_area();
                self.sync_os_ime_window_state();
            }
            if tag_low == "dragnumber"
                && self.pointer_button == 1
                && !self
                    .drag_number_edit
                    .as_ref()
                    .is_some_and(|e| e.node_id == id)
            {
                if let Some((vm_key, min_v, max_v, step, prec)) =
                    self.template.as_ref().and_then(|tpl| {
                        let min_s = find_template_attr(tpl, &id, "min");
                        let max_s = find_template_attr(tpl, &id, "max");
                        let step_s = find_template_attr(tpl, &id, "step");
                        let prec_s = find_template_attr(tpl, &id, "precision");
                        let vm = cmd_opt
                            .as_deref()
                            .and_then(|c| c.strip_prefix("ui.dragnumber.edit:"))
                            .and_then(|r| r.split_once(':').map(|(_, k)| k.to_string()))
                            .or_else(|| find_template_attr(tpl, &id, "bind"))
                            .unwrap_or_else(|| format!("Vm.Num_{id}"));
                        let min_v = min_s
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(-100_000.0);
                        let max_v = max_s
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(100_000.0);
                        let step = step_s
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.05)
                            .max(1e-5);
                        let prec =
                            infer_precision(step, prec_s.and_then(|s| s.parse::<usize>().ok()));
                        Some((vm, min_v, max_v, step, prec))
                    })
                {
                    let cur = self.view_model.eval_float(&vm_key).unwrap_or(0.0);
                    self.pointer_capture = Some(ActivePointerCapture::DragNumber {
                        node_id: id.clone(),
                        vm_key,
                        start_px: px,
                        start_py: py,
                        last_px: px,
                        current_val: cur,
                        initial_val: cur,
                        min_v,
                        max_v,
                        step,
                        precision: prec,
                        moved_beyond_3px: false,
                    });
                }
            } else if tag_low == "slider" {
                if let Some(ref cmd) = cmd_opt {
                    if let Some(rest) = cmd.strip_prefix("ui.slider.set:") {
                        let parts: Vec<&str> = rest.split(':').collect();
                        if parts.len() >= 3 {
                            let vm_key = parts[0].to_string();
                            let min_v = parts[1].parse::<f32>().unwrap_or(0.0);
                            let max_v = parts[2].parse::<f32>().unwrap_or(1.0);
                            let cur = min_v
                                + (max_v - min_v) * (local[0] / rect[2].max(1.0)).clamp(0.0, 1.0);
                            self.apply_builtin_widget_action(cmd, local[0], rect[2].max(1.0));
                            self.pointer_capture = Some(ActivePointerCapture::Slider {
                                node_id: id.clone(),
                                vm_key,
                                rect,
                                min_v,
                                max_v,
                                step: 0.01,
                                last_val: cur,
                            });
                        }
                    }
                }
            } else if tag_low == "splitter" {
                if streak >= 2 {
                    let def_ratio = self
                        .template
                        .as_ref()
                        .and_then(|t| {
                            find_template_attr(t, &id, "default-ratio")
                                .or_else(|| find_template_attr(t, &id, "default-size"))
                        })
                        .unwrap_or_else(|| "0.5".to_string());
                    self.push_widget_event(format!("ui.splitter.reset:{id}:{def_ratio}"));
                    self.invalidate_ui_state();
                } else {
                    self.pointer_capture = Some(ActivePointerCapture::Splitter {
                        node_id: id.clone(),
                        last_px: px,
                        last_py: py,
                        start_px: px,
                        start_py: py,
                    });
                }
            } else if tag_low == "treecoldivider" {
                if let Some(rest) = cmd_opt
                    .as_deref()
                    .and_then(|c| c.strip_prefix("ui.treegrid.colresize:"))
                {
                    if let Some((grid_id, col_s)) = rest.split_once(':') {
                        if let Ok(col_index) = col_s.parse::<usize>() {
                            let grid_w = self
                                .pointer_entries()
                                .iter()
                                .find(|(i, _)| {
                                    let gk = i
                                        .on_click
                                        .as_deref()
                                        .and_then(|c| c.strip_prefix("ui.treegrid.hit:"))
                                        .unwrap_or(&i.id);
                                    gk == grid_id
                                        && matches!(
                                            i.tag.to_ascii_lowercase().as_str(),
                                            "virtualtreedatagrid" | "treedatagrid"
                                        )
                                })
                                .map(|(i, _)| i.rect[2])
                                .unwrap_or(320.0);
                            let start_width = self
                                .tree_grids
                                .get(grid_id)
                                .and_then(|g| {
                                    g.resolve_column_widths(grid_w)
                                        .get(col_index)
                                        .map(|&(_, w)| w)
                                })
                                .unwrap_or(100.0);
                            self.pointer_capture = Some(ActivePointerCapture::TreeColumnResize {
                                grid_id: grid_id.to_string(),
                                col_index,
                                start_px: px,
                                start_width,
                            });
                        }
                    }
                }
            } else if tag_low == "treerow" && self.pointer_button == 1 {
                if let Some(rest) = cmd_opt
                    .as_deref()
                    .and_then(|c| c.strip_prefix("ui.treegrid.select:"))
                {
                    let parts: Vec<&str> = rest.splitn(3, ':').collect();
                    if parts.len() >= 2 {
                        let grid_id = parts[0].to_string();
                        if let Ok(nid) = parts[1].parse::<u32>() {
                            if streak >= 2 {
                                self.push_widget_event(format!(
                                    "ui.tree.rename_start:{grid_id}:{nid}"
                                ));
                            } else {
                                self.pointer_capture = Some(ActivePointerCapture::TreeRowDrag {
                                    grid_id,
                                    src_node_id: nid,
                                    start_py: py,
                                    active: false,
                                });
                            }
                        }
                    }
                }
            } else if tag_low == "nodegraphcanvas" {
                let gkey = cmd_opt
                    .as_deref()
                    .and_then(|c| c.strip_prefix("ui.graph.hit:"))
                    .unwrap_or(&id)
                    .to_string();
                let alt_or_mid = self.input_alt_held || self.pointer_button == 2;
                let right_click = self.pointer_button == 3;
                let mut evs = Vec::new();
                if let Some(g) = self.node_graphs.get_mut(&gkey) {
                    evs = g.pointer_down_ex(
                        rect,
                        px,
                        py,
                        alt_or_mid,
                        right_click,
                        self.input_shift_held,
                    );
                }
                for e in evs {
                    self.push_widget_event(e);
                }
                self.pointer_capture = Some(ActivePointerCapture::NodeGraph {
                    graph_id: gkey,
                    rect,
                    last_px: px,
                    last_py: py,
                    start_px: px,
                    start_py: py,
                    moved: false,
                });
                self.invalidate_ui_state();
            } else if tag_low == "timelinecanvas" {
                let tkey = cmd_opt
                    .as_deref()
                    .and_then(|c| c.strip_prefix("ui.timeline.hit:"))
                    .unwrap_or(&id)
                    .to_string();
                let mut evs = Vec::new();
                if let Some(tl) = self.timelines.get_mut(&tkey) {
                    evs = tl.pointer_down_ex(rect, px, py, self.input_shift_held);
                }
                for e in evs {
                    self.push_widget_event(e);
                }
                self.pointer_capture = Some(ActivePointerCapture::Timeline {
                    timeline_id: tkey,
                    rect,
                    last_px: px,
                    last_py: py,
                    start_px: px,
                    start_py: py,
                });
                self.invalidate_ui_state();
            } else if tag_low == "curveeditor" {
                let ckey = cmd_opt
                    .as_deref()
                    .and_then(|c| c.strip_prefix("ui.curve.hit:"))
                    .unwrap_or(&id)
                    .to_string();
                let alt_or_mid = self.input_alt_held || self.pointer_button == 2;
                let shift = self.input_shift_held;
                let evs = self
                    .curve_editors
                    .get_mut(&ckey)
                    .map(|c| c.pointer_down(rect, px, py, alt_or_mid, shift))
                    .unwrap_or_default();
                for e in evs {
                    self.push_widget_event(e);
                }
                self.pointer_capture = Some(ActivePointerCapture::CurveEditor {
                    curve_id: ckey,
                    rect,
                    last_px: px,
                    last_py: py,
                });
                self.invalidate_ui_state();
            } else if tag_low == "colorramp" {
                let rkey = cmd_opt
                    .as_deref()
                    .and_then(|c| c.strip_prefix("ui.ramp.hit:"))
                    .unwrap_or(&id)
                    .to_string();
                let rmb = self.pointer_button == 3;
                let evs = self
                    .color_ramps
                    .get_mut(&rkey)
                    .map(|r| r.pointer_down(rect, px, py, rmb))
                    .unwrap_or_default();
                for e in evs {
                    self.push_widget_event(e);
                }
                self.pointer_capture = Some(ActivePointerCapture::ColorRamp {
                    ramp_id: rkey,
                    rect,
                });
                self.invalidate_ui_state();
            } else if tag_low == "tabbar" && self.pointer_button == 1 {
                let tabs = self.resolve_tab_bar_node(&id);
                if tabs.len() > 1 {
                    let closable = self
                        .template
                        .as_ref()
                        .and_then(|t| find_template_attr(t, &id, "closable"))
                        .is_some_and(|v| v == "true");
                    let spans = Self::compute_tab_bar_spans(rect[2], &tabs, closable);
                    let tab_rects: Vec<[f32; 4]> = spans
                        .iter()
                        .map(|(ox, tw)| [rect[0] + *ox, rect[1], *tw, rect[3]])
                        .collect();
                    let rel_x = px - rect[0];
                    let from_idx = spans
                        .iter()
                        .position(|(ox, tw)| rel_x >= *ox && rel_x <= *ox + *tw)
                        .unwrap_or(0);
                    self.pointer_capture = Some(ActivePointerCapture::TabDrag {
                        tabbar_id: id.clone(),
                        from_index: from_idx,
                        start_px: px,
                        rect,
                        tab_rects,
                    });
                }
            }
            return Some(id);
        }
        self.active_id = None;
        self.editor_drag_id = None;
        None
    }

    /// Begins click-or-shift-click selection at `(px, py)` inside a `<RichTextEditor>` or `<TextInput>`.
    pub fn editor_pointer_down(
        &mut self,
        px: f32,
        py: f32,
        extend_selection: bool,
    ) -> Option<String> {
        let [px, py] = self.presented_point(px, py)?;
        let mut target: Option<(String, [f32; 2], [f32; 2])> = None;
        for (info, style) in self.pointer_entries().iter().rev() {
            if !self.text_editors.contains_key(&info.id)
                || style.input_sample(info.clip_rect, px, py).is_none()
            {
                continue;
            }
            let xf = Mat4 {
                cols: info.world_transform,
            };
            let local = screen_to_node_local(&xf, info.rect[0], info.rect[1], px, py);
            if local[0] >= 0.0
                && local[1] >= 0.0
                && local[0] <= info.rect[2]
                && local[1] <= info.rect[3]
            {
                let pad_px = resolve_padding_px(style, info.rect[2], info.rect[3]);
                let left_in =
                    self.editor_left_inset_for_node(&info.id, &info.tag, style, info.rect);
                target = Some((info.id.clone(), local, [left_in, pad_px[0]]));
                break;
            }
        }
        let (id, local, pad_lt) = target?;
        self.focused_id = Some(id.clone());
        self.focus_ring_visible = true;
        self.editor_drag_id = Some(id.clone());
        if let Some(ed) = self.text_editors.get_mut(&id) {
            let fs = ed.font_size;
            let lh = ed.line_height;
            ed.pointer_down(
                (local[0] - pad_lt[0]).max(0.0),
                (local[1] - pad_lt[1]).max(0.0),
                extend_selection,
                fs,
                lh,
            );
        }
        self.refresh_focused_editor_ime_area();
        self.sync_os_ime_window_state();
        self.invalidate_ui_state();
        Some(id)
    }

    /// Extends contiguous mouse-drag selection inside the active `<RichTextEditor>` / `<TextInput>`.
    pub fn editor_pointer_drag(&mut self, px: f32, py: f32) -> bool {
        let Some([px, py]) = self.presented_point(px, py) else {
            return false;
        };
        let Some(id) = self.editor_drag_id.clone() else {
            return false;
        };
        let Some((rect, world_cols, pad_lt)) = self
            .pointer_entries()
            .iter()
            .find(|(i, _)| i.id == id)
            .map(|(i, s)| {
                let p = resolve_padding_px(s, i.rect[2], i.rect[3]);
                let left_in = self.editor_left_inset_for_node(&i.id, &i.tag, s, i.rect);
                (i.rect, i.world_transform, [left_in, p[0]])
            })
        else {
            return false;
        };
        let xf = Mat4 { cols: world_cols };
        let local = screen_to_node_local(&xf, rect[0], rect[1], px, py);
        if let Some(ed) = self.text_editors.get_mut(&id) {
            if let Some(([x, y], anchor)) = self.editor_press {
                if (px - x).hypot(py - y) < 2.0 {
                    return true;
                }
                self.editor_press = None;
                self.click_streak = 0;
                ed.set_selection(anchor, anchor);
            }
            ed.pointer_drag(local[0] - pad_lt[0], local[1] - pad_lt[1]);
        } else if let Some(ce) = self.code_editors.get_mut(&id) {
            let gw = ce.gutter_width(rect[2]);
            ce.editor
                .pointer_drag((local[0] - gw - 6.0).max(0.0), (local[1] - 4.0).max(0.0));
        } else {
            return false;
        }
        self.refresh_focused_editor_ime_area();
        self.sync_os_ime_window_state();
        self.invalidate_ui_state();
        true
    }

    /// Focuses or blurs a UI widget by id and immediately synchronizes OS IME text-input state.
    pub fn focus_widget(&mut self, node_id: Option<&str>) {
        if self.world_bindings.active()
            && self.packet_generation != 0
            && self.last_built_epoch == self.ui_state_epoch
            && node_id.is_some_and(|id| !self.last_packet.nodes.iter().any(|n| n.id == id))
        {
            return;
        }
        self.focused_id = node_id.map(str::to_string);
        self.focus_ring_visible = node_id.is_some();
        self.refresh_focused_editor_ime_area();
        self.sync_os_ime_window_state();
        self.invalidate_ui_state();
    }

    pub(super) fn focused_vm_key(&self, fid: &str) -> Option<String> {
        self.pointer_entries()
            .iter()
            .find(|(i, _)| i.id == fid)
            .and_then(|(i, _)| i.on_click.as_deref())
            .and_then(|c| c.strip_prefix("ui.input.focus:"))
            .and_then(|rest| rest.split_once(':').map(|(_, k)| k.to_string()))
            .or_else(|| {
                self.template
                    .as_ref()
                    .and_then(|t| find_template_attr(t, fid, "bind"))
            })
            .or_else(|| Some(format!("Vm.Input_{fid}")))
    }

    pub(super) fn refresh_focused_editor_ime_area(&mut self) -> Option<TextInputAreaRect> {
        let fid = self.focused_id.clone()?;
        let (rect, world_cols, pad) = self
            .pointer_entries()
            .iter()
            .find(|(i, _)| i.id == fid)
            .map(|(i, s)| {
                let mut pad = resolve_padding_px(s, i.rect[2], i.rect[3]);
                pad[3] = self.editor_left_inset_for_node(&i.id, &i.tag, s, i.rect);
                (i.rect, i.world_transform, pad)
            })
            .unwrap_or(([0.0, 0.0, 260.0, 32.0], Mat4::IDENTITY.cols, [4.0; 4]));
        let ed = self.text_editors.get(&fid)?;
        let content_rect = [
            rect[0] + pad[3],
            rect[1] + pad[0],
            (rect[2] - pad[1] - pad[3]).max(16.0),
            (rect[3] - pad[0] - pad[2]).max(12.0),
        ];
        let vis = ed.compute_visual_layout(content_rect, ed.font_size, ed.line_height);
        let xf = Mat4 { cols: world_cols };
        let sb = transform_rect_bounds(
            &xf,
            [
                vis.ime_input_area.x,
                vis.ime_input_area.y,
                vis.ime_input_area.w,
                vis.ime_input_area.h,
            ],
        );
        let area = TextInputAreaRect::new(sb[0], sb[1], sb[2], sb[3]);
        self.active_ime_area = Some((area, vis.ime_cursor_offset_dp));
        Some(area)
    }

    /// Updates live OS CJK IME pre-edit composition (`SDL_EVENT_TEXT_EDITING`) on the focused editor,
    /// pushes the updated candidate box `TextInputAreaRect` to `DisplayWindowHostService`, and returns it!
    pub fn handle_ime_composition(
        &mut self,
        comp: ImeCompositionEvent,
    ) -> Option<TextInputAreaRect> {
        self.ime_composition = comp.preedit_text.clone();
        self.ime_event = if comp.is_empty() {
            None
        } else {
            Some(comp.clone())
        };
        let fid = self.focused_id.clone()?;
        if let Some(ed) = self.text_editors.get_mut(&fid) {
            ed.set_ime_composition(comp);
        } else {
            return None;
        }
        let area = self.refresh_focused_editor_ime_area();
        self.sync_os_ime_window_state();
        self.invalidate_ui_state();
        area
    }

    /// Commits finalized CJK IME text (`SDL_EVENT_TEXT_INPUT`) into the focused `<TextInput>` / `<RichTextEditor>`,
    /// clearing pre-edit composition, syncing ViewModel, and updating the OS candidate window caret rect!
    pub fn commit_ime_text(&mut self, committed: &str) -> Option<(String, String)> {
        self.ime_composition.clear();
        self.ime_event = None;
        let fid = self.focused_id.clone()?;
        let vm_key = self.focused_vm_key(&fid)?;
        let ed = self.text_editors.entry(fid.clone()).or_insert_with(|| {
            let cur = self
                .view_model
                .strings
                .get(&vm_key)
                .cloned()
                .unwrap_or_default();
            RichTextEditor::with_text(fid.clone(), false, &cur)
        });
        ed.commit_ime_text(committed);
        let updated = ed.text().to_string();
        self.view_model.set_string(vm_key.clone(), updated.clone());
        self.refresh_focused_editor_ime_area();
        self.sync_os_ime_window_state();
        self.invalidate_ui_state();
        Some((vm_key, updated))
    }

    /// Routes keyboard navigation, selection, clipboard (`Ctrl+A/C/X/V`), and coalesced Undo/Redo (`Ctrl+Z/Y`)
    /// to the focused `<RichTextEditor>` / `<TextInput>`.
    pub fn handle_editor_key_combo(&mut self, combo: &str) -> bool {
        let Some(fid) = self.focused_id.clone() else {
            return false;
        };
        let Some(vm_key) = self.focused_vm_key(&fid) else {
            return false;
        };
        let cb = self.clipboard.clone();
        let Some(ed) = self.text_editors.get_mut(&fid) else {
            return false;
        };
        let handled = ed.handle_key_combo(combo, cb.as_ref());
        if handled {
            let updated = ed.text().to_string();
            self.view_model.set_string(vm_key, updated);
            self.refresh_focused_editor_ime_area();
            self.sync_os_ime_window_state();
            self.invalidate_ui_state();
        }
        handled
    }

    /// Routes mouse-wheel scrolling and canvas zooming (`NodeGraphCanvas` / `TimelineCanvas` / `TreeDataGrid` / `CurveEditor` / `CodeEditor`) under `(px, py)`.
    pub fn handle_wheel(&mut self, px: f32, py: f32, wheel_y: f32) -> bool {
        self.sync_vm_input_channels();
        let Some([px, py]) = self.presented_point(px, py) else {
            return false;
        };
        if wheel_y.abs() <= 1e-4 {
            return false;
        }
        if let Some(menu) = &mut self.open_context_menu {
            let scale = menu.dpi_scale;
            if let Some(index) = menu.levels.iter().rposition(|level| {
                let [x, y, w, h] = level.rect;
                px >= x && py >= y && px <= x + w && py <= y + h
            }) {
                if wheel_y.is_finite() && menu.levels[index].scroll_by(-wheel_y * 28.0, scale) {
                    menu.levels.truncate(index + 1);
                    menu.levels[index].hovered_index = None;
                    self.wait_for_menu_motion = Some([px, py]);
                    self.invalidate_ui_state();
                }
                // Consume the event at both limits; the scene below must not zoom.
                return true;
            }
        }
        if let Some(ref mut combo) = self.open_combo_box {
            let pr = combo.popover_rect;
            if px >= pr[0] && py >= pr[1] && px <= pr[0] + pr[2] && py <= pr[1] + pr[3] {
                let total_h = combo.filtered_options().len() as f32 * combo.row_height;
                let max_scroll = (total_h - combo.list_rect[3]).max(0.0);
                combo.scroll_y = (combo.scroll_y - wheel_y * 28.0).clamp(0.0, max_scroll);
                self.invalidate_ui_state();
                return true;
            }
        }
        let mut target: Option<(String, String, [f32; 4], Option<String>)> = None;
        for (info, style) in self.pointer_entries().iter().rev() {
            let tag_low = info.tag.to_ascii_lowercase();
            let scrollable = matches!(
                tag_low.as_str(),
                "virtuallist"
                    | "virtualtreedatagrid"
                    | "treedatagrid"
                    | "richtexteditor"
                    | "codeeditor"
                    | "curveeditor"
                    | "nodegraphcanvas"
                    | "timelinecanvas"
            ) || style.overflow == UiOverflow::Scroll;
            if !scrollable {
                continue;
            }
            let Some([px, py]) = style.input_sample(info.clip_rect, px, py) else {
                continue;
            };
            if px >= info.rect[0]
                && py >= info.rect[1]
                && px <= info.rect[0] + info.rect[2]
                && py <= info.rect[1] + info.rect[3]
            {
                target = Some((info.id.clone(), tag_low, info.rect, info.on_click.clone()));
                break;
            }
        }
        let Some((nid, tag_low, rect, on_click)) = target else {
            return false;
        };
        if tag_low == "nodegraphcanvas" {
            let gkey = on_click
                .as_deref()
                .and_then(|c| c.strip_prefix("ui.graph.hit:"))
                .unwrap_or(&nid);
            if let Some(g) = self.node_graphs.get_mut(gkey) {
                let evt = g.wheel_zoom(rect, px, py, wheel_y);
                self.push_widget_event(evt);
                self.invalidate_ui_state();
                return true;
            }
        } else if tag_low == "timelinecanvas" {
            let tkey = on_click
                .as_deref()
                .and_then(|c| c.strip_prefix("ui.timeline.hit:"))
                .unwrap_or(&nid);
            if let Some(tl) = self.timelines.get_mut(tkey) {
                let evt = tl.wheel_zoom(wheel_y);
                self.push_widget_event(evt);
                self.invalidate_ui_state();
                return true;
            }
        } else if tag_low == "curveeditor" {
            let ckey = on_click
                .as_deref()
                .and_then(|c| c.strip_prefix("ui.curve.hit:"))
                .unwrap_or(&nid);
            let zoom_x = !self.input_alt_held;
            let zoom_y = !self.input_shift_held;
            if let Some(c) = self.curve_editors.get_mut(ckey) {
                let evt = c.wheel_zoom_xy(rect, px, py, wheel_y, zoom_x, zoom_y);
                self.push_widget_event(evt);
                self.invalidate_ui_state();
                return true;
            }
        }
        let cur = *self.scroll_offsets.get(&nid).unwrap_or(&0.0);
        let max_scroll = self
            .scrollbar_hits
            .iter()
            .find(|s| s.node_id == nid && s.vertical)
            .map(|s| s.max_scroll);
        let next_raw = (cur - wheel_y * 36.0).max(0.0);
        let next = match max_scroll {
            Some(ms) => next_raw.min(ms),
            None => next_raw,
        };
        self.scroll_offsets.insert(nid.clone(), next);
        self.scroll_velocities.insert(nid.clone(), -wheel_y * 90.0);
        if let Some(ed) = self.text_editors.get_mut(&nid) {
            ed.scroll_y = next;
        }
        if let Some(ce) = self.code_editors.get_mut(&nid) {
            ce.editor.scroll_y = next;
        }
        self.invalidate_ui_state();
        true
    }

    /// Routes character input (`\x08` backspace, `\x1b` Esc, `\t` Tab, `__rh_key:...`, `\n` Enter)
    /// into active popovers, focused `<TextInput>`, `<SearchBox>`, `<RichTextEditor>`, `<CodeEditor>`,
    /// inline `<DragNumber>`, or `<ColorPicker>` Hex editor, with ViewModel sync & commit events.
    pub fn handle_text_input(&mut self, text: &str) -> Option<(String, String)> {
        self.sync_vm_input_channels();
        if let Some((accepted, fid_out, cmd_out)) = self.try_handle_special_text_token(text) {
            return if accepted {
                Some((fid_out, cmd_out))
            } else {
                None
            };
        }

        if let Some(ref mut combo) = self.open_combo_box {
            if combo.searchable {
                let vm_key = combo.vm_key.clone();
                if text.contains('\x1b') {
                    self.open_combo_box = None;
                    self.invalidate_ui_state();
                    return Some((vm_key, String::new()));
                }
                if text.contains('\n') || text.contains('\r') {
                    let chosen = combo
                        .filtered_options()
                        .get(combo.hovered_index.unwrap_or(0))
                        .cloned();
                    if let Some(opt) = chosen {
                        let res = self.select_combo_box_option(&opt, true).unwrap_or(opt);
                        return Some((vm_key, res));
                    }
                    return None;
                }
                for ch in text.chars() {
                    if ch == '\x08' {
                        combo.search_query.pop();
                        combo.hovered_index = Some(0);
                    } else if !ch.is_control() {
                        combo.search_query.push(ch);
                        combo.hovered_index = Some(0);
                    }
                }
                let q = combo.search_query.clone();
                self.invalidate_ui_state();
                return Some((vm_key, q));
            }
        }

        let fid = self.focused_id.clone()?;
        if self
            .drag_number_edit
            .as_ref()
            .is_some_and(|e| e.node_id == fid)
        {
            if text.contains('\x1b') {
                let vm_k = self.drag_number_edit.as_ref().map(|e| e.vm_key.clone())?;
                self.commit_drag_number_edit(true);
                self.focused_id = None;
                self.focus_ring_visible = false;
                let restored = format!("{:.3}", self.view_model.eval_float(&vm_k).unwrap_or(0.0));
                return Some((vm_k, restored));
            }
            let has_submit = text.contains('\n') || text.contains('\r');
            let vm_k = self.drag_number_edit.as_ref().map(|e| e.vm_key.clone())?;
            let cb = self.clipboard.clone();
            let ed = self
                .text_editors
                .entry(fid.clone())
                .or_insert_with(|| RichTextEditor::with_text(fid.clone(), false, ""));
            let mut buf = String::new();
            for ch in text.chars() {
                if ch == '\x08' {
                    if !buf.is_empty() {
                        ed.insert_text(&buf);
                        buf.clear();
                    }
                    ed.handle_key_combo("Backspace", cb.as_ref());
                } else if ch.is_ascii_digit()
                    || matches!(
                        ch,
                        '.' | '-' | '+' | '*' | '/' | '(' | ')' | ' ' | 'e' | 'E'
                    )
                {
                    buf.push(ch);
                }
            }
            if !buf.is_empty() {
                ed.insert_text(&buf);
            }
            let updated = ed.text().to_string();
            if has_submit {
                self.commit_drag_number_edit(false);
                self.focused_id = None;
                self.focus_ring_visible = false;
                let val_s = format!("{:.3}", self.view_model.eval_float(&vm_k).unwrap_or(0.0));
                return Some((vm_k, val_s));
            }
            self.invalidate_ui_state();
            return Some((vm_k, updated));
        }

        if let Some(picker_id) = fid.strip_prefix("__color_hex__").map(str::to_string) {
            if text.contains('\x1b') {
                self.focused_id = None;
                self.focus_ring_visible = false;
                self.text_editors.remove(&fid);
                self.invalidate_ui_state();
                return None;
            }
            let cb = self.clipboard.clone();
            let ed = self
                .text_editors
                .entry(fid.clone())
                .or_insert_with(|| RichTextEditor::with_text(fid.clone(), false, "#FFFFFF"));
            let mut submitted = false;
            let mut buf = String::new();
            for ch in text.chars() {
                if ch == '\x08' {
                    if !buf.is_empty() {
                        ed.insert_text(&buf);
                        buf.clear();
                    }
                    ed.handle_key_combo("Backspace", cb.as_ref());
                } else if ch == '\n' || ch == '\r' {
                    submitted = true;
                } else if ch == '#' || ch.is_ascii_hexdigit() {
                    buf.push(ch.to_ascii_uppercase());
                }
            }
            if !buf.is_empty() {
                ed.insert_text(&buf);
            }
            let updated = ed.text().to_string();
            let mut out: Option<(String, String)> = None;
            if let Some(pop) = self.open_color_picker.as_mut() {
                if pop.picker_id == picker_id {
                    if let Some(rgba) = parse_css_color(&updated) {
                        let (h, s, v) = rgb_to_hsv(rgba[0], rgba[1], rgba[2]);
                        pop.hue = h;
                        pop.sat = s;
                        pop.val = v;
                        pop.alpha = rgba[3];
                        let hex = pop.hex_string();
                        self.view_model.set_string(pop.vm_key.clone(), hex.clone());
                        let evt = if submitted {
                            format!("ui.color.commit:{}:{}", pop.vm_key, hex)
                        } else {
                            format!("ui.color.change:{}:{}", pop.vm_key, hex)
                        };
                        let vk = pop.vm_key.clone();
                        self.push_widget_event(evt);
                        out = Some((vk, hex));
                    }
                }
            }
            if submitted {
                self.focused_id = None;
                self.focus_ring_visible = false;
                self.text_editors.remove(&fid);
            }
            self.invalidate_ui_state();
            return out.or(Some((fid, updated)));
        }

        if self.code_editors.contains_key(&fid) {
            let cb = self.clipboard.clone();
            let source_key = self
                .template
                .as_ref()
                .and_then(|t| find_template_attr(t, &fid, "source"))
                .unwrap_or_else(|| format!("Vm.Code_{fid}"));
            let updated_opt = if let Some(ce) = self.code_editors.get_mut(&fid) {
                if ce.find_open {
                    for ch in text.chars() {
                        if ch == '\x08' {
                            ce.find_query.pop();
                        } else if ch == '\n' || ch == '\r' {
                            ce.find_next();
                        } else if !ch.is_control() {
                            ce.find_query.push(ch);
                        }
                    }
                    let _ = ce.find_next();
                    Some((format!("__find__{fid}"), ce.find_query.clone()))
                } else {
                    let mut buf = String::new();
                    for ch in text.chars() {
                        if ch == '\x08' {
                            if !buf.is_empty() {
                                ce.editor.insert_text(&buf);
                                buf.clear();
                            }
                            ce.editor.handle_key_combo("Backspace", cb.as_ref());
                        } else if ch == '\n' {
                            if !buf.is_empty() {
                                ce.editor.insert_text(&buf);
                                buf.clear();
                            }
                            ce.editor.handle_key_combo("Enter", cb.as_ref());
                        } else if !ch.is_control() {
                            buf.push(ch);
                        }
                    }
                    if !buf.is_empty() {
                        ce.editor.insert_text(&buf);
                    }
                    Some((source_key.clone(), ce.editor.text().to_string()))
                }
            } else {
                None
            };
            if let Some((k, val)) = updated_opt {
                if !k.starts_with("__find__") {
                    self.view_model.set_string(k.clone(), val.clone());
                }
                self.refresh_focused_editor_ime_area();
                self.sync_os_ime_window_state();
                self.invalidate_ui_state();
                return Some((k, val));
            }
        }

        let vm_key = self.focused_vm_key(&fid)?;
        let cur_vm = self
            .view_model
            .strings
            .get(&vm_key)
            .cloned()
            .unwrap_or_default();
        let cb = self.clipboard.clone();
        let ed = self
            .text_editors
            .entry(fid.clone())
            .or_insert_with(|| RichTextEditor::with_text(fid.clone(), false, &cur_vm));
        let multiline = ed.multiline;
        let mut submit_single_line = false;
        let mut buf = String::new();
        for ch in text.chars() {
            if ch == '\x08' {
                if !buf.is_empty() {
                    ed.insert_text(&buf);
                    buf.clear();
                }
                ed.handle_key_combo("Backspace", cb.as_ref());
            } else if ch == '\n' && multiline {
                if !buf.is_empty() {
                    ed.insert_text(&buf);
                    buf.clear();
                }
                ed.handle_key_combo("Enter", cb.as_ref());
            } else if (ch == '\n' || ch == '\r') && !multiline {
                submit_single_line = true;
            } else if !ch.is_control() {
                buf.push(ch);
            }
        }
        if !buf.is_empty() {
            ed.insert_text(&buf);
        }
        let updated = ed.text().to_string();
        self.view_model.set_string(vm_key.clone(), updated.clone());
        if submit_single_line {
            self.push_widget_event(format!("ui.input.submit:{fid}:{vm_key}:{updated}"));
            self.text_editors.remove(&fid);
            let unfocus_on_submit = self
                .template
                .as_ref()
                .and_then(|t| find_template_attr(t, &fid, "select-on-focus"))
                .is_some_and(|v| v == "true" || v == "1");
            if unfocus_on_submit {
                self.focused_id = None;
                self.focus_ring_visible = false;
            }
        }
        self.refresh_focused_editor_ime_area();
        self.sync_os_ime_window_state();
        self.invalidate_ui_state();
        Some((vm_key, updated))
    }
}
