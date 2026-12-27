//! Semantic subtargets of built-in canvases, read only on demand by the Dev editor.
//! Keep the renderer hit list unchanged. A child is eligible only if its actual
//! parent won the input probe, including masks, clipping and popup priority.
use super::{UniversalUiRuntime, find_template_attr};
use serde_json::{Value, json};

type Rect = [f32; 4];
fn centered(x: f32, y: f32, w: f32, h: f32) -> Rect {
    [x - w, y - h, 2.0 * w, 2.0 * h]
}
fn inside(r: Rect, [x, y]: [f32; 2]) -> bool {
    x >= r[0] && y >= r[1] && x <= r[0] + r[2] && y <= r[1] + r[3]
}

impl UniversalUiRuntime {
    pub fn observable_parts(&self, point: Option<[f32; 2]>) -> Vec<Value> {
        let mut out = Vec::new();
        let probe = point
            .and_then(|p| self.presented_point(p[0], p[1]))
            .and_then(|p| self.pointer_target(p));
        for n in &self.last_packet().nodes {
            let Some(cmd) = n.on_click.as_deref() else {
                continue;
            };
            if !cmd.contains(".hit:") || !n.pointer_events {
                continue;
            }
            let rect = n.rect;
            let [x, y, w, h] = rect;
            let p = probe
                .as_ref()
                .filter(|(_, hit, _, _)| hit.id == n.id)
                .map(|(_, _, _, local)| [x + local[0], y + local[1]]);
            let mut found = false;
            // Emit in the same priority order as pointer_down. Local keys are tuples
            // so user IDs containing delimiters are unambiguous.
            let mut part = |role: &str,
                            ids: &[&str],
                            label: &str,
                            bounds: Rect,
                            hit: bool,
                            selected: bool,
                            gesture: &str| {
                let chosen = hit && !found;
                found |= chosen;
                out.push(json!({"owner":n.id,"binding":cmd,"role":role,"ids":ids,
                    "label":label,"rect":bounds,"hit":chosen,"selected":selected,"gesture":gesture}));
            };
            if let Some(g) = cmd
                .strip_prefix("ui.graph.hit:")
                .and_then(|k| self.node_graphs.get(k))
            {
                let mm = g.minimap_rect(rect);
                part(
                    "minimap",
                    &[],
                    "",
                    mm,
                    p.is_some_and(|q| inside(mm, q)),
                    false,
                    "both",
                );
                let pin = p.and_then(|q| g.hit_pin(rect, q));
                let node = p.and_then(|q| g.hit_node(rect, q));
                let wire = p.and_then(|q| g.hit_wire(rect, q));
                for nd in &g.nodes {
                    for (output, pins) in [(true, &nd.outputs), (false, &nd.inputs)] {
                        let radius = (11.0 * g.zoom).max(8.5);
                        for port in pins {
                            if let Some(([px, py], _)) =
                                g.pin_screen_pos(rect, nd, &port.id, output)
                            {
                                part(
                                    if output { "output" } else { "input" },
                                    &[&nd.id, &port.id],
                                    &port.id,
                                    centered(px, py, radius, radius),
                                    pin.as_ref().is_some_and(|v| {
                                        v.0 == nd.id && v.1 == port.id && v.2 == output
                                    }),
                                    false,
                                    "drag",
                                );
                            }
                        }
                    }
                    part(
                        "node",
                        &[&nd.id],
                        &nd.title,
                        g.node_screen_rect(rect, nd),
                        node.as_ref() == Some(&nd.id),
                        g.is_node_selected(&nd.id),
                        "both",
                    );
                }
                for link in &g.wires {
                    let pos = |id: &str, pin: &str, output: bool| {
                        g.nodes
                            .iter()
                            .find(|v| v.id == id)
                            .and_then(|v| g.pin_screen_pos(rect, v, pin, output))
                            .map(|v| v.0)
                    };
                    if let (Some(a), Some(b)) = (
                        pos(&link.from_node, &link.from_pin, true),
                        pos(&link.to_node, &link.to_pin, false),
                    ) {
                        // Wires disconnect on click. Never infer an activation point
                        // from the bounding box of a Bézier.
                        part(
                            "wire",
                            &[&link.id],
                            &link.id,
                            [
                                a[0].min(b[0]) - 8.,
                                a[1].min(b[1]) - 8.,
                                (b[0] - a[0]).abs() + 16.,
                                (b[1] - a[1]).abs() + 16.,
                            ],
                            wire.as_ref() == Some(&link.id),
                            false,
                            "inspect",
                        );
                    }
                }
                for c in g.comments.iter().rev() {
                    let [cx, cy, cw, ch] = g.comment_screen_rect(rect, c);
                    for (role, r) in [
                        ("resize", [cx + cw - 14., cy + ch - 14., 14., 14.]),
                        ("comment", [cx, cy, cw, (26. * g.zoom).max(18.)]),
                    ] {
                        part(
                            role,
                            &[&c.id],
                            &c.title,
                            r,
                            p.is_some_and(|q| inside(r, q)),
                            false,
                            "drag",
                        );
                    }
                }
            } else if let Some(t) = cmd
                .strip_prefix("ui.timeline.hit:")
                .and_then(|k| self.timelines.get(k))
            {
                let (head, rh) = (t.header_width(rect), t.ruler_height());
                if let Some([start, end]) = t.play_range {
                    for (role, s) in [("rangeStart", start), ("rangeEnd", end)] {
                        let r = [t.time_to_x(rect, s) - 6., y, 12., rh];
                        part(
                            role,
                            &[],
                            "",
                            r,
                            p.is_some_and(|q| q[0] >= x + head && inside(r, q)),
                            false,
                            "drag",
                        );
                    }
                }
                let ruler = [x + head, y, w - head, rh];
                part(
                    "ruler",
                    &[],
                    "",
                    ruler,
                    p.is_some_and(|q| inside(ruler, q)),
                    false,
                    "both",
                );
                for (track, _, lane) in t.flattened_tracks(rect) {
                    let row = [x, lane[1], head, lane[3]];
                    let active = p.filter(|q| {
                        q[1] >= lane[1] && q[1] <= lane[1] + lane[3] && q[0] > x + head
                    });
                    part(
                        "track",
                        &[&track.id],
                        &track.name,
                        row,
                        p.is_some_and(|q| inside(row, q)),
                        false,
                        if track.children.is_empty() {
                            "inspect"
                        } else {
                            "click"
                        },
                    );
                    for key in &track.keyframes {
                        let r = centered(
                            t.time_to_x(rect, key.time_s),
                            lane[1] + lane[3] * 0.5,
                            8.,
                            8.,
                        );
                        part(
                            "key",
                            &[&track.id, &key.id],
                            &key.label,
                            r,
                            active.is_some_and(|q| inside(r, q)),
                            key.selected,
                            "both",
                        );
                    }
                    for iv in &track.intervals {
                        let a = t.time_to_x(rect, iv.start_s);
                        let b = t.time_to_x(rect, iv.end_s).max(a + 8.);
                        for (role, l, r) in [
                            ("trimStart", a - 4., a + 6.),
                            ("trimEnd", (b - 6.).max(a + 6.), b + 4.),
                            ("interval", a + 6., b - 6.),
                        ] {
                            if r <= l {
                                continue;
                            }
                            let area = [l, lane[1], r - l, lane[3]];
                            part(
                                role,
                                &[&track.id, &iv.id],
                                &iv.label,
                                area,
                                active.is_some_and(|q| inside(area, q)),
                                false,
                                "drag",
                            );
                        }
                    }
                }
            } else if let Some(c) = cmd
                .strip_prefix("ui.curve.hit:")
                .and_then(|k| self.curve_editors.get(k))
            {
                use crate::curve_editor::TangentMode;
                for handles in [true, false] {
                    for ch in c.channels.iter().filter(|v| v.visible) {
                        for key in &ch.keys {
                            let ids = [ch.id.as_str(), key.id.as_str()];
                            if handles {
                                if !key.selected
                                    || matches!(
                                        key.tangent_mode,
                                        TangentMode::Constant | TangentMode::Linear
                                    )
                                {
                                    continue;
                                }
                                for (role, delta) in [
                                    ("inTangent", key.in_tangent),
                                    ("outTangent", key.out_tangent),
                                ] {
                                    let a = c.time_to_x(rect, key.time_s + delta[0]);
                                    let b = c.val_to_y(rect, key.value + delta[1]);
                                    part(
                                        role,
                                        &ids,
                                        &ch.name,
                                        centered(a, b, 9., 9.),
                                        p.is_some_and(|q| {
                                            (q[0] - a).powi(2) + (q[1] - b).powi(2) <= 81.
                                        }),
                                        true,
                                        "drag",
                                    );
                                }
                            } else {
                                let r = centered(
                                    c.time_to_x(rect, key.time_s),
                                    c.val_to_y(rect, key.value),
                                    7.5,
                                    7.5,
                                );
                                part(
                                    "key",
                                    &ids,
                                    &ch.name,
                                    r,
                                    p.is_some_and(|q| inside(r, q)),
                                    key.selected,
                                    "both",
                                );
                            }
                        }
                    }
                }
            } else if let Some(c) = cmd
                .strip_prefix("ui.ramp.hit:")
                .and_then(|k| self.color_ramps.get(k))
            {
                let bar = c.bar_rect(rect);
                for stop in c.stops.iter().rev() {
                    let r = centered(bar[0] + stop.pos * bar[2], bar[1] + bar[3] + 6., 8., 10.);
                    part(
                        "stop",
                        &[&stop.id],
                        &stop.id,
                        r,
                        p.is_some_and(|q| inside(r, q)),
                        stop.selected,
                        "both",
                    );
                }
            } else if cmd.starts_with("ui.tabbar.hit:") {
                let tabs = self.resolve_tab_bar_node(&n.id);
                let closable = self
                    .template
                    .as_ref()
                    .and_then(|t| find_template_attr(t, &n.id, "closable"))
                    .is_some_and(|s| s == "true");
                for (tab, (offset, tw)) in tabs
                    .iter()
                    .zip(Self::compute_tab_bar_spans(w, &tabs, closable))
                {
                    let close = if closable && tw > 40. { 20. } else { 0. };
                    for (role, left, width) in
                        [("close", tw - close, close), ("tab", 0., tw - close)]
                    {
                        if width <= 0. {
                            continue;
                        }
                        let r = [x + offset + left, y, width, h];
                        part(
                            role,
                            &[tab],
                            tab,
                            r,
                            p.is_some_and(|q| inside(r, q)),
                            false,
                            "click",
                        );
                    }
                }
            } else if cmd.starts_with("ui.segmented.hit:") {
                if let Some(csv) = self
                    .template
                    .as_ref()
                    .and_then(|t| find_template_attr(t, &n.id, "options"))
                {
                    let opts: Vec<_> = csv
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    for (i, opt) in opts.iter().enumerate().rev() {
                        let width = w / opts.len() as f32;
                        let r = [x + i as f32 * width, y, width, h];
                        part(
                            "option",
                            &[opt],
                            opt,
                            r,
                            p.is_some_and(|q| inside(r, q)),
                            false,
                            "click",
                        );
                    }
                }
            } else if cmd.starts_with("ui.splitbutton.hit:") {
                let div = (w - 24.).max(w * 0.65);
                for (role, r) in [
                    ("menu", [x + div, y, w - div, h]),
                    ("primary", [x, y, div, h]),
                ] {
                    part(
                        role,
                        &[],
                        "",
                        r,
                        p.is_some_and(|q| inside(r, q)),
                        false,
                        "click",
                    );
                }
            }
        }
        out
    }
}
