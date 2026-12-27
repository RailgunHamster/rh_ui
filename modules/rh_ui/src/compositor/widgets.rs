use super::*;

impl UniversalUiRuntime {
    pub(super) fn is_light_text_theme(style: &UiComputedStyle) -> bool {
        let c = style.color;
        if c[3] <= 0.05 {
            return true;
        }
        (c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114) >= 0.45
    }

    pub(super) fn emit_toggle_or_checkbox_widget(
        &self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, rh] = rect;
        let is_toggle = ctx.tag.eq_ignore_ascii_case("Toggle");
        let checked = ctx.attrs.get("__toggle_checked").is_some_and(|v| v == "1");
        let dark = Self::is_light_text_theme(&ctx.style);
        let is_hot = self.hovered_id.as_deref() == Some(ctx.node_id.as_str())
            || self.active_id.as_deref() == Some(ctx.node_id.as_str());
        let eff_scale = normalize_dpi_scale(self.dpi_scale);
        let snap = |v: f32| snap_dp_to_physical_px(v, eff_scale);
        let border_w = snap_stroke_dp(1.0, eff_scale);

        if is_toggle {
            let pill_w = snap(34.0f32.min(rw.max(24.0)));
            let pill_h = snap(18.0f32.min(rh.max(14.0)));
            let pill_x = snap(rx);
            let pill_y = snap(ry + (rh - pill_h) * 0.5);
            let pill_r = pill_h * 0.5;

            let (tr_c0, tr_c1, tr_border) = if checked {
                if is_hot {
                    (
                        [0.24, 0.52, 0.99, 1.0],
                        [0.17, 0.41, 0.90, 1.0],
                        [0.10, 0.28, 0.72, 0.78],
                    )
                } else {
                    (
                        [0.18, 0.44, 0.96, 1.0],
                        [0.13, 0.34, 0.84, 1.0],
                        [0.09, 0.25, 0.68, 0.68],
                    )
                }
            } else if dark {
                (
                    if is_hot {
                        [0.17, 0.21, 0.28, 1.0]
                    } else {
                        [0.13, 0.16, 0.22, 1.0]
                    },
                    if is_hot {
                        [0.22, 0.26, 0.34, 1.0]
                    } else {
                        [0.18, 0.22, 0.29, 1.0]
                    },
                    if is_hot {
                        [1.0, 1.0, 1.0, 0.28]
                    } else {
                        [1.0, 1.0, 1.0, 0.17]
                    },
                )
            } else {
                (
                    if is_hot {
                        [0.69, 0.74, 0.82, 1.0]
                    } else {
                        [0.74, 0.79, 0.86, 1.0]
                    },
                    if is_hot {
                        [0.78, 0.82, 0.88, 1.0]
                    } else {
                        [0.83, 0.87, 0.92, 1.0]
                    },
                    if is_hot {
                        [0.06, 0.09, 0.16, 0.32]
                    } else {
                        [0.06, 0.09, 0.16, 0.22]
                    },
                )
            };

            let track_first = packet.sdf_instances.len() as u32;
            packet.sdf_instances.push(UiSdfInstance {
                rect: [pill_x, pill_y, pill_w, pill_h],
                radii: [pill_r; 4],
                color0: tr_c0,
                color1: tr_c1,
                border_color: tr_border,
                shadow_color: [0.0, 0.0, 0.0, 0.0],
                shape_params: [border_w, 0.0, 0.0, 1.0],
                shadow_grad: [std::f32::consts::FRAC_PI_2, 0.0, 0.0, 0.0],
                extra_fx: [0.0; 4],
                mat_ctrl: [0.0; 4],
                comp_ctrl: [0.0, ctx.style.opacity, 0.0, 0.0],
                clip_rect: parent_clip,
                transform: world_xf.cols,
                color2: [0.0; 4],
                border_color1: [0.0; 4],
                optical_fx: [0.0, 1.0, 0.0, 0.0],
            });

            let knob_d = snap((pill_h - 4.0).max(10.0));
            let knob_x = snap(if checked {
                pill_x + pill_w - knob_d - 2.0
            } else {
                pill_x + 2.0
            });
            let knob_y = snap(pill_y + (pill_h - knob_d) * 0.5);
            packet.sdf_instances.push(UiSdfInstance {
                rect: [knob_x, knob_y, knob_d, knob_d],
                radii: [knob_d * 0.5; 4],
                color0: [1.0, 1.0, 1.0, 1.0],
                color1: [0.92, 0.95, 0.99, 1.0],
                border_color: if checked {
                    [0.10, 0.26, 0.66, 0.35]
                } else if dark {
                    [1.0, 1.0, 1.0, 0.26]
                } else {
                    [0.06, 0.09, 0.16, 0.22]
                },
                shadow_color: [0.04, 0.07, 0.14, 0.36],
                shape_params: [border_w, 0.0, 0.0, 1.0],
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
                first: track_first,
                count: 2,
                blend_mode: UiBlendMode::Normal,
                stencil,
            });
        } else {
            let box_s = snap(16.0f32.min(rh.max(12.0)).min(rw.max(12.0)));
            let box_x = snap(rx);
            let box_y = snap(ry + (rh - box_s) * 0.5);
            let (c0, c1, bcol, shcol) = if checked {
                (
                    if is_hot {
                        [0.24, 0.52, 0.99, 1.0]
                    } else {
                        [0.18, 0.45, 0.96, 1.0]
                    },
                    if is_hot {
                        [0.16, 0.40, 0.89, 1.0]
                    } else {
                        [0.12, 0.34, 0.84, 1.0]
                    },
                    [0.09, 0.25, 0.68, 0.72],
                    [0.08, 0.20, 0.50, 0.24],
                )
            } else if dark {
                (
                    if is_hot {
                        [0.18, 0.22, 0.29, 1.0]
                    } else {
                        [0.13, 0.16, 0.22, 1.0]
                    },
                    if is_hot {
                        [0.21, 0.25, 0.33, 1.0]
                    } else {
                        [0.16, 0.20, 0.27, 1.0]
                    },
                    if is_hot {
                        [0.38, 0.54, 0.80, 0.55]
                    } else {
                        [1.0, 1.0, 1.0, 0.22]
                    },
                    [0.0, 0.0, 0.0, 0.20],
                )
            } else {
                (
                    [0.98, 0.99, 1.0, 1.0],
                    if is_hot {
                        [0.90, 0.93, 0.98, 1.0]
                    } else {
                        [0.93, 0.95, 0.98, 1.0]
                    },
                    if is_hot {
                        [0.145, 0.388, 0.922, 0.58]
                    } else {
                        [0.06, 0.09, 0.16, 0.26]
                    },
                    [0.06, 0.09, 0.16, 0.12],
                )
            };

            let first = packet.sdf_instances.len() as u32;
            packet.sdf_instances.push(UiSdfInstance {
                rect: [box_x, box_y, box_s, box_s],
                radii: [4.0; 4],
                color0: c0,
                color1: c1,
                border_color: bcol,
                shadow_color: shcol,
                shape_params: [border_w, 0.0, 0.0, 1.0],
                shadow_grad: [std::f32::consts::FRAC_PI_2, 0.0, 1.0, 2.2],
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
                first,
                count: 1,
                blend_mode: UiBlendMode::Normal,
                stencil,
            });

            let indeterminate = ctx
                .attrs
                .get("__toggle_indeterminate")
                .is_some_and(|v| v == "1");
            let aa_t = 1.0 / eff_scale;
            if indeterminate {
                let v_base = packet.vector_vertices.len() as u32;
                let p0 = [box_x + box_s * 0.22, snap(box_y + box_s * 0.50)];
                let p1 = [box_x + box_s * 0.78, snap(box_y + box_s * 0.50)];
                crate::editor_widgets::push_aa_segment(
                    &mut packet.vector_vertices,
                    p0,
                    p1,
                    1.05,
                    aa_t,
                    [1.0, 1.0, 1.0, ctx.style.opacity],
                    0.0,
                );
                let v_cnt = packet.vector_vertices.len() as u32 - v_base;
                if v_cnt > 0 {
                    let bi = packet.vector_batches.len() as u32;
                    packet.vector_batches.push(UiVectorBatch {
                        first_vertex: v_base,
                        vertex_count: v_cnt,
                        clip_rect: parent_clip,
                        material_name: None,
                        material_params: [0.0; 8],
                        blend_additive: false,
                        transform: world_xf.cols,
                    });
                    packet.commands.push(UiPassCommand::DrawVectorBatch {
                        batch_index: bi,
                        stencil,
                    });
                }
            } else if checked {
                let v_base = packet.vector_vertices.len() as u32;
                let p0 = [box_x + box_s * 0.22, box_y + box_s * 0.52];
                let p1 = [box_x + box_s * 0.43, box_y + box_s * 0.73];
                let p2 = [box_x + box_s * 0.78, box_y + box_s * 0.29];
                let chk_col = [1.0, 1.0, 1.0, ctx.style.opacity];
                crate::editor_widgets::push_aa_segment(
                    &mut packet.vector_vertices,
                    p0,
                    p1,
                    0.95,
                    aa_t,
                    chk_col,
                    0.0,
                );
                crate::editor_widgets::push_aa_segment(
                    &mut packet.vector_vertices,
                    p1,
                    p2,
                    0.95,
                    aa_t,
                    chk_col,
                    0.0,
                );
                let v_cnt = packet.vector_vertices.len() as u32 - v_base;
                if v_cnt > 0 {
                    let bi = packet.vector_batches.len() as u32;
                    packet.vector_batches.push(UiVectorBatch {
                        first_vertex: v_base,
                        vertex_count: v_cnt,
                        clip_rect: parent_clip,
                        material_name: None,
                        material_params: [0.0; 8],
                        blend_additive: false,
                        transform: world_xf.cols,
                    });
                    packet.commands.push(UiPassCommand::DrawVectorBatch {
                        batch_index: bi,
                        stencil,
                    });
                }
            }
        }
    }

    pub(super) fn emit_radar_chart_widget(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let values: Vec<f32> = ctx
            .attrs
            .get("values")
            .map(|s| {
                s.split(|c: char| c == ',' || c == '|' || c.is_ascii_whitespace())
                    .filter(|t| !t.is_empty())
                    .filter_map(|t| t.trim().parse::<f32>().ok())
                    .map(|v| v.clamp(0.05, 1.0))
                    .collect::<Vec<_>>()
            })
            .filter(|v| v.len() >= 3)
            .unwrap_or_else(|| vec![0.88, 0.74, 0.94, 0.66, 0.82, 0.90]);
        let n = values.len();
        let rings = ctx
            .attrs
            .get("rings")
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(4)
            .clamp(1, 8);
        let op = ctx.style.opacity;
        let mut fill = ctx
            .attrs
            .get("fill")
            .and_then(|s| crate::style::parse_css_color(s.trim()))
            .unwrap_or([0.22, 0.74, 0.97, 0.36]);
        fill[3] *= op;
        let mut stroke = ctx
            .attrs
            .get("stroke")
            .and_then(|s| crate::style::parse_css_color(s.trim()))
            .unwrap_or([0.42, 0.92, 1.0, 0.96]);
        stroke[3] *= op;
        let mut grid_col = ctx
            .attrs
            .get("grid-color")
            .and_then(|s| crate::style::parse_css_color(s.trim()))
            .unwrap_or([1.0, 1.0, 1.0, 0.22]);
        grid_col[3] *= op;

        let labels: Vec<String> = ctx
            .attrs
            .get("labels")
            .map(|s| {
                s.split(|c: char| c == '|' || c == ',')
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let [rx, ry, rw, rh] = rect;
        let cx = rx + rw * 0.5;
        let cy = ry + rh * 0.5;
        let margin = if labels.is_empty() { 10.0 } else { 28.0 };
        let radius = (rw.min(rh) * 0.5 - margin).max(16.0);
        let eff_scale = normalize_dpi_scale(self.dpi_scale);
        let aa_t = 1.0 / eff_scale;
        let pt_at = |i: usize, r: f32| -> [f32; 2] {
            let ang =
                -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::TAU / (n as f32);
            [cx + r * ang.cos(), cy + r * ang.sin()]
        };

        let [bx, by, bw, bh] = transform_rect_bounds(world_xf, rect);
        let clip = intersect_rects(parent_clip, [bx, by, bx + bw, by + bh]);
        let v_base = packet.vector_vertices.len() as u32;

        // 1. Spiderweb concentric rings & radial spokes
        for ring in 1..=rings {
            let r = radius * (ring as f32) / (rings as f32);
            let mut ring_col = grid_col;
            if ring == rings {
                ring_col[3] = (grid_col[3] * 1.45).min(1.0);
            }
            for i in 0..n {
                let p0 = pt_at(i, r);
                let p1 = pt_at((i + 1) % n, r);
                crate::editor_widgets::push_aa_segment(
                    &mut packet.vector_vertices,
                    p0,
                    p1,
                    0.65,
                    aa_t,
                    ring_col,
                    0.0,
                );
            }
        }
        let center = [cx, cy];
        for i in 0..n {
            crate::editor_widgets::push_aa_segment(
                &mut packet.vector_vertices,
                center,
                pt_at(i, radius),
                0.65,
                aa_t,
                grid_col,
                0.0,
            );
        }

        // 2. Filled translucent data polygon fan
        let data_pts: Vec<[f32; 2]> = values
            .iter()
            .enumerate()
            .map(|(i, &v)| pt_at(i, radius * v))
            .collect();
        let center_fill = [fill[0], fill[1], fill[2], fill[3] * 0.55];
        let fan_emissive = ctx.style.emissive * 0.35;
        let mk_v = |pos: [f32; 2], color: [f32; 4], emissive: f32| UiVectorVertex {
            pos,
            uv: [0.5, 0.5],
            color,
            edge_alpha: 1.0,
            emissive,
            material_id: 0.0,
            _pad: 0.0,
        };
        for i in 0..n {
            packet
                .vector_vertices
                .push(mk_v(center, center_fill, fan_emissive));
            packet
                .vector_vertices
                .push(mk_v(data_pts[i], fill, fan_emissive));
            packet
                .vector_vertices
                .push(mk_v(data_pts[(i + 1) % n], fill, fan_emissive));
        }

        // 3. Bright outer perimeter stroke + glowing vertex nodes
        let edge_em = ctx.style.emissive.max(0.4);
        for i in 0..n {
            crate::editor_widgets::push_aa_segment(
                &mut packet.vector_vertices,
                data_pts[i],
                data_pts[(i + 1) % n],
                1.35,
                aa_t,
                stroke,
                edge_em,
            );
        }
        for &dp in &data_pts {
            crate::editor_widgets::push_aa_disc(
                &mut packet.vector_vertices,
                dp,
                3.2,
                stroke,
                edge_em.max(0.8),
            );
        }

        let v_cnt = packet.vector_vertices.len() as u32 - v_base;
        if v_cnt > 0 {
            let bi = packet.vector_batches.len() as u32;
            packet.vector_batches.push(UiVectorBatch {
                first_vertex: v_base,
                vertex_count: v_cnt,
                clip_rect: clip,
                material_name: None,
                material_params: [0.0; 8],
                blend_additive: false,
                transform: world_xf.cols,
            });
            packet.commands.push(UiPassCommand::DrawVectorBatch {
                batch_index: bi,
                stencil,
            });
        }

        // 4. Optional outer vertex labels
        let lbl_col = if ctx.style.color[3] > 0.05 {
            [
                ctx.style.color[0],
                ctx.style.color[1],
                ctx.style.color[2],
                ctx.style.color[3] * op,
            ]
        } else {
            [0.88, 0.94, 1.0, 0.92 * op]
        };
        for (i, lbl) in labels.iter().take(n).enumerate() {
            let lp = pt_at(i, radius + 16.0);
            let laid_l = layout_rich_text_v2(
                &mut self.atlas,
                &mut self.coverage_atlas,
                Some(&mut self.sdf_r8_atlas),
                lbl,
                None,
                lbl_col,
                11.0,
                1.1,
                rh_text::FontFamilyKind::Ui,
                600,
                ctx.style.emissive * 0.25,
                0.0,
                "center",
                false,
                self.dpi_scale,
                true,
                ctx.style.font_render,
                [0.0, 0.0, 0.0, 0.55],
                0.8,
                true,
                self.time_s,
                None,
            );
            Self::push_positioned_glyphs(
                packet,
                &laid_l.glyphs,
                lp[0] - laid_l.width * 0.5,
                lp[1] - laid_l.height * 0.5,
                clip,
                world_xf.cols,
                self.dpi_scale,
                stencil,
            );
        }
    }

    /// Computes `(left_inset, right_inset)` in logical dp for `<DragNumber>` inline editing so
    /// selection highlight, editable digits, and caret never overlap the left axis/label prefix
    /// or the right unit/link suffix.
    pub(super) fn drag_number_edit_insets(
        &self,
        attrs: &HashMap<String, String>,
        font_size: f32,
        w: f32,
    ) -> (f32, f32) {
        let is_godot = attrs
            .get("variant")
            .is_some_and(|v| v.eq_ignore_ascii_case("godot"));
        let fs = font_size.clamp(10.0, 14.0);
        let left = if attrs.get("axis").is_some_and(|a| !a.trim().is_empty()) {
            if is_godot { 24.0 } else { 22.0 }
        } else if let Some(lbl) = attrs.get("label").filter(|l| !l.trim().is_empty()) {
            let base = if is_godot { 12.4 } else { 6.0 };
            let lw = measure_rich_text_bounds_scaled(
                &self.atlas,
                lbl,
                Some((w * 0.45).max(16.0)),
                (fs - 1.0).max(9.5),
                1.1,
                rh_text::FontFamilyKind::Ui,
                500,
                0.0,
                self.dpi_scale,
            )
            .0;
            (base + lw + 6.0).min((w - 28.0).max(6.0))
        } else if is_godot {
            10.0
        } else {
            6.0
        };

        let mut right = 5.0f32;
        if attrs.get("link-key").is_some_and(|k| !k.trim().is_empty()) {
            right += 18.0;
        }
        if let Some(unit_txt) = attrs
            .get("unit")
            .map(String::as_str)
            .filter(|u| !u.is_empty())
        {
            let u_sz = if is_godot { fs } else { (fs - 1.5).max(9.0) };
            let u_fam = if is_godot {
                rh_text::FontFamilyKind::Ui
            } else {
                rh_text::FontFamilyKind::Mono
            };
            let uw = measure_rich_text_bounds_scaled(
                &self.atlas,
                unit_txt,
                None,
                u_sz,
                1.1,
                u_fam,
                400,
                0.0,
                self.dpi_scale,
            )
            .0;
            let needed = uw + 6.0;
            if w - left - (right + needed) >= 24.0 {
                right += needed;
            }
        }
        (left, right)
    }

    pub(super) fn editor_left_inset_for_node(
        &self,
        node_id: &str,
        tag: &str,
        style: &HitStyle,
        rect: [f32; 4],
    ) -> f32 {
        let pad = resolve_padding_px(style, rect[2], rect[3]);
        if tag.eq_ignore_ascii_case("DragNumber") {
            let dn_l = self
                .template
                .as_ref()
                .and_then(|t| find_template_attrs(t, node_id))
                .map(|attrs| {
                    self.drag_number_edit_insets(attrs, style.font_size, rect[2])
                        .0
                })
                .unwrap_or(6.0);
            dn_l.max(pad[3])
        } else {
            pad[3] + editor_gutter(tag)
        }
    }

    pub(super) fn emit_drag_number_widget(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, rh] = rect;
        let dark = Self::is_light_text_theme(&ctx.style);
        let is_editing = self
            .drag_number_edit
            .as_ref()
            .is_some_and(|e| e.node_id == ctx.node_id);
        let is_hot = self.hovered_id.as_deref() == Some(ctx.node_id.as_str())
            || self.active_id.as_deref() == Some(ctx.node_id.as_str());

        let is_godot = ctx
            .attrs
            .get("variant")
            .is_some_and(|v| v.eq_ignore_ascii_case("godot"));
        if ctx.style.background_color[3] <= 0.01 {
            let bg = if is_godot {
                if is_hot {
                    [0.133, 0.133, 0.133, 1.0]
                } else {
                    [27.0 / 255.0, 27.0 / 255.0, 27.0 / 255.0, 1.0]
                }
            } else if dark {
                if is_hot {
                    [0.133, 0.133, 0.133, 1.0]
                } else {
                    [0.106, 0.106, 0.106, 1.0]
                }
            } else {
                if is_hot {
                    [0.84, 0.84, 0.84, 1.0]
                } else {
                    [0.88, 0.88, 0.88, 1.0]
                }
            };
            let bcol = if is_editing {
                [0.337, 0.620, 1.0, 0.95]
            } else if is_godot {
                if is_hot {
                    [1.0, 1.0, 1.0, 0.12]
                } else {
                    [0.0; 4]
                }
            } else if is_hot {
                if dark {
                    [1.0, 1.0, 1.0, 0.16]
                } else {
                    [0.06, 0.09, 0.16, 0.22]
                }
            } else {
                if dark {
                    [1.0, 1.0, 1.0, 0.06]
                } else {
                    [0.06, 0.09, 0.16, 0.12]
                }
            };
            let first = packet.sdf_instances.len() as u32;
            packet.sdf_instances.push(UiSdfInstance {
                rect,
                radii: [4.0; 4],
                color0: bg,
                color1: bg,
                border_color: bcol,
                shadow_color: [0.0; 4],
                shape_params: [snap_stroke_dp(1.0, self.dpi_scale), 0.0, 0.0, 0.0],
                shadow_grad: [0.0; 4],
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
                first,
                count: 1,
                blend_mode: UiBlendMode::Normal,
                stencil,
            });
        }

        let [bx, by, bw, bh] = transform_rect_bounds(world_xf, rect);
        let clip = intersect_rects(parent_clip, [bx, by, bx + bw, by + bh]);
        let mut left_x = rx + if is_godot { 12.4 } else { 6.0 };
        let fs = ctx.style.font_size.clamp(10.0, 14.0);
        let allow_cov = ctx.style.transforms.is_empty() && mat4_is_pure_translation(world_xf);

        if let Some(axis) = ctx.attrs.get("axis").filter(|a| !a.trim().is_empty()) {
            if is_godot {
                let axis_low = axis.trim().to_ascii_lowercase();
                let acol = match axis_low.as_str() {
                    "x" => [186.0 / 255.0, 88.0 / 255.0, 102.0 / 255.0, 1.0],
                    "y" => [146.0 / 255.0, 174.0 / 255.0, 88.0 / 255.0, 1.0],
                    "z" => [94.0 / 255.0, 138.0 / 255.0, 188.0 / 255.0, 1.0],
                    _ => [180.0 / 255.0, 180.0 / 255.0, 180.0 / 255.0, 1.0],
                };
                let laid_ax = layout_rich_text_v2(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    Some(&mut self.sdf_r8_atlas),
                    &axis_low,
                    Some(16.0),
                    acol,
                    fs,
                    1.15,
                    rh_text::FontFamilyKind::Ui,
                    400,
                    0.0,
                    0.0,
                    "left",
                    false,
                    self.dpi_scale,
                    allow_cov,
                    ctx.style.font_render,
                    [0.0; 4],
                    0.0,
                    false,
                    self.time_s,
                    None,
                );
                Self::push_positioned_glyphs(
                    packet,
                    &laid_ax.glyphs,
                    rx + 8.0,
                    ry + ((rh - laid_ax.height).max(0.0) * 0.5),
                    clip,
                    world_xf.cols,
                    self.dpi_scale,
                    stencil,
                );
                left_x = rx + 20.0;
            } else {
                let acol = ctx
                    .attrs
                    .get("axis-color")
                    .and_then(|s| parse_css_color(s))
                    .unwrap_or_else(|| axis_badge_color(axis));
                Self::push_solid_sdf_quad(
                    packet,
                    [rx + 3.0, ry + 4.0, 3.0, (rh - 8.0).max(4.0)],
                    [1.5; 4],
                    acol,
                    clip,
                    world_xf.cols,
                    stencil,
                );
                let axis_txt = axis.trim().to_ascii_uppercase();
                let laid_ax = layout_rich_text_v2(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    Some(&mut self.sdf_r8_atlas),
                    &axis_txt,
                    Some(16.0),
                    acol,
                    (fs - 1.0).max(9.5),
                    1.1,
                    rh_text::FontFamilyKind::Mono,
                    700,
                    0.0,
                    0.0,
                    "left",
                    false,
                    self.dpi_scale,
                    allow_cov,
                    ctx.style.font_render,
                    [0.0; 4],
                    0.0,
                    false,
                    self.time_s,
                    None,
                );
                Self::push_positioned_glyphs(
                    packet,
                    &laid_ax.glyphs,
                    rx + 9.0,
                    ry + ((rh - laid_ax.height).max(0.0) * 0.5),
                    clip,
                    world_xf.cols,
                    self.dpi_scale,
                    stencil,
                );
                left_x = rx + 21.0;
            }
        } else if let Some(lbl) = ctx.attrs.get("label").filter(|l| !l.trim().is_empty()) {
            let lcol = if dark {
                [0.64, 0.70, 0.80, 0.90]
            } else {
                [0.36, 0.42, 0.52, 0.92]
            };
            let laid_l = layout_rich_text_v2(
                &mut self.atlas,
                &mut self.coverage_atlas,
                Some(&mut self.sdf_r8_atlas),
                lbl,
                Some((rw * 0.45).max(16.0)),
                lcol,
                (fs - 1.0).max(9.5),
                1.1,
                rh_text::FontFamilyKind::Ui,
                500,
                0.0,
                0.0,
                "left",
                ctx.style.rtl,
                self.dpi_scale,
                allow_cov,
                ctx.style.font_render,
                [0.0; 4],
                0.0,
                false,
                self.time_s,
                None,
            );
            Self::push_positioned_glyphs(
                packet,
                &laid_l.glyphs,
                left_x,
                ry + ((rh - laid_l.height).max(0.0) * 0.5),
                clip,
                world_xf.cols,
                self.dpi_scale,
                stencil,
            );
            left_x += laid_l.width + 6.0;
        }

        if !is_editing {
            let val_txt = ctx
                .attrs
                .get("__drag_val")
                .cloned()
                .unwrap_or_else(|| "0.00".into());
            let unit_txt = ctx.attrs.get("unit").map(String::as_str).unwrap_or("");
            let txt_col = if is_godot {
                [198.0 / 255.0, 198.0 / 255.0, 198.0 / 255.0, 1.0]
            } else if ctx.style.color[3] > 0.05 {
                ctx.style.color
            } else if dark {
                [0.90, 0.93, 0.98, 1.0]
            } else {
                [0.09, 0.12, 0.18, 1.0]
            };
            let val_fam = if is_godot {
                rh_text::FontFamilyKind::Ui
            } else {
                rh_text::FontFamilyKind::Mono
            };
            let val_wt = if is_godot { 400 } else { 500 };
            let laid_v = layout_rich_text_v2(
                &mut self.atlas,
                &mut self.coverage_atlas,
                Some(&mut self.sdf_r8_atlas),
                &val_txt,
                None,
                txt_col,
                fs,
                1.15,
                val_fam,
                val_wt,
                0.0,
                0.0,
                "left",
                false,
                self.dpi_scale,
                allow_cov,
                ctx.style.font_render,
                [0.0; 4],
                0.0,
                false,
                self.time_s,
                None,
            );
            let u_disp = if is_godot && unit_txt != "°" && !unit_txt.is_empty() {
                format!(" {unit_txt}")
            } else {
                unit_txt.to_string()
            };
            let laid_u_opt = if !unit_txt.is_empty() {
                let ucol = if is_godot {
                    if unit_txt == "°" {
                        [198.0 / 255.0, 198.0 / 255.0, 198.0 / 255.0, 1.0]
                    } else {
                        [120.0 / 255.0, 120.0 / 255.0, 120.0 / 255.0, 1.0]
                    }
                } else if dark {
                    [0.56, 0.62, 0.72, 0.85]
                } else {
                    [0.42, 0.48, 0.58, 0.85]
                };
                let u_sz = if is_godot { fs } else { (fs - 1.5).max(9.0) };
                Some(layout_rich_text_v2(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    Some(&mut self.sdf_r8_atlas),
                    &u_disp,
                    None,
                    ucol,
                    u_sz,
                    if is_godot { 1.15 } else { 1.1 },
                    val_fam,
                    400,
                    0.0,
                    0.0,
                    if is_godot { "left" } else { "right" },
                    false,
                    self.dpi_scale,
                    allow_cov,
                    ctx.style.font_render,
                    [0.0; 4],
                    0.0,
                    false,
                    self.time_s,
                    None,
                ))
            } else {
                None
            };
            let has_godot_slider = is_godot
                && ctx
                    .attrs
                    .get("slider")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true"));
            let dn_s = normalize_dpi_scale(self.dpi_scale);
            let val_draw_x =
                if is_godot && ctx.attrs.get("axis").is_some_and(|a| !a.trim().is_empty()) {
                    snap_dp_to_physical_px((rx + 28.4).max(left_x), dn_s)
                } else {
                    left_x
                };
            let val_draw_y = snap_dp_to_physical_px(
                ry + ((rh * dn_s - laid_v.height * dn_s) * 0.5).floor().max(0.0) / dn_s,
                dn_s,
            );
            Self::push_positioned_glyphs(
                packet,
                &laid_v.glyphs,
                val_draw_x,
                val_draw_y,
                clip,
                world_xf.cols,
                self.dpi_scale,
                stencil,
            );
            if let Some(laid_u) = laid_u_opt {
                let val_end = val_draw_x + laid_v.width + if is_godot { 0.0 } else { 4.0 };
                let unit_draw_y = snap_dp_to_physical_px(
                    ry + ((rh * dn_s - laid_u.height * dn_s) * 0.5).floor().max(0.0) / dn_s,
                    dn_s,
                );
                if is_godot {
                    if val_end + laid_u.width <= rx + rw - 2.0 {
                        Self::push_positioned_glyphs(
                            packet,
                            &laid_u.glyphs,
                            val_end,
                            unit_draw_y,
                            clip,
                            world_xf.cols,
                            self.dpi_scale,
                            stencil,
                        );
                    }
                } else if val_end + laid_u.width + 4.0 <= rx + rw {
                    let ux = rx + rw - laid_u.width - 5.0;
                    Self::push_positioned_glyphs(
                        packet,
                        &laid_u.glyphs,
                        ux,
                        unit_draw_y,
                        clip,
                        world_xf.cols,
                        self.dpi_scale,
                        stencil,
                    );
                }
            }
            if has_godot_slider {
                let s = normalize_dpi_scale(self.dpi_scale);
                let min_v = ctx
                    .attrs
                    .get("min")
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or(-360.0);
                let max_v = ctx
                    .attrs
                    .get("max")
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or(360.0);
                let cur_v = val_txt.trim().parse::<f32>().unwrap_or(0.0);
                let frac = if (max_v - min_v).abs() > 1e-4 {
                    ((cur_v - min_v) / (max_v - min_v)).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                let tr_rect =
                    snap_size_rect_dp([rx + 8.0, ry + rh - 5.2, (rw - 16.0).max(8.0), 2.0], s);
                let fill_w = (tr_rect[2] * frac).clamp(0.0, tr_rect[2]);
                Self::push_solid_sdf_quad(
                    packet,
                    tr_rect,
                    [0.0; 4],
                    [73.0 / 255.0, 73.0 / 255.0, 73.0 / 255.0, 1.0],
                    clip,
                    world_xf.cols,
                    stencil,
                );
                if fill_w > 0.5 {
                    Self::push_solid_sdf_quad(
                        packet,
                        snap_size_rect_dp([tr_rect[0], tr_rect[1], fill_w, tr_rect[3]], s),
                        [0.0; 4],
                        [155.0 / 255.0, 155.0 / 255.0, 155.0 / 255.0, 1.0],
                        clip,
                        world_xf.cols,
                        stencil,
                    );
                }
                let thumb_x =
                    (tr_rect[0] + fill_w - 2.0).clamp(tr_rect[0], tr_rect[0] + tr_rect[2] - 4.0);
                Self::push_solid_sdf_quad(
                    packet,
                    snap_size_rect_dp([thumb_x, tr_rect[1] - 0.4, 4.0, 4.0], s),
                    [0.0; 4],
                    [236.0 / 255.0, 236.0 / 255.0, 236.0 / 255.0, 1.0],
                    clip,
                    world_xf.cols,
                    stencil,
                );
            }
        } else if let Some(unit_txt) = ctx
            .attrs
            .get("unit")
            .map(String::as_str)
            .filter(|u| !u.is_empty())
        {
            // Keep the unit suffix clearly visible on the right while editing whenever space permits.
            let (edit_l, _) = self.drag_number_edit_insets(&ctx.attrs, ctx.style.font_size, rw);
            let link_pad = if ctx
                .attrs
                .get("link-key")
                .is_some_and(|k| !k.trim().is_empty())
            {
                18.0
            } else {
                0.0
            };
            let u_sz = if is_godot { fs } else { (fs - 1.5).max(9.0) };
            let u_fam = if is_godot {
                rh_text::FontFamilyKind::Ui
            } else {
                rh_text::FontFamilyKind::Mono
            };
            let ucol = if dark {
                [0.62, 0.68, 0.78, 0.85]
            } else {
                [0.40, 0.46, 0.56, 0.85]
            };
            let laid_u = layout_rich_text_v2(
                &mut self.atlas,
                &mut self.coverage_atlas,
                Some(&mut self.sdf_r8_atlas),
                unit_txt,
                None,
                ucol,
                u_sz,
                1.1,
                u_fam,
                400,
                0.0,
                0.0,
                "right",
                false,
                self.dpi_scale,
                allow_cov,
                ctx.style.font_render,
                [0.0; 4],
                0.0,
                false,
                self.time_s,
                None,
            );
            if rw - edit_l - (5.0 + link_pad + laid_u.width + 6.0) >= 24.0 {
                let dn_s = normalize_dpi_scale(self.dpi_scale);
                let ux = rx + rw - link_pad - laid_u.width - 5.0;
                let uy = snap_dp_to_physical_px(
                    ry + ((rh * dn_s - laid_u.height * dn_s) * 0.5).floor().max(0.0) / dn_s,
                    dn_s,
                );
                Self::push_positioned_glyphs(
                    packet,
                    &laid_u.glyphs,
                    ux,
                    uy,
                    clip,
                    world_xf.cols,
                    self.dpi_scale,
                    stencil,
                );
            }
        }
        if let Some(link_key) = ctx.attrs.get("link-key").filter(|k| !k.trim().is_empty()) {
            let linked = self.view_model.eval_bool(link_key);
            let lx = rx + rw - 17.0;
            let ly = ry + (rh - 14.0).max(0.0) * 0.5;
            Self::push_solid_sdf_quad(
                packet,
                snap_size_rect_dp([lx, ly, 14.0, 14.0], self.dpi_scale),
                [3.0; 4],
                if linked {
                    [0.23, 0.51, 0.97, 0.85]
                } else {
                    [0.24, 0.28, 0.36, 0.45]
                },
                clip,
                world_xf.cols,
                stencil,
            );
        }
    }

    pub(super) fn emit_color_picker_widget(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let [rx, ry, rw, rh] = rect;
        let dark = Self::is_light_text_theme(&ctx.style);
        let [bx, by, bw, bh] = transform_rect_bounds(world_xf, rect);
        let clip = intersect_rects(parent_clip, [bx, by, bx + bw, by + bh]);
        let hex = ctx
            .attrs
            .get("__color_hex")
            .cloned()
            .unwrap_or_else(|| "#DCE4F0".to_string());
        let rgba = parse_color_or_default(&hex, [0.86, 0.89, 0.94, 1.0]);
        let hdr = ctx.attrs.get("hdr").map(|v| v == "true").unwrap_or(false);

        if ctx.style.background_color[3] <= 0.01 {
            let bg = if dark {
                [0.13, 0.16, 0.22, 0.92]
            } else {
                [0.90, 0.92, 0.95, 0.94]
            };
            let bcol = if dark {
                [1.0, 1.0, 1.0, 0.12]
            } else {
                [0.06, 0.09, 0.16, 0.16]
            };
            let first = packet.sdf_instances.len() as u32;
            packet.sdf_instances.push(UiSdfInstance {
                rect,
                radii: [5.0; 4],
                color0: bg,
                color1: bg,
                border_color: bcol,
                shadow_color: [0.0; 4],
                shape_params: [1.0, 0.0, 0.0, 0.0],
                shadow_grad: [0.0; 4],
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
                first,
                count: 1,
                blend_mode: UiBlendMode::Normal,
                stencil,
            });
        }

        // Swatch square (or full-bleed swatch-only mode for narrow inspector slots)
        let s = normalize_dpi_scale(self.dpi_scale);
        let swatch_only = rw < 76.0 || ctx.attrs.get("swatch-only").is_some_and(|v| v == "true");
        if swatch_only {
            let pad = snap_dp_to_physical_px(2.5, s);
            let sw_rect = snap_size_rect_dp(
                [
                    rx + pad,
                    ry + pad,
                    (rw - pad * 2.0).max(6.0),
                    (rh - pad * 2.0).max(6.0),
                ],
                s,
            );
            let sw_first = packet.sdf_instances.len() as u32;
            packet.sdf_instances.push(UiSdfInstance {
                rect: sw_rect,
                radii: [3.0; 4],
                color0: rgba,
                color1: rgba,
                border_color: if dark {
                    [1.0, 1.0, 1.0, 0.22]
                } else {
                    [0.0, 0.0, 0.0, 0.20]
                },
                shadow_color: [0.0; 4],
                shape_params: [snap_stroke_dp(0.8, s), 0.0, 0.0, 0.0],
                shadow_grad: [0.0; 4],
                extra_fx: [0.0; 4],
                mat_ctrl: [0.0; 4],
                comp_ctrl: [0.0, ctx.style.opacity, 0.0, 0.0],
                clip_rect: clip,
                transform: world_xf.cols,
                color2: [0.0; 4],
                border_color1: [0.0; 4],
                optical_fx: [0.0, 1.0, 0.0, 0.0],
            });
            packet.commands.push(UiPassCommand::DrawSdfRange {
                first: sw_first,
                count: 1,
                blend_mode: UiBlendMode::Normal,
                stencil,
            });
            return;
        }
        let sw_h = (rh - 6.0).clamp(10.0, 20.0);
        let sw_w = (sw_h * 1.35).min((rw * 0.30).max(14.0));
        let sw_rect = snap_size_rect_dp([rx + 4.0, ry + (rh - sw_h) * 0.5, sw_w, sw_h], s);
        let sw_first = packet.sdf_instances.len() as u32;
        packet.sdf_instances.push(UiSdfInstance {
            rect: sw_rect,
            radii: [3.5; 4],
            color0: rgba,
            color1: rgba,
            border_color: if dark {
                [1.0, 1.0, 1.0, 0.30]
            } else {
                [0.0, 0.0, 0.0, 0.25]
            },
            shadow_color: [0.0; 4],
            shape_params: [snap_stroke_dp(1.0, s), 0.0, 0.0, 0.0],
            shadow_grad: [0.0; 4],
            extra_fx: [0.0; 4],
            mat_ctrl: [0.0; 4],
            comp_ctrl: [0.0, ctx.style.opacity, 0.0, 0.0],
            clip_rect: clip,
            transform: world_xf.cols,
            color2: [0.0; 4],
            border_color1: [0.0; 4],
            optical_fx: [0.0, 1.0, 0.0, 0.0],
        });
        packet.commands.push(UiPassCommand::DrawSdfRange {
            first: sw_first,
            count: 1,
            blend_mode: UiBlendMode::Normal,
            stencil,
        });

        let allow_cov = ctx.style.transforms.is_empty() && mat4_is_pure_translation(world_xf);
        let txt_col = if ctx.style.color[3] > 0.05 {
            ctx.style.color
        } else if dark {
            [0.90, 0.93, 0.98, 1.0]
        } else {
            [0.09, 0.12, 0.18, 1.0]
        };
        let label_txt = if hdr { format!("{hex} HDR") } else { hex };
        let tx = sw_rect[0] + sw_rect[2] + 6.0;
        let avail_w = (rx + rw - tx - 4.0).max(16.0);
        let fs = if avail_w < 74.0 {
            9.5
        } else {
            ctx.style.font_size.clamp(10.0, 12.0)
        };
        let laid = layout_rich_text_v2(
            &mut self.atlas,
            &mut self.coverage_atlas,
            Some(&mut self.sdf_r8_atlas),
            &label_txt,
            None,
            txt_col,
            fs,
            1.15,
            rh_text::FontFamilyKind::Mono,
            500,
            0.0,
            0.0,
            "left",
            false,
            self.dpi_scale,
            allow_cov,
            ctx.style.font_render,
            [0.0; 4],
            0.0,
            false,
            self.time_s,
            None,
        );
        Self::push_positioned_glyphs(
            packet,
            &laid.glyphs,
            tx,
            ry + ((rh - laid.height).max(0.0) * 0.5),
            clip,
            world_xf.cols,
            self.dpi_scale,
            stencil,
        );
    }

    pub(super) fn emit_color_picker_popover(&mut self, packet: &mut UiRenderPacket) {
        let Some(mut pop) = self.open_color_picker.clone() else {
            return;
        };
        let s = normalize_dpi_scale(self.dpi_scale);
        pop.compute_rects_scaled(self.env.viewport_w, self.env.viewport_h, s);
        self.open_color_picker = Some(pop.clone());

        let full_clip = [0.0, 0.0, self.env.viewport_w, self.env.viewport_h];
        let rgba = pop.rgba();
        let hex = pop.hex_string();
        let [px, py, pw, ph] = pop.popover_rect;

        // Popover frosted card
        let first = packet.sdf_instances.len() as u32;
        packet.sdf_instances.push(UiSdfInstance {
            rect: pop.popover_rect,
            radii: [10.0; 4],
            color0: [0.11, 0.13, 0.17, 0.97],
            color1: [0.08, 0.10, 0.14, 0.98],
            border_color: [1.0, 1.0, 1.0, 0.18],
            shadow_color: [0.0, 0.0, 0.0, 0.55],
            shape_params: [snap_stroke_dp(1.2, s), 0.0, 0.0, 0.0],
            shadow_grad: [std::f32::consts::FRAC_PI_2, 0.0, 8.0, 22.0],
            extra_fx: [0.0; 4],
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

        // Preview swatch in header
        Self::push_solid_sdf_quad(
            packet,
            [px + 12.0, py + 8.0, 20.0, 18.0],
            [4.0; 4],
            rgba,
            full_clip,
            Mat4::IDENTITY.cols,
            UiStencilState::default(),
        );
        self.emit_overlay_msdf_text(
            packet,
            if pop.hdr {
                "Color (HDR)"
            } else {
                "Color Picker"
            },
            px + 38.0,
            py + 9.0,
            pw - 76.0,
            [0.92, 0.95, 0.99, 1.0],
            12.0,
            true,
            full_clip,
        );
        Self::push_solid_sdf_quad(
            packet,
            pop.close_rect,
            [5.0; 4],
            [0.20, 0.24, 0.30, 0.90],
            full_clip,
            Mat4::IDENTITY.cols,
            UiStencilState::default(),
        );
        self.emit_overlay_msdf_text(
            packet,
            "✕",
            pop.close_rect[0] + 5.0,
            pop.close_rect[1] + 2.0,
            16.0,
            [0.90, 0.94, 1.0, 1.0],
            11.0,
            true,
            full_clip,
        );

        // 2D SV Pad + Hue Bar + Alpha Bar Vector Mesh
        let v_base = packet.vector_vertices.len() as u32;
        build_color_picker_gradient_meshes(
            &mut packet.vector_vertices,
            pop.sv_rect,
            pop.hue_rect,
            pop.alpha_rect,
            pop.hue,
            pop.sat,
            pop.val,
            pop.alpha,
        );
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

        // RGBA summary + Hex box
        let r8 = (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8;
        let g8 = (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8;
        let b8 = (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8;
        let a8 = (rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8;
        self.emit_overlay_msdf_text(
            packet,
            &format!("R {r8}   G {g8}   B {b8}   A {a8}"),
            px + 12.0,
            py + 196.0,
            pw - 24.0,
            [0.74, 0.80, 0.90, 0.95],
            10.5,
            false,
            full_clip,
        );
        self.emit_overlay_msdf_text(
            packet,
            "Hex",
            px + 14.0,
            py + 220.0,
            34.0,
            [0.72, 0.78, 0.88, 0.95],
            11.0,
            false,
            full_clip,
        );
        Self::push_solid_sdf_quad(
            packet,
            pop.hex_input_rect,
            [5.0; 4],
            [0.16, 0.19, 0.25, 0.95],
            full_clip,
            Mat4::IDENTITY.cols,
            UiStencilState::default(),
        );
        self.emit_overlay_msdf_text(
            packet,
            &hex,
            pop.hex_input_rect[0] + 8.0,
            pop.hex_input_rect[1] + 4.0,
            pop.hex_input_rect[2] - 12.0,
            [0.95, 0.98, 1.0, 1.0],
            11.5,
            true,
            full_clip,
        );
        self.emit_enhanced_color_picker_extras(&pop, packet, full_clip);
        let _ = ph;
    }

    pub(super) fn emit_node_graph_canvas(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let gk = ctx
            .attrs
            .get("__graph_key")
            .or_else(|| ctx.attrs.get("source"))
            .filter(|k| self.node_graphs.contains_key(*k))
            .cloned()
            .unwrap_or_else(|| ctx.node_id.clone());
        let Some(graph) = self.node_graphs.get(&gk).cloned() else {
            return;
        };
        let dark = Self::is_light_text_theme(&ctx.style);
        let theme = NodeGraphTheme::from_style(&ctx.style, &self.stylesheet.variables, dark);
        let node_tpl = self.extract_node_template(&ctx.node_id);
        let has_node_template = node_tpl.is_some();
        let clip = intersect_rects(
            parent_clip,
            [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]],
        );
        let v_base = packet.vector_vertices.len() as u32;
        let labels = graph.build_vector_geometry_themed_with_options(
            rect,
            &theme,
            has_node_template,
            &mut packet.vector_vertices,
        );
        let v_cnt = packet.vector_vertices.len() as u32 - v_base;
        if v_cnt > 0 {
            let bi = packet.vector_batches.len() as u32;
            packet.vector_batches.push(UiVectorBatch {
                first_vertex: v_base,
                vertex_count: v_cnt,
                clip_rect: clip,
                material_name: None,
                material_params: [0.0; 8],
                blend_additive: false,
                transform: world_xf.cols,
            });
            packet.commands.push(UiPassCommand::DrawVectorBatch {
                batch_index: bi,
                stencil,
            });
        }
        for (txt, lx, ly, mw, col, bold) in labels {
            self.emit_overlay_msdf_text(packet, &txt, lx, ly, mw, col, theme.font_size, bold, clip);
        }
        if let Some(ref tpl) = node_tpl {
            for node in &graph.nodes {
                let nr = graph.node_screen_rect(rect, node);
                if nr[0] + nr[2] < clip[0]
                    || nr[1] + nr[3] < clip[1]
                    || nr[0] > clip[2]
                    || nr[1] > clip[3]
                {
                    continue;
                }
                if let Some(inst) = widget_templates::instantiate_node_template(
                    tpl,
                    &ctx.node_id,
                    &gk,
                    node,
                    graph.is_node_selected(&node.id),
                ) {
                    let node_clip =
                        intersect_rects(clip, [nr[0], nr[1], nr[0] + nr[2], nr[1] + nr[3]]);
                    let node_trs = Mat4::from_trs(
                        Vec3::new(nr[0], nr[1], 0.0),
                        Quat::IDENTITY,
                        Vec3::new(graph.zoom, graph.zoom, 1.0),
                    );
                    let node_xf = world_xf.mul_mat4(&node_trs);
                    self.emit_embedded_template_in_rect(
                        &inst,
                        &ctx.node_id,
                        node.size[0],
                        node.size[1],
                        0.0,
                        0.0,
                        node_clip,
                        node_xf,
                        stencil,
                        packet,
                    );
                }
            }
        }
    }

    pub(super) fn emit_timeline_canvas(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let tk = ctx
            .attrs
            .get("__timeline_key")
            .or_else(|| ctx.attrs.get("source"))
            .filter(|k| self.timelines.contains_key(*k))
            .cloned()
            .unwrap_or_else(|| ctx.node_id.clone());
        let Some(tl) = self.timelines.get(&tk).cloned() else {
            return;
        };
        let dark = Self::is_light_text_theme(&ctx.style);
        let theme = TimelineTheme::from_style(&ctx.style, &self.stylesheet.variables, dark);
        let clip = intersect_rects(
            parent_clip,
            [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]],
        );
        let v_base = packet.vector_vertices.len() as u32;
        let labels = tl.build_vector_geometry_themed(rect, &theme, &mut packet.vector_vertices);
        let v_cnt = packet.vector_vertices.len() as u32 - v_base;
        if v_cnt > 0 {
            let bi = packet.vector_batches.len() as u32;
            packet.vector_batches.push(UiVectorBatch {
                first_vertex: v_base,
                vertex_count: v_cnt,
                clip_rect: clip,
                material_name: None,
                material_params: [0.0; 8],
                blend_additive: false,
                transform: world_xf.cols,
            });
            packet.commands.push(UiPassCommand::DrawVectorBatch {
                batch_index: bi,
                stencil,
            });
        }
        for (txt, lx, ly, mw, col, bold) in labels {
            self.emit_overlay_msdf_text(packet, &txt, lx, ly, mw, col, theme.font_size, bold, clip);
        }
    }

    pub(super) fn emit_virtual_tree_data_grid(
        &mut self,
        ctx: &LayoutNodeContext,
        rect: [f32; 4],
        parent_clip: [f32; 4],
        world_xf: &Mat4,
        stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let grid_key = ctx
            .attrs
            .get("source")
            .or_else(|| ctx.attrs.get("grid-id"))
            .filter(|k| self.tree_grids.contains_key(*k))
            .cloned()
            .unwrap_or_else(|| ctx.node_id.clone());
        if let Some(filter_vm) = ctx.attrs.get("filter-bind") {
            if let Some(fv) = self.view_model.strings.get(filter_vm).cloned() {
                if let Some(g) = self.tree_grids.get_mut(&grid_key) {
                    g.set_search_filter(&fv);
                }
            }
        }
        if let Some(target_sem) = self.pending_tree_grid_reveals.remove(&ctx.node_id) {
            if let Some(g) = self.tree_grids.get_mut(&grid_key) {
                g.expand_ancestors_of_semantic(&target_sem);
                if let Some((vis_idx, nid)) = g.visible_row_index_by_semantic(&target_sem) {
                    let body_h = (rect[3] - g.header_height.max(0.0)).max(1.0);
                    let rh = g.row_height.max(14.0);
                    let total_h = g.visible_row_count() as f32 * rh;
                    let max_scroll = (total_h - body_h).max(0.0);
                    let centered =
                        (((vis_idx as f32 + 0.5) * rh) - body_h * 0.5).clamp(0.0, max_scroll);
                    self.scroll_offsets.insert(ctx.node_id.clone(), centered);
                    self.focused_id = Some(format!("{}_node_{}", ctx.node_id, nid));
                }
            }
        }
        let scroll_y = *self.scroll_offsets.get(&ctx.node_id).unwrap_or(&0.0);
        let Some(win) = self
            .tree_grids
            .get_mut(&grid_key)
            .map(|g| g.build_visible_window(rect, scroll_y))
        else {
            return;
        };

        packet.retainer_stats.total_virtual_rows += win.total_visible_rows as u32;
        packet.retainer_stats.instantiated_virtual_rows += win.instantiated_rows as u32;

        let grid_clip = intersect_rects(
            parent_clip,
            [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]],
        );
        let eff_scale = self.dpi_scale.clamp(0.5, 4.0);
        let allow_cov = ctx.style.transforms.is_empty() && mat4_is_pure_translation(world_xf);
        let dark = Self::is_light_text_theme(&ctx.style);
        let theme = TreeGridTheme::from_style(&ctx.style, &self.stylesheet.variables, dark);
        let fs = if ctx.style.custom_vars.contains_key("--tree-font-size")
            || self.stylesheet.variables.contains_key("--tree-font-size")
        {
            theme.font_size
        } else {
            ctx.style.font_size.max(11.0)
        };
        let hdr_bg = theme.header_bg;
        let hdr_txt_col = theme.header_text;
        let cell_templates = self.extract_cell_templates(&ctx.node_id);
        let (vis_col_index, col_ids) = self
            .tree_grids
            .get(&grid_key)
            .map(|g| {
                (
                    g.columns
                        .iter()
                        .position(|c| c.id.eq_ignore_ascii_case("vis")),
                    g.columns.iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
                )
            })
            .unwrap_or((None, Vec::new()));

        // 1. Column Header Bar + Interactive Sort Headers
        if !win.headers.is_empty() && win.headers[0].rect[3] > 2.0 {
            let hh = win.headers[0].rect[3];
            Self::push_solid_sdf_quad(
                packet,
                [rect[0], rect[1], rect[2], hh],
                [0.0; 4],
                hdr_bg,
                grid_clip,
                world_xf.cols,
                stencil,
            );
            for hdr in &win.headers {
                let arrow = match hdr.sort_direction {
                    Some(crate::tree_data_grid::SortDirection::Ascending) => " ▲",
                    Some(crate::tree_data_grid::SortDirection::Descending) => " ▼",
                    None => "",
                };
                let label_txt = format!("{}{}", hdr.title, arrow);
                let laid = layout_rich_text_v2(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    Some(&mut self.sdf_r8_atlas),
                    &label_txt,
                    Some((hdr.rect[2] - 8.0).max(16.0)),
                    hdr_txt_col,
                    (fs - 0.5).max(10.5),
                    1.2,
                    ctx.style.font_family,
                    600,
                    0.0,
                    0.0,
                    "left",
                    ctx.style.rtl,
                    self.dpi_scale,
                    allow_cov,
                    ctx.style.font_render,
                    [0.0; 4],
                    0.0,
                    false,
                    self.time_s,
                    None,
                );
                let hdr_clip = intersect_rects(
                    grid_clip,
                    [
                        hdr.rect[0],
                        hdr.rect[1],
                        hdr.rect[0] + hdr.rect[2],
                        hdr.rect[1] + hdr.rect[3],
                    ],
                );
                Self::push_positioned_glyphs(
                    packet,
                    &laid.glyphs,
                    hdr.rect[0] + 6.0,
                    hdr.rect[1] + ((hdr.rect[3] - laid.height).max(0.0) * 0.5),
                    hdr_clip,
                    world_xf.cols,
                    self.dpi_scale,
                    stencil,
                );

                let hid = format!("{}_hdr_{}", ctx.node_id, hdr.col_index);
                let hcmd = format!("ui.treegrid.sort:{}:{}", grid_key, hdr.col_index);
                let hbounds = transform_rect_bounds(world_xf, hdr.rect);
                let hinfo = ComputedNodeInfo {
                    id: hid.clone(),
                    tag: "TreeColumnHeader".into(),
                    rect: hdr.rect,
                    hot_rect: hdr.rect,
                    clip_rect: grid_clip,
                    world_transform: world_xf.cols,
                    pointer_events: true,

                    on_click: Some(hcmd),
                    hit_contour: Vec::new(),
                    is_retainer: false,
                    retainer_redrawn: false,
                    color_rgba: hdr_bg,
                    text: Some(label_txt.clone()),
                    guide_id: format!("{}.header.{}", ctx.node_id, hdr.id),
                    guide_i18n_key: None,
                    text_en: Some(hdr.title.clone()),
                    reveal_chain: None,
                    stable_ref: hid.clone(),
                    is_popup_or_menu: false,
                    resolved_asset: None,
                    text_fit_applied: None,
                    layout_rect: None,
                };
                self.push_synthesized_node(packet, hinfo.clone());
                self.push_synthesized_hit(hinfo, UiComputedStyle::default(), false);
                // Column divider resize handle
                let div_x = hdr.rect[0] + hdr.rect[2] - 3.0;
                let div_rect = [div_x, hdr.rect[1], 6.0, hdr.rect[3]];
                Self::push_solid_sdf_quad(
                    packet,
                    snap_size_rect_dp(
                        [
                            hdr.rect[0] + hdr.rect[2] - 1.0,
                            hdr.rect[1] + 4.0,
                            1.0,
                            (hdr.rect[3] - 8.0).max(4.0),
                        ],
                        eff_scale,
                    ),
                    [0.0; 4],
                    if dark {
                        [1.0, 1.0, 1.0, 0.14]
                    } else {
                        [0.06, 0.09, 0.16, 0.18]
                    },
                    grid_clip,
                    world_xf.cols,
                    stencil,
                );
                let div_id = format!("{}_col_div_{}", ctx.node_id, hdr.col_index);
                let div_info = ComputedNodeInfo {
                    id: div_id.clone(),
                    tag: "TreeColumnDivider".into(),
                    rect: div_rect,
                    hot_rect: div_rect,
                    clip_rect: grid_clip,
                    world_transform: world_xf.cols,
                    pointer_events: true,
                    on_click: Some(format!(
                        "ui.treegrid.colresize:{}:{}",
                        grid_key, hdr.col_index
                    )),
                    hit_contour: Vec::new(),
                    is_retainer: false,
                    retainer_redrawn: false,
                    color_rgba: [0.0; 4],
                    text: None,
                    guide_id: format!("{}.divider.{}", ctx.node_id, hdr.id),
                    guide_i18n_key: None,
                    text_en: None,
                    reveal_chain: None,
                    stable_ref: div_id,
                    is_popup_or_menu: false,
                    resolved_asset: None,
                    text_fit_applied: None,
                    layout_rect: None,
                };
                self.push_synthesized_hit(div_info, UiComputedStyle::default(), true);
                let h_phys = scale_rect(hbounds, eff_scale);
                self.push_accessibility_child(
                    packet,
                    Some(ctx.node_id.as_str()),
                    AccessibilityNode {
                        node_id: stable_accessibility_node_id(&hid),
                        dom_id: hid.clone(),
                        role: AccessibilityRole::ColumnHeader,
                        name: hdr.title.clone(),
                        value: hdr.sort_direction.map(|d| format!("{d:?}")),
                        description: None,
                        bounds_px: h_phys,
                        focusable: true,
                        focused: false,
                        disabled: false,
                        checked: None,
                        numeric_value: None,
                        numeric_min: None,
                        numeric_max: None,
                        parent_id: Some(stable_accessibility_node_id(&ctx.node_id)),
                        children_ids: Vec::new(),
                        id: hid.into(),
                        guide_id: format!("{}.header.{}", ctx.node_id, hdr.id).into(),
                        stable_ref: format!("{}_hdr_{}", ctx.node_id, hdr.col_index).into(),
                        parent_dom_id: Some(ctx.node_id.as_str().into()),
                        children_dom_ids: Vec::new(),
                        label: hdr.title.as_str().into(),
                        expanded: None,
                        selected: None,
                        actions: vec!["focus".into(), "click".into(), "sort".into()],
                        bounds: hbounds,
                        physical_bounds: h_phys,
                    },
                );
            }
        }

        // 2. Visible Virtualized Rows (O(visible_rows)!)
        let body_top = rect[1] + win.headers.first().map(|h| h.rect[3]).unwrap_or(0.0);
        let body_clip = intersect_rects(
            grid_clip,
            [rect[0], body_top, rect[0] + rect[2], rect[1] + rect[3]],
        );

        for row in &win.rows {
            let row_bg = if row.selected {
                theme.row_selected
            } else if row.visible_index % 2 == 0 {
                theme.row_even
            } else {
                theme.row_odd
            };
            if row.selected {
                let sel_left = row.row_rect[0] + row.indent_px + 12.0;
                let sel_right = row
                    .cells
                    .iter()
                    .filter(|c| c.col_index > 0 && !c.text.is_empty())
                    .map(|c| {
                        let pad =
                            if vis_col_index == Some(c.col_index) || c.text.starts_with("@vis:") {
                                1.5
                            } else {
                                4.0
                            };
                        c.rect[0] + pad
                    })
                    .fold(row.row_rect[0] + row.row_rect[2], f32::min);
                let sel_rect = [
                    sel_left,
                    row.row_rect[1],
                    (sel_right - sel_left).max(8.0),
                    row.row_rect[3].max(8.0),
                ];
                let is_row_focused = self.focused_id.as_deref()
                    == Some(format!("{}_node_{}", ctx.node_id, row.node_id).as_str());
                if is_row_focused {
                    let focus_border = if dark {
                        [0.35, 0.62, 0.96, 0.92]
                    } else {
                        [0.16, 0.46, 0.88, 0.92]
                    };
                    let focus_bg = if dark {
                        [
                            (row_bg[0] + 0.06).min(1.0),
                            (row_bg[1] + 0.10).min(1.0),
                            (row_bg[2] + 0.16).min(1.0),
                            row_bg[3].max(0.88),
                        ]
                    } else {
                        row_bg
                    };
                    Self::push_bordered_sdf_quad(
                        packet,
                        sel_rect,
                        [3.0; 4],
                        focus_bg,
                        focus_border,
                        1.5,
                        body_clip,
                        world_xf.cols,
                        stencil,
                    );
                } else {
                    Self::push_solid_sdf_quad(
                        packet,
                        sel_rect,
                        [3.0; 4],
                        row_bg,
                        body_clip,
                        world_xf.cols,
                        stencil,
                    );
                }
            } else if row_bg[3] > 0.005 {
                Self::push_solid_sdf_quad(
                    packet,
                    row.row_rect,
                    [2.0; 4],
                    row_bg,
                    body_clip,
                    world_xf.cols,
                    stencil,
                );
            }

            let row_meta = if !cell_templates.is_empty() {
                self.tree_grids
                    .get(&grid_key)
                    .and_then(|g| g.node_meta(row.node_id).cloned())
            } else {
                None
            };
            let col_values: Vec<(String, String)> = if !cell_templates.is_empty() {
                row.cells
                    .iter()
                    .map(|c| {
                        let cid = col_ids
                            .get(c.col_index)
                            .cloned()
                            .unwrap_or_else(|| c.col_index.to_string());
                        (cid, c.text.clone())
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let mut pending_cell_templates: Vec<(UiTemplateNode, [f32; 4], [f32; 4])> = Vec::new();
            let mut vis_cell_rect: Option<[f32; 4]> = None;
            for cell in &row.cells {
                let col_id = col_ids
                    .get(cell.col_index)
                    .map(String::as_str)
                    .unwrap_or("");
                let is_vis_col =
                    vis_col_index == Some(cell.col_index) || cell.text.starts_with("@vis:");
                let cell_tpl = if !is_vis_col && !cell_templates.is_empty() {
                    cell_templates
                        .get(&col_id.to_ascii_lowercase())
                        .or_else(|| cell_templates.get("*"))
                } else {
                    None
                };
                if cell.text.is_empty() && cell_tpl.is_none() {
                    continue;
                }
                let cell_clip = intersect_rects(
                    body_clip,
                    [
                        cell.rect[0],
                        cell.rect[1],
                        cell.rect[0] + cell.rect[2],
                        cell.rect[1] + cell.rect[3],
                    ],
                );
                if let Some(tpl) = cell_tpl {
                    if let Some(inst) = widget_templates::instantiate_cell_template(
                        tpl,
                        &ctx.node_id,
                        &grid_key,
                        row,
                        cell,
                        col_id,
                        &col_values,
                        row_meta.as_ref(),
                    ) {
                        pending_cell_templates.push((inst, cell.rect, cell_clip));
                    }
                    continue;
                }
                if is_vis_col {
                    vis_cell_rect = Some(cell.rect);
                    let visible = cell.text != "@vis:0" && cell.text != "false" && cell.text != "0";
                    let eye_key = if visible {
                        "gd_ico_eye_open"
                    } else {
                        "gd_ico_eye_closed"
                    };
                    let tint = if visible {
                        if dark {
                            [0.88, 0.88, 0.88, 1.0]
                        } else {
                            [0.22, 0.22, 0.22, 0.92]
                        }
                    } else if dark {
                        [0.42, 0.42, 0.42, 0.55]
                    } else {
                        [0.52, 0.52, 0.52, 0.55]
                    };
                    if let Some(entry) = self
                        .dynamic_atlas
                        .get_and_touch(eye_key, self.frame_counter)
                    {
                        let ico_sz = 15.0f32;
                        let ix = cell.rect[0] + ((cell.rect[2] - ico_sz) * 0.5).max(0.0);
                        let iy = cell.rect[1] + ((cell.rect[3] - ico_sz) * 0.5).max(0.0);
                        let first_q = packet.atlas_quads.len() as u32;
                        packet.atlas_quads.push(UiAtlasQuadInstance {
                            rect: [ix, iy, ico_sz, ico_sz],
                            uv: entry.uv,
                            tint,
                            radii: [0.0; 4],
                            border_color: [0.0; 4],
                            params: [0.0, ctx.style.opacity, 0.0, 0.0],
                            clip_rect: cell_clip,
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
                            _ => packet.commands.push(UiPassCommand::DrawDynamicAtlasRange {
                                first: first_q,
                                count: 1,
                                blend_mode: ctx.style.blend_mode,
                                stencil,
                            }),
                        }
                        continue;
                    }
                }

                let (raw_txt, cell_col) = if is_vis_col {
                    let visible = cell.text != "@vis:0" && cell.text != "false" && cell.text != "0";
                    let g = if visible { "◉" } else { "○" };
                    let c = if visible {
                        if dark {
                            [0.75, 0.75, 0.75, 0.90]
                        } else {
                            [0.25, 0.25, 0.25, 0.90]
                        }
                    } else if dark {
                        [0.38, 0.38, 0.38, 0.65]
                    } else {
                        [0.55, 0.55, 0.55, 0.65]
                    };
                    (g.to_string(), c)
                } else if cell.col_index > 0 {
                    (cell.text.clone(), theme.text_secondary)
                } else {
                    let c = if ctx.style.color[3] > 0.05 {
                        ctx.style.color
                    } else {
                        theme.text_primary
                    };
                    (cell.text.clone(), c)
                };

                // Extract leading disclosure arrow ("▾ " / "▸ " / "  ") and optional "@ico:<key>:" prefix
                let (arrow_prefix, after_arrow) = if let Some(rest) = raw_txt.strip_prefix("▾ ") {
                    ("▾", rest)
                } else if let Some(rest) = raw_txt.strip_prefix("▸ ") {
                    ("▸", rest)
                } else if let Some(rest) = raw_txt.strip_prefix("  ") {
                    ("", rest)
                } else {
                    ("", raw_txt.as_str())
                };
                let (icon_key_opt, display_txt) =
                    if let Some(rest) = after_arrow.strip_prefix("@ico:") {
                        if let Some((k, tail)) = rest.split_once(':') {
                            (Some(k.to_string()), tail.to_string())
                        } else {
                            (None, after_arrow.to_string())
                        }
                    } else {
                        (None, raw_txt.clone())
                    };

                let mut text_x = cell.rect[0];
                if icon_key_opt.is_some() && !is_vis_col {
                    // Render disclosure glyph cleanly in fixed 14px slot
                    if !arrow_prefix.is_empty() {
                        let arrow_key = if arrow_prefix == "▾" {
                            "gd_ico_arrow_down"
                        } else {
                            "gd_ico_arrow_right"
                        };
                        if let Some(a_entry) = self
                            .dynamic_atlas
                            .get_and_touch(arrow_key, self.frame_counter)
                        {
                            let asz = 10.0f32;
                            let ax = text_x + 2.0;
                            let ay = cell.rect[1] + ((cell.rect[3] - asz) * 0.5).max(0.0);
                            let first_q = packet.atlas_quads.len() as u32;
                            packet.atlas_quads.push(UiAtlasQuadInstance {
                                rect: [ax, ay, asz, asz],
                                uv: a_entry.uv,
                                tint: if dark {
                                    [0.65, 0.65, 0.65, 0.90]
                                } else {
                                    [0.35, 0.35, 0.35, 0.90]
                                },
                                radii: [0.0; 4],
                                border_color: [0.0; 4],
                                params: [0.0, ctx.style.opacity, 0.0, 0.0],
                                clip_rect: cell_clip,
                                transform: world_xf.cols,
                            });
                            match packet.commands.last_mut() {
                                Some(UiPassCommand::DrawDynamicAtlasRange {
                                    count,
                                    blend_mode,
                                    stencil: prev_st,
                                    ..
                                }) if *blend_mode == ctx.style.blend_mode
                                    && *prev_st == stencil =>
                                {
                                    *count += 1;
                                }
                                _ => packet.commands.push(UiPassCommand::DrawDynamicAtlasRange {
                                    first: first_q,
                                    count: 1,
                                    blend_mode: ctx.style.blend_mode,
                                    stencil,
                                }),
                            }
                        }
                    }
                    if cell.col_index == 0 {
                        text_x += 16.5;
                    }
                    if let Some(ref ik) = icon_key_opt {
                        if let Some(entry) =
                            self.dynamic_atlas.get_and_touch(ik, self.frame_counter)
                        {
                            let isz = 14.0f32;
                            let ix = if cell.col_index == 0 {
                                text_x
                            } else {
                                cell.rect[0] + ((cell.rect[2] - isz) * 0.5).max(0.0) + 4.4
                            };
                            let icon_clip = if cell.col_index == 0 {
                                cell_clip
                            } else {
                                intersect_rects(
                                    body_clip,
                                    [
                                        cell.rect[0],
                                        cell.rect[1],
                                        cell.rect[0] + cell.rect[2] + 6.0,
                                        cell.rect[1] + cell.rect[3],
                                    ],
                                )
                            };
                            let iy = cell.rect[1] + ((cell.rect[3] - isz) * 0.5).max(0.0);
                            let tint = if ik.starts_with("gd_ico_col_") {
                                [1.0, 1.0, 1.0, 1.0]
                            } else {
                                cell_col
                            };
                            let first_q = packet.atlas_quads.len() as u32;
                            packet.atlas_quads.push(UiAtlasQuadInstance {
                                rect: [ix, iy, isz, isz],
                                uv: entry.uv,
                                tint,
                                radii: [0.0; 4],
                                border_color: [0.0; 4],
                                params: [0.0, ctx.style.opacity, 0.0, 0.0],
                                clip_rect: icon_clip,
                                transform: world_xf.cols,
                            });
                            match packet.commands.last_mut() {
                                Some(UiPassCommand::DrawDynamicAtlasRange {
                                    count,
                                    blend_mode,
                                    stencil: prev_st,
                                    ..
                                }) if *blend_mode == ctx.style.blend_mode
                                    && *prev_st == stencil =>
                                {
                                    *count += 1;
                                }
                                _ => packet.commands.push(UiPassCommand::DrawDynamicAtlasRange {
                                    first: first_q,
                                    count: 1,
                                    blend_mode: ctx.style.blend_mode,
                                    stencil,
                                }),
                            }
                            text_x += 21.3;
                        }
                    }
                }

                let cell_fs = if cell.col_index > 0 && !is_vis_col {
                    (fs - 1.0).max(10.0)
                } else {
                    fs
                };
                let laid = layout_rich_text_v2(
                    &mut self.atlas,
                    &mut self.coverage_atlas,
                    Some(&mut self.sdf_r8_atlas),
                    &display_txt,
                    None,
                    cell_col,
                    cell_fs,
                    1.2,
                    ctx.style.font_family,
                    400,
                    0.0,
                    0.0,
                    if is_vis_col { "center" } else { "left" },
                    ctx.style.rtl,
                    self.dpi_scale,
                    allow_cov,
                    ctx.style.font_render,
                    [0.0; 4],
                    0.0,
                    false,
                    self.time_s,
                    None,
                );
                Self::push_positioned_glyphs(
                    packet,
                    &laid.glyphs,
                    text_x,
                    cell.rect[1] + ((cell.rect[3] - laid.height).max(0.0) * 0.5),
                    cell_clip,
                    world_xf.cols,
                    self.dpi_scale,
                    stencil,
                );
            }

            let rid = format!("{}_node_{}", ctx.node_id, row.node_id);
            let rcmd = format!(
                "ui.treegrid.select:{}:{}:{}",
                grid_key, row.node_id, row.semantic_id
            );
            let raw_lbl = row
                .cells
                .first()
                .map(|c| c.text.trim().to_string())
                .unwrap_or_else(|| row.semantic_id.clone());
            let primary_lbl = if let Some(rest) = raw_lbl.strip_prefix("@ico:") {
                rest.split_once(':')
                    .map(|(_, t)| t.to_string())
                    .unwrap_or(raw_lbl)
            } else {
                raw_lbl
            };
            let rinfo = ComputedNodeInfo {
                id: rid.clone(),
                tag: "TreeRow".into(),
                rect: row.row_rect,
                hot_rect: row.row_rect,
                clip_rect: body_clip,
                world_transform: world_xf.cols,
                pointer_events: true,

                on_click: Some(rcmd),
                hit_contour: Vec::new(),
                is_retainer: false,
                retainer_redrawn: false,
                color_rgba: row_bg,
                text: Some(primary_lbl.clone()),
                guide_id: format!("{}.node.{}", ctx.node_id, row.semantic_id),
                guide_i18n_key: None,
                text_en: Some(row.semantic_id.clone()),
                reveal_chain: None,
                stable_ref: rid.clone(),
                is_popup_or_menu: false,
                resolved_asset: None,
                text_fit_applied: None,
                layout_rect: None,
            };
            self.push_synthesized_node(packet, rinfo.clone());
            self.push_synthesized_hit(rinfo, UiComputedStyle::default(), false);
            for (inst, crect, cclip) in pending_cell_templates {
                self.emit_embedded_template_in_rect(
                    &inst,
                    &ctx.node_id,
                    crect[2],
                    crect[3],
                    crect[0],
                    crect[1],
                    cclip,
                    *world_xf,
                    stencil,
                    packet,
                );
            }

            // Visibility toggle hit entry AFTER row hit entry so clicking eye icon toggles visibility!
            if let Some(vrect) = vis_cell_rect {
                let vid = format!("{}_vis_{}", ctx.node_id, row.node_id);
                let vcmd = format!(
                    "ui.treegrid.vis:{}:{}:{}",
                    grid_key, row.node_id, row.semantic_id
                );
                let vinfo = ComputedNodeInfo {
                    id: vid.clone(),
                    tag: "TreeVisToggle".into(),
                    rect: vrect,
                    hot_rect: vrect,
                    clip_rect: body_clip,
                    world_transform: world_xf.cols,
                    pointer_events: true,
                    on_click: Some(vcmd),
                    hit_contour: Vec::new(),
                    is_retainer: false,
                    retainer_redrawn: false,
                    color_rgba: [0.0; 4],
                    text: None,
                    guide_id: format!("{}.vis.{}", ctx.node_id, row.semantic_id),
                    guide_i18n_key: None,
                    text_en: None,
                    reveal_chain: None,
                    stable_ref: vid,
                    is_popup_or_menu: false,
                    resolved_asset: None,
                    text_fit_applied: None,
                    layout_rect: None,
                };
                self.push_synthesized_node(packet, vinfo.clone());
                self.push_synthesized_hit(vinfo, UiComputedStyle::default(), true);
            }

            // Disclosure arrow hit entry AFTER row hit entry so clicking the indent arrow toggles expand/collapse!
            if let Some(arect) = row.arrow_rect {
                let aid = format!("{}_arrow_{}", ctx.node_id, row.node_id);
                let acmd = format!("ui.treegrid.toggle:{}:{}", grid_key, row.node_id);
                let ainfo = ComputedNodeInfo {
                    id: aid.clone(),
                    tag: "TreeDisclosureArrow".into(),
                    rect: arect,
                    hot_rect: arect,
                    clip_rect: body_clip,
                    world_transform: world_xf.cols,
                    pointer_events: true,

                    on_click: Some(acmd),
                    hit_contour: Vec::new(),
                    is_retainer: false,
                    retainer_redrawn: false,
                    color_rgba: [0.0; 4],
                    text: Some(if row.expanded {
                        "▾".into()
                    } else {
                        "▸".into()
                    }),
                    guide_id: format!("{}.toggle.{}", ctx.node_id, row.semantic_id),
                    guide_i18n_key: None,
                    text_en: None,
                    reveal_chain: None,
                    stable_ref: aid,
                    is_popup_or_menu: false,
                    resolved_asset: None,
                    text_fit_applied: None,
                    layout_rect: None,
                };
                self.push_synthesized_node(packet, ainfo.clone());
                self.push_synthesized_hit(ainfo, UiComputedStyle::default(), true);
            }

            let mut actions = vec!["focus".to_string(), "click".to_string()];
            if row.has_children {
                actions.push(if row.expanded {
                    "collapse".to_string()
                } else {
                    "expand".to_string()
                });
            }
            let rbounds = transform_rect_bounds(world_xf, row.row_rect);
            let secondary_val = if row.cells.len() > 1 {
                Some(
                    row.cells[1..]
                        .iter()
                        .map(|c| c.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" | "),
                )
            } else {
                None
            };
            let r_phys = scale_rect(rbounds, eff_scale);
            let is_row_focused = self.focused_id.as_deref()
                == Some(format!("{}_node_{}", ctx.node_id, row.node_id).as_str());
            self.push_accessibility_child(
                packet,
                Some(ctx.node_id.as_str()),
                AccessibilityNode {
                    node_id: stable_accessibility_node_id(&rid),
                    dom_id: rid.clone(),
                    role: AccessibilityRole::TreeItem,
                    name: primary_lbl.clone(),
                    value: secondary_val,
                    description: None,
                    bounds_px: r_phys,
                    focusable: true,
                    focused: is_row_focused,
                    disabled: false,
                    checked: None,
                    numeric_value: None,
                    numeric_min: None,
                    numeric_max: None,
                    parent_id: Some(stable_accessibility_node_id(&ctx.node_id)),
                    children_ids: Vec::new(),
                    id: rid.into(),
                    guide_id: format!("{}.node.{}", ctx.node_id, row.semantic_id).into(),
                    stable_ref: format!("tg_{}", row.node_id).into(),
                    parent_dom_id: Some(ctx.node_id.as_str().into()),
                    children_dom_ids: Vec::new(),
                    label: primary_lbl.into(),
                    expanded: if row.has_children {
                        Some(row.expanded)
                    } else {
                        None
                    },
                    selected: Some(row.selected),
                    actions,
                    bounds: rbounds,
                    physical_bounds: r_phys,
                },
            );
        }

        // Drop target visual indicator line / highlight (`above` / `inside` / `below`)
        if let Some((drop_nid, drop_mode)) = self
            .tree_grids
            .get(&grid_key)
            .and_then(|g| g.active_drop_target)
        {
            if let Some(drow) = win.rows.iter().find(|r| r.node_id == drop_nid) {
                let line_col = [0.0, 0.94, 1.0, 0.95];
                match drop_mode {
                    crate::tree_data_grid::TreeDropMode::Above => {
                        Self::push_solid_sdf_quad(
                            packet,
                            [drow.row_rect[0], drow.row_rect[1], drow.row_rect[2], 2.0],
                            [1.0; 4],
                            line_col,
                            body_clip,
                            world_xf.cols,
                            stencil,
                        );
                    }
                    crate::tree_data_grid::TreeDropMode::Below => {
                        Self::push_solid_sdf_quad(
                            packet,
                            [
                                drow.row_rect[0],
                                drow.row_rect[1] + drow.row_rect[3] - 2.0,
                                drow.row_rect[2],
                                2.0,
                            ],
                            [1.0; 4],
                            line_col,
                            body_clip,
                            world_xf.cols,
                            stencil,
                        );
                    }
                    crate::tree_data_grid::TreeDropMode::Inside => {
                        Self::push_solid_sdf_quad(
                            packet,
                            drow.row_rect,
                            [4.0; 4],
                            [0.0, 0.94, 1.0, 0.18],
                            body_clip,
                            world_xf.cols,
                            stencil,
                        );
                    }
                }
            }
        }

        // Proportional vertical scrollbar for TreeDataGrid
        let body_h = (rect[3] - (body_top - rect[1])).max(16.0);
        if win.total_content_height > body_h + 1.0 {
            self.emit_scrollbars_for_node(
                &ctx.node_id,
                [rect[0], body_top, rect[2], body_h],
                rect[2],
                win.total_content_height,
                grid_clip,
                world_xf,
                stencil,
                packet,
            );
        }
    }
}

/// `UI2-05`: Procedural `<VectorMesh>` vertex-colored radar chart / polygon widget
/// with ZERO texture sampling, analytical AA border stroke, concentric spiderweb grid, and HDR vertex glow dots!
pub(super) fn emit_vector_mesh_node(
    ctx: &LayoutNodeContext,
    vm: &UiViewModel,
    rect: [f32; 4],
    clip_rect: [f32; 4],
    world_transform: [[f32; 4]; 4],
    stencil: UiStencilState,
    packet: &mut UiRenderPacket,
) {
    let [rx, ry, rw, rh] = rect;
    if !rx.is_finite()
        || !ry.is_finite()
        || !rw.is_finite()
        || !rh.is_finite()
        || rw <= 0.0
        || rh <= 0.0
    {
        return;
    }
    let cx = rx + rw * 0.5;
    let cy = ry + rh * 0.5;
    let radius = (rw.min(rh) * 0.44).max(8.0);
    let kind = ctx
        .attrs
        .get("kind")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "radar".to_string());

    let fill_col = ctx
        .attrs
        .get("fill-color")
        .and_then(|s| parse_css_color(s))
        .unwrap_or([0.36, 0.78, 0.96, 0.34]);
    let center_col = ctx
        .attrs
        .get("center-color")
        .and_then(|s| parse_css_color(s))
        .unwrap_or([0.90, 0.71, 0.40, 0.56]);
    let stroke_col = ctx
        .attrs
        .get("stroke-color")
        .and_then(|s| parse_css_color(s))
        .unwrap_or([0.90, 0.71, 0.40, 0.98]);
    let grid_col = ctx
        .attrs
        .get("grid-color")
        .and_then(|s| parse_css_color(s))
        .unwrap_or([0.85, 0.90, 0.98, 0.18]);
    let dot_col = ctx
        .attrs
        .get("vertex-dot-color")
        .and_then(|s| parse_css_color(s))
        .unwrap_or([1.0, 0.93, 0.76, 1.0]);
    let stroke_w = ctx
        .attrs
        .get("stroke-width")
        .and_then(|s| s.trim().trim_end_matches("px").parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(2.2)
        .clamp(0.8, 64.0);
    let dot_r = ctx
        .attrs
        .get("vertex-dot-radius")
        .and_then(|s| s.trim().trim_end_matches("px").parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(4.2)
        .clamp(0.0, 64.0);
    let grid_rings = ctx
        .attrs
        .get("grid-rings")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(4)
        .min(8);
    let default_emissive = if ctx.style.emissive.is_finite() {
        ctx.style.emissive.max(1.65)
    } else {
        1.65
    };
    let emissive = ctx
        .attrs
        .get("emissive")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default_emissive)
        .clamp(0.0, 100.0);

    let push_aa_seg = |verts: &mut Vec<UiVectorVertex>,
                       a: [f32; 2],
                       b: [f32; 2],
                       half_t: f32,
                       aa_t: f32,
                       col: [f32; 4],
                       em: f32| {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-4 {
            return;
        }
        let nx = -dy / len;
        let ny = dx / len;
        let mk = |pt: [f32; 2], off: f32, ea: f32| UiVectorVertex {
            pos: [pt[0] + nx * off, pt[1] + ny * off],
            uv: [0.5, 0.5],
            color: col,
            edge_alpha: ea,
            emissive: em,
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
        verts.extend_from_slice(&[
            a_in_l, b_in_l, b_in_r, a_in_l, b_in_r, a_in_r, a_out_l, b_out_l, b_in_l, a_out_l,
            b_in_l, a_in_l, a_in_r, b_in_r, b_out_r, a_in_r, b_out_r, a_out_r,
        ]);
    };

    let push_aa_disc =
        |verts: &mut Vec<UiVectorVertex>, center: [f32; 2], r: f32, col: [f32; 4], em: f32| {
            let segs = 16usize;
            let aa = 1.15f32;
            let c_v = UiVectorVertex {
                pos: center,
                uv: [0.5, 0.5],
                color: col,
                edge_alpha: 1.0,
                emissive: em,
                material_id: 0.0,
                _pad: 0.0,
            };
            for s in 0..segs {
                let a0 = (s as f32 / segs as f32) * std::f32::consts::TAU;
                let a1 = ((s + 1) as f32 / segs as f32) * std::f32::consts::TAU;
                let i0 = UiVectorVertex {
                    pos: [center[0] + a0.cos() * r, center[1] + a0.sin() * r],
                    uv: [0.5, 0.5],
                    color: col,
                    edge_alpha: 1.0,
                    emissive: em,
                    material_id: 0.0,
                    _pad: 0.0,
                };
                let i1 = UiVectorVertex {
                    pos: [center[0] + a1.cos() * r, center[1] + a1.sin() * r],
                    uv: [0.5, 0.5],
                    color: col,
                    edge_alpha: 1.0,
                    emissive: em,
                    material_id: 0.0,
                    _pad: 0.0,
                };
                let o0 = UiVectorVertex {
                    pos: [
                        center[0] + a0.cos() * (r + aa),
                        center[1] + a0.sin() * (r + aa),
                    ],
                    uv: [0.5, 0.5],
                    color: col,
                    edge_alpha: 0.0,
                    emissive: em,
                    material_id: 0.0,
                    _pad: 0.0,
                };
                let o1 = UiVectorVertex {
                    pos: [
                        center[0] + a1.cos() * (r + aa),
                        center[1] + a1.sin() * (r + aa),
                    ],
                    uv: [0.5, 0.5],
                    color: col,
                    edge_alpha: 0.0,
                    emissive: em,
                    material_id: 0.0,
                    _pad: 0.0,
                };
                verts.extend_from_slice(&[c_v, i0, i1, i0, o0, o1, i0, o1, i1]);
            }
        };

    let v_base = packet.vector_vertices.len() as u32;

    if kind == "particles" {
        let raw_particles = ctx
            .attrs
            .get("source")
            .and_then(|s| vm.strings.get(s.trim()).cloned())
            .or_else(|| ctx.attrs.get("particles").map(|s| vm.interpolate_text(s)))
            .unwrap_or_default();

        // 1. Subtle 4x4 grid inside simulation viewport
        for gi in 1..4 {
            let frac = gi as f32 / 4.0;
            let gx = rx + rw * frac;
            let gy = ry + rh * frac;
            push_aa_seg(
                &mut packet.vector_vertices,
                [gx, ry + 4.0],
                [gx, ry + rh - 4.0],
                0.45,
                0.7,
                grid_col,
                0.0,
            );
            push_aa_seg(
                &mut packet.vector_vertices,
                [rx + 4.0, gy],
                [rx + rw - 4.0, gy],
                0.45,
                0.7,
                grid_col,
                0.0,
            );
        }

        // 2. Depth collision floor plane line (normalized Y in 0..1, top=0, bottom=1)
        if let Some(fy) = ctx
            .attrs
            .get("floor-y")
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
        {
            let floor_py = ry + fy.clamp(0.05, 0.98) * rh;
            let floor_col = [stroke_col[0], stroke_col[1], stroke_col[2], 0.45];
            push_aa_seg(
                &mut packet.vector_vertices,
                [rx + 8.0, floor_py],
                [rx + rw - 8.0, floor_py],
                0.75,
                0.85,
                floor_col,
                0.0,
            );
        }

        // 3. Emitter origin marker
        if let Some(em_raw) = ctx.attrs.get("emitter") {
            let mut it = em_raw.split(',').map(|s| s.trim().parse::<f32>().ok());
            if let (Some(Some(ex)), Some(Some(ey))) = (it.next(), it.next()) {
                if ex.is_finite() && ey.is_finite() {
                    let ep = [rx + ex.clamp(0.0, 1.0) * rw, ry + ey.clamp(0.0, 1.0) * rh];
                    push_aa_disc(
                        &mut packet.vector_vertices,
                        ep,
                        7.5,
                        [stroke_col[0], stroke_col[1], stroke_col[2], 0.25],
                        emissive * 0.8,
                    );
                    push_aa_disc(&mut packet.vector_vertices, ep, 3.5, dot_col, emissive);
                }
            }
        }

        // 4. Particles: `x,y,radius_px,hexColor,alpha;...`
        for tok in raw_particles
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let cols: Vec<&str> = tok.split(',').map(str::trim).collect();
            if cols.len() < 2 {
                continue;
            }
            let (Ok(nx), Ok(ny)) = (cols[0].parse::<f32>(), cols[1].parse::<f32>()) else {
                continue;
            };
            if !nx.is_finite()
                || !ny.is_finite()
                || !(0.0..=1.0).contains(&nx)
                || !(0.0..=1.0).contains(&ny)
            {
                continue;
            }
            let pr = cols
                .get(2)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(3.2)
                .clamp(1.2, 24.0);
            let mut pcol = cols
                .get(3)
                .and_then(|s| parse_css_color(s))
                .unwrap_or(stroke_col);
            let fallback_alpha = if pcol[3].is_finite() { pcol[3] } else { 1.0 };
            let alpha = cols
                .get(4)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(fallback_alpha)
                .clamp(0.05, 1.0);
            pcol[3] = alpha;
            let pos = [rx + nx * rw, ry + ny * rh];
            let halo_col = [pcol[0], pcol[1], pcol[2], (alpha * 0.28).clamp(0.03, 0.45)];
            push_aa_disc(
                &mut packet.vector_vertices,
                pos,
                pr * 1.85,
                halo_col,
                emissive * 0.75,
            );
            push_aa_disc(&mut packet.vector_vertices, pos, pr, pcol, emissive);
        }
    } else if kind == "curve" {
        let pts_raw = ctx
            .attrs
            .get("source")
            .and_then(|s| vm.strings.get(s.trim()).cloned())
            .or_else(|| ctx.attrs.get("points").map(|s| vm.interpolate_text(s)))
            .unwrap_or_default();

        // 1. Coordinate grid lines
        for gi in 1..4 {
            let frac = gi as f32 / 4.0;
            let gx = rx + rw * frac;
            let gy = ry + rh * frac;
            push_aa_seg(
                &mut packet.vector_vertices,
                [gx, ry + 4.0],
                [gx, ry + rh - 4.0],
                0.45,
                0.7,
                grid_col,
                0.0,
            );
            push_aa_seg(
                &mut packet.vector_vertices,
                [rx + 4.0, gy],
                [rx + rw - 4.0, gy],
                0.45,
                0.7,
                grid_col,
                0.0,
            );
        }

        let pad_x = 8.0f32.min(rw * 0.08);
        let pad_y = 8.0f32.min(rh * 0.10);
        let plot_w = (rw - pad_x * 2.0).max(4.0);
        let plot_h = (rh - pad_y * 2.0).max(4.0);
        let base_y = ry + pad_y + plot_h;

        let pts: Vec<[f32; 2]> = pts_raw
            .split(';')
            .filter_map(|pair| {
                let mut it = pair.split(',').map(|s| s.trim().parse::<f32>().ok());
                let t = it.next()??;
                let v = it.next()??;
                if !t.is_finite() || !v.is_finite() {
                    return None;
                }
                let t = t.clamp(0.0, 1.0);
                let v = v.clamp(0.0, 1.0);
                Some([rx + pad_x + t * plot_w, ry + pad_y + (1.0 - v) * plot_h])
            })
            .collect();

        if pts.len() >= 2 {
            let bot_col = [
                center_col[0],
                center_col[1],
                center_col[2],
                (center_col[3] * 0.35).min(0.25),
            ];
            for w_pts in pts.windows(2) {
                let a = w_pts[0];
                let b = w_pts[1];
                let ab = [a[0], base_y];
                let bb = [b[0], base_y];
                let va = UiVectorVertex {
                    pos: a,
                    uv: [0.5, 0.0],
                    color: fill_col,
                    edge_alpha: 1.0,
                    emissive: 0.0,
                    material_id: 0.0,
                    _pad: 0.0,
                };
                let vb = UiVectorVertex {
                    pos: b,
                    uv: [0.5, 0.0],
                    color: fill_col,
                    edge_alpha: 1.0,
                    emissive: 0.0,
                    material_id: 0.0,
                    _pad: 0.0,
                };
                let vab = UiVectorVertex {
                    pos: ab,
                    uv: [0.5, 1.0],
                    color: bot_col,
                    edge_alpha: 1.0,
                    emissive: 0.0,
                    material_id: 0.0,
                    _pad: 0.0,
                };
                let vbb = UiVectorVertex {
                    pos: bb,
                    uv: [0.5, 1.0],
                    color: bot_col,
                    edge_alpha: 1.0,
                    emissive: 0.0,
                    material_id: 0.0,
                    _pad: 0.0,
                };
                packet
                    .vector_vertices
                    .extend_from_slice(&[va, vb, vbb, va, vbb, vab]);
            }
            for w_pts in pts.windows(2) {
                push_aa_seg(
                    &mut packet.vector_vertices,
                    w_pts[0],
                    w_pts[1],
                    stroke_w * 0.5,
                    1.0,
                    stroke_col,
                    emissive,
                );
            }
            if dot_r > 0.5 {
                for &pt in &pts {
                    push_aa_disc(
                        &mut packet.vector_vertices,
                        pt,
                        dot_r * 1.45,
                        [stroke_col[0], stroke_col[1], stroke_col[2], 0.32],
                        emissive,
                    );
                    push_aa_disc(
                        &mut packet.vector_vertices,
                        pt,
                        dot_r * 0.85,
                        dot_col,
                        emissive * 1.2,
                    );
                }
            }
        }
    } else if kind == "polygon" {
        if let Some(pts_raw) = ctx.attrs.get("points") {
            let pts: Vec<[f32; 2]> = pts_raw
                .split(';')
                .filter_map(|pair| {
                    let mut it = pair.split(',').map(|s| s.trim().parse::<f32>().ok());
                    let x = it.next()??;
                    let y = it.next()??;
                    if !x.is_finite() || !y.is_finite() {
                        return None;
                    }
                    Some([rx + x * rw, ry + y * rh])
                })
                .collect();
            if pts.len() >= 3 {
                let mut pc = [0.0f32; 2];
                for p in &pts {
                    pc[0] += p[0];
                    pc[1] += p[1];
                }
                pc[0] /= pts.len() as f32;
                pc[1] /= pts.len() as f32;
                let cv = UiVectorVertex {
                    pos: pc,
                    uv: [0.5, 0.5],
                    color: center_col,
                    edge_alpha: 1.0,
                    emissive: 0.0,
                    material_id: 0.0,
                    _pad: 0.0,
                };
                for i in 0..pts.len() {
                    let a = pts[i];
                    let b = pts[(i + 1) % pts.len()];
                    let va = UiVectorVertex {
                        pos: a,
                        uv: [(a[0] - rx) / rw.max(1.0), (a[1] - ry) / rh.max(1.0)],
                        color: fill_col,
                        edge_alpha: 1.0,
                        emissive: 0.0,
                        material_id: 0.0,
                        _pad: 0.0,
                    };
                    let vb = UiVectorVertex {
                        pos: b,
                        uv: [(b[0] - rx) / rw.max(1.0), (b[1] - ry) / rh.max(1.0)],
                        color: fill_col,
                        edge_alpha: 1.0,
                        emissive: 0.0,
                        material_id: 0.0,
                        _pad: 0.0,
                    };
                    packet.vector_vertices.extend_from_slice(&[cv, va, vb]);
                }
                for i in 0..pts.len() {
                    push_aa_seg(
                        &mut packet.vector_vertices,
                        pts[i],
                        pts[(i + 1) % pts.len()],
                        stroke_w * 0.5,
                        1.1,
                        stroke_col,
                        emissive,
                    );
                }
            }
        }
    } else if kind == "canvas" {
        let resolve_vm_or_attr = |src_attr: &str, inline_attr: &str| -> String {
            ctx.attrs
                .get(src_attr)
                .and_then(|s| vm.strings.get(s.trim()).cloned())
                .or_else(|| ctx.attrs.get(inline_attr).map(|s| vm.interpolate_text(s)))
                .unwrap_or_default()
        };

        // Optional 4x4 background coordinate grid
        let show_grid = ctx
            .attrs
            .get("grid")
            .map(|s| {
                !matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "false" | "0" | "off"
                )
            })
            .unwrap_or(true);
        if show_grid {
            for gi in 1..4 {
                let frac = gi as f32 / 4.0;
                let gx = rx + rw * frac;
                let gy = ry + rh * frac;
                push_aa_seg(
                    &mut packet.vector_vertices,
                    [gx, ry + 4.0],
                    [gx, ry + rh - 4.0],
                    0.45,
                    0.7,
                    grid_col,
                    0.0,
                );
                push_aa_seg(
                    &mut packet.vector_vertices,
                    [rx + 4.0, gy],
                    [rx + rw - 4.0, gy],
                    0.45,
                    0.7,
                    grid_col,
                    0.0,
                );
            }
        }

        let tris_raw = resolve_vm_or_attr("tris-source", "tris");
        for tok in tris_raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let cols: Vec<&str> = tok.split(',').map(str::trim).collect();
            if cols.len() < 6 {
                continue;
            }
            let (Ok(x0), Ok(y0), Ok(x1), Ok(y1), Ok(x2), Ok(y2)) = (
                cols[0].parse::<f32>(),
                cols[1].parse::<f32>(),
                cols[2].parse::<f32>(),
                cols[3].parse::<f32>(),
                cols[4].parse::<f32>(),
                cols[5].parse::<f32>(),
            ) else {
                continue;
            };
            if ![x0, y0, x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
                continue;
            }
            let mut tcol = cols
                .get(6)
                .and_then(|s| parse_css_color(s))
                .unwrap_or(fill_col);
            if let Some(a) = cols
                .get(7)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite())
            {
                tcol[3] = a.clamp(0.02, 1.0);
            }
            let mk_v = |nx: f32, ny: f32| UiVectorVertex {
                pos: [rx + nx.clamp(0.0, 1.0) * rw, ry + ny.clamp(0.0, 1.0) * rh],
                uv: [nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0)],
                color: tcol,
                edge_alpha: 1.0,
                emissive: 0.0,
                material_id: 0.0,
                _pad: 0.0,
            };
            packet
                .vector_vertices
                .extend_from_slice(&[mk_v(x0, y0), mk_v(x1, y1), mk_v(x2, y2)]);
        }

        let segs_raw = {
            let s = resolve_vm_or_attr("segs-source", "segs");
            if s.is_empty() {
                resolve_vm_or_attr("source", "segs")
            } else {
                s
            }
        };
        for tok in segs_raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let cols: Vec<&str> = tok.split(',').map(str::trim).collect();
            if cols.len() < 4 {
                continue;
            }
            let (Ok(x0), Ok(y0), Ok(x1), Ok(y1)) = (
                cols[0].parse::<f32>(),
                cols[1].parse::<f32>(),
                cols[2].parse::<f32>(),
                cols[3].parse::<f32>(),
            ) else {
                continue;
            };
            if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
                continue;
            }
            let sw = cols
                .get(4)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(stroke_w)
                .clamp(0.5, 24.0);
            let mut scol = cols
                .get(5)
                .and_then(|s| parse_css_color(s))
                .unwrap_or(stroke_col);
            if let Some(a) = cols
                .get(6)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite())
            {
                scol[3] = a.clamp(0.02, 1.0);
            }
            let p0 = [rx + x0.clamp(0.0, 1.0) * rw, ry + y0.clamp(0.0, 1.0) * rh];
            let p1 = [rx + x1.clamp(0.0, 1.0) * rw, ry + y1.clamp(0.0, 1.0) * rh];
            push_aa_seg(
                &mut packet.vector_vertices,
                p0,
                p1,
                sw * 0.5,
                1.0,
                scol,
                emissive * 0.35,
            );
        }

        let dots_raw = resolve_vm_or_attr("dots-source", "dots");
        for tok in dots_raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let cols: Vec<&str> = tok.split(',').map(str::trim).collect();
            if cols.len() < 2 {
                continue;
            }
            let (Ok(nx), Ok(ny)) = (cols[0].parse::<f32>(), cols[1].parse::<f32>()) else {
                continue;
            };
            if !nx.is_finite() || !ny.is_finite() {
                continue;
            }
            let dr = cols
                .get(2)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(dot_r)
                .clamp(0.8, 24.0);
            let mut dcol = cols
                .get(3)
                .and_then(|s| parse_css_color(s))
                .unwrap_or(dot_col);
            if let Some(a) = cols
                .get(4)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite())
            {
                dcol[3] = a.clamp(0.05, 1.0);
            }
            let pos = [rx + nx.clamp(0.0, 1.0) * rw, ry + ny.clamp(0.0, 1.0) * rh];
            if emissive > 0.05 {
                push_aa_disc(
                    &mut packet.vector_vertices,
                    pos,
                    dr * 1.45,
                    [
                        dcol[0],
                        dcol[1],
                        dcol[2],
                        (dcol[3] * 0.25).clamp(0.03, 0.45),
                    ],
                    emissive * 0.5,
                );
            }
            push_aa_disc(&mut packet.vector_vertices, pos, dr, dcol, emissive);
        }
    } else {
        // Default: N-axis Radar Chart (6-axis stat radar with concentric spiderweb grid, radial fill, AA stroke & HDR dots)
        let raw_vals = ctx
            .attrs
            .get("values")
            .map(|s| vm.interpolate_text(s))
            .unwrap_or_else(|| "0.88,0.74,0.92,0.68,0.84,0.79".to_string());
        let mut vals: Vec<f32> = raw_vals
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter_map(|t| t.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.05, 1.0))
            .collect();
        if vals.len() < 3 {
            vals = vec![0.88, 0.74, 0.92, 0.68, 0.84, 0.79];
        }
        let n = vals.len();
        let angle_at = |i: usize| -> f32 {
            -std::f32::consts::FRAC_PI_2 + (i as f32 / n as f32) * std::f32::consts::TAU
        };

        // 1. Subtle background polygon fill for outermost web
        let bg_web_col = [
            grid_col[0] * 0.4,
            grid_col[1] * 0.45,
            grid_col[2] * 0.55,
            0.14,
        ];
        let bg_center = UiVectorVertex {
            pos: [cx, cy],
            uv: [0.5, 0.5],
            color: [bg_web_col[0], bg_web_col[1], bg_web_col[2], 0.22],
            edge_alpha: 1.0,
            emissive: 0.0,
            material_id: 0.0,
            _pad: 0.0,
        };
        for i in 0..n {
            let a0 = angle_at(i);
            let a1 = angle_at((i + 1) % n);
            let p0 = [cx + a0.cos() * radius, cy + a0.sin() * radius];
            let p1 = [cx + a1.cos() * radius, cy + a1.sin() * radius];
            packet.vector_vertices.extend_from_slice(&[
                bg_center,
                UiVectorVertex {
                    pos: p0,
                    uv: [0.5, 0.5],
                    color: bg_web_col,
                    edge_alpha: 1.0,
                    emissive: 0.0,
                    material_id: 0.0,
                    _pad: 0.0,
                },
                UiVectorVertex {
                    pos: p1,
                    uv: [0.5, 0.5],
                    color: bg_web_col,
                    edge_alpha: 1.0,
                    emissive: 0.0,
                    material_id: 0.0,
                    _pad: 0.0,
                },
            ]);
        }

        // 2. Concentric radar web rings + axis spokes
        for r_idx in 1..=grid_rings {
            let frac = r_idx as f32 / grid_rings.max(1) as f32;
            let rr = radius * frac;
            let ring_col = if r_idx == grid_rings {
                [
                    grid_col[0],
                    grid_col[1],
                    grid_col[2],
                    (grid_col[3] * 1.8).min(0.45),
                ]
            } else {
                grid_col
            };
            for i in 0..n {
                let a0 = angle_at(i);
                let a1 = angle_at((i + 1) % n);
                let p0 = [cx + a0.cos() * rr, cy + a0.sin() * rr];
                let p1 = [cx + a1.cos() * rr, cy + a1.sin() * rr];
                push_aa_seg(
                    &mut packet.vector_vertices,
                    p0,
                    p1,
                    0.45,
                    0.75,
                    ring_col,
                    0.0,
                );
            }
        }
        for i in 0..n {
            let a = angle_at(i);
            let p_end = [cx + a.cos() * radius, cy + a.sin() * radius];
            push_aa_seg(
                &mut packet.vector_vertices,
                [cx, cy],
                p_end,
                0.45,
                0.75,
                grid_col,
                0.0,
            );
        }

        // 3. Stat value radial vertex-colored fill polygon
        let stat_pts: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let a = angle_at(i);
                let rr = radius * vals[i];
                [cx + a.cos() * rr, cy + a.sin() * rr]
            })
            .collect();
        let center_v = UiVectorVertex {
            pos: [cx, cy],
            uv: [0.5, 0.5],
            color: center_col,
            edge_alpha: 1.0,
            emissive: 0.0,
            material_id: 0.0,
            _pad: 0.0,
        };
        for i in 0..n {
            let a = stat_pts[i];
            let b = stat_pts[(i + 1) % n];
            let va = UiVectorVertex {
                pos: a,
                uv: [(a[0] - rx) / rw.max(1.0), (a[1] - ry) / rh.max(1.0)],
                color: fill_col,
                edge_alpha: 1.0,
                emissive: 0.0,
                material_id: 0.0,
                _pad: 0.0,
            };
            let vb = UiVectorVertex {
                pos: b,
                uv: [(b[0] - rx) / rw.max(1.0), (b[1] - ry) / rh.max(1.0)],
                color: fill_col,
                edge_alpha: 1.0,
                emissive: 0.0,
                material_id: 0.0,
                _pad: 0.0,
            };
            packet
                .vector_vertices
                .extend_from_slice(&[center_v, va, vb]);
        }

        // 4. Crisp analytical AA glowing perimeter stroke ribbon
        for i in 0..n {
            push_aa_seg(
                &mut packet.vector_vertices,
                stat_pts[i],
                stat_pts[(i + 1) % n],
                stroke_w * 0.5,
                1.1,
                stroke_col,
                emissive,
            );
        }

        // 5. HDR glowing vertex accent dots (outer soft halo + crisp core)
        if dot_r > 0.5 {
            for &pt in &stat_pts {
                push_aa_disc(
                    &mut packet.vector_vertices,
                    pt,
                    dot_r * 1.75,
                    [stroke_col[0], stroke_col[1], stroke_col[2], 0.32],
                    emissive * 1.15,
                );
                push_aa_disc(
                    &mut packet.vector_vertices,
                    pt,
                    dot_r,
                    dot_col,
                    emissive * 1.35,
                );
            }
        }
    }

    let v_cnt = packet.vector_vertices.len() as u32 - v_base;
    if v_cnt > 0 {
        let bi = packet.vector_batches.len() as u32;
        packet.vector_batches.push(UiVectorBatch {
            first_vertex: v_base,
            vertex_count: v_cnt,
            clip_rect,
            material_name: ctx.style.ui_material.clone(),
            material_params: ctx.style.material_params,
            blend_additive: ctx.style.blend_mode == UiBlendMode::Additive,
            transform: world_transform,
        });
        packet.commands.push(UiPassCommand::DrawVectorBatch {
            batch_index: bi,
            stencil,
        });
    }
}

