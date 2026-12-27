use super::*;

impl UniversalUiRuntime {
    /// Registers or refreshes self-drawn surface virtual targets (`Viewport3D`, `RhMotion`, `Repro Studio`, `CurveEditor`).
    pub fn register_virtual_targets(&mut self, surface_id: &str, targets: Vec<GuideVirtualTarget>) {
        self.virtual_targets.insert(surface_id.to_string(), targets);
    }

    pub fn clear_virtual_targets(&mut self, surface_id: &str) {
        self.virtual_targets.remove(surface_id);
    }

    pub fn all_virtual_targets(&self) -> Vec<GuideVirtualTarget> {
        let mut out = Vec::new();
        let mut keys: Vec<&String> = self.virtual_targets.keys().collect();
        keys.sort();
        for k in keys {
            if let Some(list) = self.virtual_targets.get(k) {
                out.extend(list.iter().cloned());
            }
        }
        out
    }

    pub fn set_guide_spotlight(&mut self, overlay: GuideSpotlightOverlay) {
        self.guide_overlay = overlay;
        self.bump_ui_epoch();
    }

    pub fn set_guide_highlights(&mut self, highlights: Vec<GuideHighlightBox>) {
        self.guide_overlay.highlights = highlights;
        self.bump_ui_epoch();
    }

    pub fn clear_guide_overlay(&mut self) {
        self.guide_overlay = GuideSpotlightOverlay::default();
        self.overlay_buttons.clear();
        self.bump_ui_epoch();
    }

    pub fn push_guide_event(
        &mut self,
        topic: impl Into<String>,
        payload: serde_json::Value,
    ) -> u64 {
        self.next_event_seq += 1;
        let seq = self.next_event_seq;
        let ts_ms = crate::monotonic_now_ns() / 1_000_000;
        self.guide_events.push(GuideEventRecord {
            seq,
            topic: topic.into(),
            timestamp_ms: ts_ms,
            payload,
        });
        if self.guide_events.len() > 256 {
            let drain = self.guide_events.len() - 256;
            self.guide_events.drain(..drain);
        }
        seq
    }

    pub fn poll_guide_events(&self, since_seq: u64) -> Vec<GuideEventRecord> {
        self.guide_events
            .iter()
            .filter(|e| e.seq > since_seq)
            .cloned()
            .collect()
    }

    /// Resolves any computed UI node across languages via `guide_id`, `id`, `stable_ref`, `guide_i18n_key`, `text_en`, or text.
    pub fn find_node_by_guide_query(&self, query: &str) -> Option<ComputedNodeInfo> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        // Priority 1: Exact semantic permanent `guide_id` / `stable_ref` / `id` / `guide_i18n_key`
        if let Some(n) = self.last_packet.nodes.iter().find(|n| {
            n.guide_id == q
                || n.stable_ref == q
                || n.id == q
                || n.guide_i18n_key.as_deref() == Some(q)
        }) {
            return Some((**n).clone());
        }
        // Priority 2: Case-insensitive match on `guide_id`, `text_en`, or `text`
        let ql = q.to_ascii_lowercase();
        self.last_packet
            .nodes
            .iter()
            .find(|n| {
                n.guide_id.to_ascii_lowercase().contains(&ql)
                    || n.text_en
                        .as_deref()
                        .map(|t| t.to_ascii_lowercase().contains(&ql))
                        .unwrap_or(false)
                    || n.text
                        .as_deref()
                        .map(|t| t.to_ascii_lowercase().contains(&ql))
                        .unwrap_or(false)
            })
            .map(|n| (**n).clone())
    }

    pub fn find_virtual_target(&self, query: &str) -> Option<GuideVirtualTarget> {
        let q = query.trim();
        let all = self.all_virtual_targets();
        if let Some(v) = all.iter().find(|v| v.guide_id == q) {
            return Some(v.clone());
        }
        let ql = q.to_ascii_lowercase();
        all.into_iter().find(|v| {
            v.guide_id.to_ascii_lowercase().contains(&ql)
                || v.label.to_ascii_lowercase().contains(&ql)
        })
    }

    /// Generates an ordered reveal chain for hidden controls (unselected Tab / collapsed Accordion / 10k VirtualList row!).
    pub fn plan_reveal_for_target(&self, query: &str) -> Vec<RevealStep> {
        let q = query.trim();
        if q.is_empty() {
            return Vec::new();
        }
        // Check virtual target reveal hints first
        if let Some(vt) = self.find_virtual_target(q) {
            if let Some(ref hint) = vt.reveal_hint {
                return parse_reveal_chain_str(hint);
            }
        }
        let Some(ref root) = self.template else {
            return Vec::new();
        };

        // Parse optional VirtualList row suffix: `<list_guide_id>.row_<N>` or `<list_guide_id>:row_<N>`
        let (base_query, vrow_idx) = if let Some((prefix, suffix)) = q.rsplit_once(".row_") {
            (prefix, suffix.parse::<usize>().ok())
        } else if let Some((prefix, suffix)) = q.rsplit_once(":row_") {
            (prefix, suffix.parse::<usize>().ok())
        } else if let Some((prefix, suffix)) = q.rsplit_once("_row_") {
            (prefix, suffix.parse::<usize>().ok())
        } else {
            (q, None)
        };

        let mut chain: Vec<RevealStep> = Vec::new();
        let mut found_node: Option<&UiTemplateNode> = None;
        find_template_path_and_reveals(root, base_query, &mut chain, &mut found_node);

        if let (Some(row_i), Some(tpl)) = (vrow_idx, found_node) {
            let item_h = tpl
                .attrs
                .get("item-height")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(32.0)
                .max(12.0);
            let list_gid = tpl.guide_id.clone().unwrap_or_else(|| tpl.id.clone());
            chain.push(RevealStep {
                action: "scroll_to_row".into(),
                target_guide_id: list_gid,
                row_index: Some(row_i),
                scroll_y: Some(row_i as f32 * item_h),
                reason: format!("scroll VirtualList to instantiate virtual row #{row_i}"),
            });
        }

        // Deduplicate consecutive identical steps
        let mut dedup: Vec<RevealStep> = Vec::new();
        for s in chain {
            if !dedup.iter().any(|e| {
                e.action == s.action
                    && e.target_guide_id == s.target_guide_id
                    && e.row_index == s.row_index
            }) {
                dedup.push(s);
            }
        }
        dedup
    }
}
