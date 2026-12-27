//! Dev-only inspector. The live frame stores counters and an optional compact
//! list of affected slots. Serialization and symbol lookup run on explicit query.
use super::*;
use crate::world_binding::Impact;
use serde_json::{Value, json};
use web_time::Instant;

#[derive(Clone, Copy, Default, Serialize)]
struct Sample {
    generation: u64,
    packet: u64,
    frame: u64,
    revision: u64,
    history: u64,
    path: &'static str,
    reason: &'static str,
    sources: u32,
    sampled: u32,
    changed: u32,
    outputs: usize,
    prepare_ns: u64,
    bindings_ns: u64,
    layout_ns: u64,
    emit_ns: u64,
    total_ns: u64,
    retained: u32,
    redrawn: u32,
    nodes: usize,
    draws: usize,
    rebuilt_nodes: usize,
    emitted_nodes: usize,
    isolated_layout: bool,
}
#[derive(Default)]
pub(super) struct Inspector {
    pub enabled: bool,
    pub rebuilt_nodes: usize,
    pub emitted_nodes: usize,
    pub isolated_layout: bool,
    start: Option<Instant>,
    prepare: u64,
    bound: u64,
    layout: u64,
    latest: Option<Sample>,
    change: Option<Sample>,
    changed: Vec<(usize, Impact)>,
}
impl Inspector {
    fn elapsed(&self) -> u64 {
        self.start.map_or(0, |t| t.elapsed().as_nanos() as u64)
    }
    pub(super) fn begin(&mut self) {
        if self.enabled {
            self.start = Some(Instant::now());
            self.layout = 0;
            self.rebuilt_nodes = 0;
            self.emitted_nodes = 0;
            self.isolated_layout = false;
        }
    }
    pub(super) fn before_poll(&mut self) {
        self.prepare = self.elapsed();
    }
    pub(super) fn after_poll(&mut self) {
        self.bound = self.elapsed();
    }
    pub(super) fn before_emit(&mut self) {
        self.layout = self.elapsed();
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Query {
    id: Option<String>,
    r#ref: Option<String>,
    generation: Option<u64>,
    offset: usize,
    limit: Option<usize>,
}

impl UniversalUiRuntime {
    pub fn trace_ui(&mut self, enabled: bool) {
        if self.inspector.enabled != enabled {
            self.inspector = Inspector {
                enabled,
                ..Default::default()
            };
            self.world_bindings.forget_trace();
        }
    }
    pub(super) fn finish_trace(&mut self, path: &'static str, reason: &'static str) {
        if !self.inspector.enabled {
            return;
        }
        let stats = self.world_stats();
        let trace = &mut self.inspector;
        let p = &self.last_packet;
        let total = trace.elapsed();
        let layout = trace.layout.max(trace.bound);
        let diff = self.world_bindings.changes();
        let sample = Sample {
            generation: self.template_generation,
            packet: self.packet_generation,
            frame: self.frame_counter,
            revision: stats.revision,
            history: stats.history,
            path,
            reason,
            sources: stats.fields,
            sampled: stats.sampled,
            changed: stats.changed,
            outputs: diff.len(),
            prepare_ns: trace.prepare,
            bindings_ns: trace.bound - trace.prepare,
            layout_ns: layout - trace.bound,
            emit_ns: total - layout,
            total_ns: total,
            retained: p.retainer_stats.cached_reused_this_frame,
            redrawn: if path == "reuse" {
                0
            } else {
                p.retainer_stats.redrawn_this_frame
            },
            nodes: p.nodes.len(),
            draws: p.commands.len(),
            rebuilt_nodes: trace.rebuilt_nodes,
            emitted_nodes: trace.emitted_nodes,
            isolated_layout: trace.isolated_layout && reason == "source_subtree",
        };
        trace.latest = Some(sample);
        if trace
            .change
            .is_some_and(|s| s.generation != sample.generation)
        {
            trace.changed.clear();
            trace.change = None;
        }
        if path != "reuse" || stats.changed != 0 {
            trace.changed.clear();
            trace.changed.extend_from_slice(diff);
            trace.change = Some(sample);
        }
    }
    pub fn inspect_ui(&self, params: &Value) -> Result<Value, String> {
        let trace = &self.inspector;
        if !trace.enabled {
            return Err("trace_disabled".into());
        }
        let q: Query = serde_json::from_value(params.clone()).map_err(|_| "invalid_query")?;
        let limit = q.limit.unwrap_or(64);
        if !(1..=256).contains(&limit) || (q.id.is_some() && q.r#ref.is_some()) {
            return Err("invalid_query".into());
        }
        if q.generation.is_some_and(|g| g != self.template_generation) {
            return Err("stale_template".into());
        }
        let packet = &self.last_packet;
        let last = trace
            .change
            .filter(|s| s.generation == self.template_generation);
        let mut slots = HashMap::new();
        fn visit<'a>(n: &'a UiTemplateNode, out: &mut HashMap<&'a str, usize>) {
            if let Some(i) = n.world_slot {
                out.insert(&n.id, i as usize);
            }
            for child in &n.children {
                visit(child, out);
            }
        }
        if let Some(t) = &self.template {
            visit(t, &mut slots);
        }
        let effects: HashMap<_, _> = trace.changed.iter().copied().collect();
        let mut elements = Vec::new();
        let mut total = 0;
        let mut row = |id: &str,
                       tag: &str,
                       reference: Option<&str>,
                       rect: Option<[f32; 4]>,
                       parent: Option<&str>,
                       slot: Option<usize>,
                       cached: bool| {
            if q.id.as_deref().is_some_and(|wanted| wanted != id)
                || q.r#ref
                    .as_deref()
                    .is_some_and(|wanted| Some(wanted) != reference)
            {
                return;
            }
            total += 1;
            if total <= q.offset || elements.len() >= limit {
                return;
            }
            let effect = slot.and_then(|i| effects.get(&i));
            let heat = match last.map(|s| s.path) {
                _ if cached => "reuse",
                Some("full") => "full",
                Some("local_layout") if effect.is_some_and(|e| *e >= Impact::Text) => "layout",
                Some("emit" | "local_layout" | "patch") if effect.is_some() => "paint",
                _ => "reuse",
            };
            let bindings = slot
                .map(|i| self.world_bindings.describe(i))
                .unwrap_or_default();
            let mut element = json!({"id":id,"ref":reference,"parent":parent,"tag":tag,"rect":rect,"slot":slot,
                "heat":heat,"impact":effect.map(|e|format!("{e:?}")),"bindings":bindings});
            // Keep paged overview queries small. Only materialize track vectors
            // for an explicitly selected, visible grid in the current layout.
            if rect.is_some()
                && (q.id.is_some() || q.r#ref.is_some())
                && let Some(detail) = self.inspect_grid(id)
            {
                element["grid"] = detail;
            }
            elements.push(element);
        };
        let parents: HashMap<_, _> = packet
            .accessibility_snapshot
            .nodes
            .iter()
            .map(|a| (a.dom_id.as_str(), a.parent_dom_id.as_deref()))
            .collect();
        for node in &packet.nodes {
            row(
                &node.id,
                &node.tag,
                Some(&node.stable_ref),
                Some(node.rect),
                parents.get(node.id.as_str()).copied().flatten(),
                slots.remove(node.id.as_str()),
                node.is_retainer && !node.retainer_redrawn,
            );
        }
        // Invisible condition targets still have a cause and a numeric slot.
        let mut hidden = slots.into_iter().collect::<Vec<_>>();
        hidden.sort_unstable_by_key(|(_, slot)| *slot);
        for (id, i) in hidden {
            // Only a retained visibility binding can expose an inactive identity.
            // An absent if branch never inherits a historic reference by name.
            let out = self.world_bindings.slot(i);
            let reference = (out.visible && out.suppressed())
                .then(|| {
                    let key = self.persistent_layout.node_ids.get(id)?;
                    let tree = &self.persistent_layout.taffy;
                    let mut parent = tree.parent(*key);
                    while let Some(p) = parent {
                        let ctx = tree.get_node_context(p)?;
                        if ctx
                            .world_slot
                            .is_some_and(|s| !self.world_bindings.slot(s as usize).visible)
                        {
                            return None;
                        }
                        parent = tree.parent(p);
                    }
                    let ctx = tree.get_node_context(*key)?;
                    let guide = ctx
                        .guide_id
                        .as_deref()
                        .or(ctx.on_click.as_deref())
                        .unwrap_or(id);
                    self.stable_ref_map.get(guide).map(|r| r.as_str())
                })
                .flatten();
            row(
                id,
                if out.collapsed { "collapsed" } else { "hidden" },
                reference,
                None,
                None,
                Some(i),
                false,
            );
        }
        if (q.id.is_some() || q.r#ref.is_some()) && total == 0 {
            return Err("node_not_found".into());
        }
        if q.r#ref.is_some() && total > 1 {
            return Err("ambiguous_ref".into());
        }
        Ok(
            json!({"generation":self.template_generation,"frame":trace.latest.filter(|s|s.generation==self.template_generation),
            "last_change":last,"total":total,"offset":q.offset,"elements":elements,"retainers":packet.retainer_stats.retainer_heatmap}),
        )
    }
}

impl UniversalUiRuntime {
    fn inspect_grid(&self, id: &str) -> Option<Value> {
        let layout = &self.persistent_layout;
        let tree = &layout.taffy;
        let key = *layout.node_ids.get(id)?;
        // The same NodeId can be reused when changing display to flex.
        if tree.style(key).ok()?.display != tf::Display::Grid {
            return None;
        }
        let taffy::DetailedLayoutInfo::Grid(detail) = tree.detailed_layout_info(key) else {
            return None;
        };

        // Taffy records in-flow items in source order, independent of paint z.
        let mut ids = tree.children(key).ok()?.into_iter().filter_map(|child| {
            let style = tree.style(child).ok()?;
            if style.display == tf::Display::None || style.position == tf::Position::Absolute {
                return None;
            }
            Some(tree.get_node_context(child)?.node_id.as_str())
        });
        let mut items = Vec::with_capacity(detail.items.len());
        for item in &detail.items {
            let child = ids.next()?;
            items.push(json!({
                "id":child, "row":[item.row_start, item.row_end],
                "column":[item.column_start, item.column_end]
            }));
        }
        if ids.next().is_some() {
            return None;
        }
        let axes = [&detail.rows, &detail.columns].map(|axis| {
            json!({
                "sizes":axis.sizes, "gutters":axis.gutters,
                "explicit":axis.explicit_tracks,
                "implicit_before":axis.negative_implicit_tracks,
                "implicit_after":axis.positive_implicit_tracks
            })
        });
        let [rows, columns] = axes;
        Some(json!({"rows":rows, "columns":columns, "items":items}))
    }
}