pub(super) fn parse_tree_columns_attr(
    raw: Option<&str>,
) -> Option<Vec<crate::tree_data_grid::TreeColumnSpec>> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    let mut cols = Vec::new();
    for entry in s.split([';', ',']) {
        let e = entry.trim();
        if e.is_empty() {
            continue;
        }
        let parts: Vec<&str> = e.split(':').collect();
        let id = parts[0].trim();
        let title = parts.get(1).map(|v| v.trim()).unwrap_or(id);
        let width_s = parts.get(2).map(|v| v.trim()).unwrap_or("");
        let spec = if let Some(px_s) = width_s.strip_suffix("px") {
            let w = px_s
                .trim()
                .parse::<f32>()
                .unwrap_or(64.0)
                .clamp(16.0, 600.0);
            crate::tree_data_grid::TreeColumnSpec::fixed(id, title, w)
        } else if let Some(wt_s) = width_s.strip_suffix('*') {
            let wt = wt_s.trim().parse::<f32>().unwrap_or(1.0).clamp(0.1, 16.0);
            crate::tree_data_grid::TreeColumnSpec::proportional(id, title, wt)
        } else if !width_s.is_empty() {
            if let Ok(w) = width_s.parse::<f32>() {
                crate::tree_data_grid::TreeColumnSpec::fixed(id, title, w.clamp(16.0, 600.0))
            } else {
                crate::tree_data_grid::TreeColumnSpec::proportional(id, title, 1.0)
            }
        } else if id.eq_ignore_ascii_case("vis") {
            crate::tree_data_grid::TreeColumnSpec::fixed(id, "", 24.0)
        } else {
            crate::tree_data_grid::TreeColumnSpec::proportional(id, title, 1.0)
        };
        cols.push(spec);
    }
    if cols.is_empty() { None } else { Some(cols) }
}
