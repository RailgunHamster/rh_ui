//! Declarative `.rhui` `<NodeTemplate>` and `<CellTemplate>` slot instantiation helpers.

use super::*;
use crate::node_graph_canvas::GraphNode;
use crate::rhui::{UiTemplateNode, expr_references_local_template_scope};
use crate::tree_data_grid::{VisibleTreeCell, VisibleTreeRow};
use std::cell::Cell;

thread_local! {
    static EMBED_TEMPLATE_DEPTH: Cell<u8> = const { Cell::new(0) };
}

struct EmbedDepthGuard;

impl EmbedDepthGuard {
    fn enter(max_depth: u8) -> Option<Self> {
        EMBED_TEMPLATE_DEPTH.with(|d| {
            let cur = d.get();
            if cur >= max_depth {
                None
            } else {
                d.set(cur + 1);
                Some(Self)
            }
        })
    }
}

impl Drop for EmbedDepthGuard {
    fn drop(&mut self) {
        EMBED_TEMPLATE_DEPTH.with(|d| {
            d.set(d.get().saturating_sub(1));
        });
    }
}

/// Replaces every `{{Key}}` placeholder in `raw` with `vars.get(Key)` (or `""` if absent).
pub(super) fn substitute_template_vars(raw: &str, vars: &HashMap<String, String>) -> String {
    substitute_template_vars_inner(raw, vars, false)
}

fn substitute_template_vars_preserving_vm(raw: &str, vars: &HashMap<String, String>) -> String {
    substitute_template_vars_inner(raw, vars, true)
}

fn substitute_template_vars_inner(
    raw: &str,
    vars: &HashMap<String, String>,
    preserve_unmatched_vm: bool,
) -> String {
    if !raw.contains("{{") {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        if let Some(end_rel) = after_open.find("}}") {
            let key = after_open[..end_rel].trim();
            if let Some(val) = vars.get(key) {
                out.push_str(val);
            } else if preserve_unmatched_vm && key.starts_with("Vm.") {
                out.push_str(&rest[start..start + 2 + end_rel + 2]);
            }
            rest = &after_open[end_rel + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn is_var_truthy(val: Option<&str>) -> bool {
    match val {
        None => false,
        Some(s) => {
            let t = s.trim();
            !t.is_empty() && !t.eq_ignore_ascii_case("false") && t != "0"
        }
    }
}

fn split_top_level_op<'a>(expr: &'a str, op: &str) -> Option<(&'a str, &'a str)> {
    let bytes = expr.as_bytes();
    let op_bytes = op.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i + op_bytes.len() <= bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == b'(' {
            depth += 1;
            i += 1;
            continue;
        }
        if b == b')' {
            depth -= 1;
            i += 1;
            continue;
        }
        if depth == 0 && &bytes[i..i + op_bytes.len()] == op_bytes {
            // Avoid matching `=` inside `==` or `!=` when searching single-char ops,
            // and avoid matching `!` when followed by `=`.
            if op == "<" || op == ">" {
                if bytes.get(i + 1) == Some(&b'=') {
                    i += 2;
                    continue;
                }
            }
            let left = expr[..i].trim();
            let right = expr[i + op_bytes.len()..].trim();
            if !left.is_empty() && !right.is_empty() {
                return Some((left, right));
            }
        }
        i += 1;
    }
    None
}

fn strip_outer_parens(mut s: &str) -> &str {
    loop {
        let t = s.trim();
        if !(t.starts_with('(') && t.ends_with(')')) {
            return t;
        }
        let bytes = t.as_bytes();
        let mut depth = 0i32;
        let mut quote: Option<u8> = None;
        let mut wraps_all = true;
        for (idx, &b) in bytes.iter().enumerate() {
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
                continue;
            }
            if b == b'"' || b == b'\'' {
                quote = Some(b);
                continue;
            }
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
                if depth == 0 && idx + 1 < bytes.len() {
                    wraps_all = false;
                    break;
                }
            }
        }
        if wraps_all && depth == 0 {
            s = &t[1..t.len() - 1];
        } else {
            return t;
        }
    }
}

fn resolve_local_operand<'a>(
    raw: &'a str,
    vars: &'a HashMap<String, String>,
) -> std::borrow::Cow<'a, str> {
    let t = raw.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        return std::borrow::Cow::Borrowed(&t[1..t.len() - 1]);
    }
    if t.contains("{{") {
        return std::borrow::Cow::Owned(substitute_template_vars(t, vars));
    }
    if let Some(val) = vars.get(t) {
        return std::borrow::Cow::Borrowed(val.as_str());
    }
    if expr_references_local_template_scope(t) {
        return std::borrow::Cow::Borrowed("");
    }
    std::borrow::Cow::Borrowed(t)
}

fn eval_local_if_expr(expr: &str, vars: &HashMap<String, String>) -> bool {
    let t = strip_outer_parens(expr);
    if t.is_empty() {
        return false;
    }
    if let Some((l, r)) = split_top_level_op(t, "||") {
        return eval_local_if_expr(l, vars) || eval_local_if_expr(r, vars);
    }
    if let Some((l, r)) = split_top_level_op(t, "&&") {
        return eval_local_if_expr(l, vars) && eval_local_if_expr(r, vars);
    }
    if let Some((l, r)) = split_top_level_op(t, "==") {
        let lv = resolve_local_operand(l, vars);
        let rv = resolve_local_operand(r, vars);
        return match (lv.trim().parse::<f32>(), rv.trim().parse::<f32>()) {
            (Ok(a), Ok(b)) => (a - b).abs() <= 1e-5,
            _ => lv.trim() == rv.trim(),
        };
    }
    if let Some((l, r)) = split_top_level_op(t, "!=") {
        let lv = resolve_local_operand(l, vars);
        let rv = resolve_local_operand(r, vars);
        return match (lv.trim().parse::<f32>(), rv.trim().parse::<f32>()) {
            (Ok(a), Ok(b)) => (a - b).abs() > 1e-5,
            _ => lv.trim() != rv.trim(),
        };
    }
    for (op, cmp) in [
        (">=", (|a: f32, b: f32| a >= b) as fn(f32, f32) -> bool),
        ("<=", |a, b| a <= b),
        (">", |a, b| a > b),
        ("<", |a, b| a < b),
    ] {
        if let Some((l, r)) = split_top_level_op(t, op) {
            let lv = resolve_local_operand(l, vars);
            let rv = resolve_local_operand(r, vars);
            return match (lv.trim().parse::<f32>(), rv.trim().parse::<f32>()) {
                (Ok(a), Ok(b)) => cmp(a, b),
                _ => false,
            };
        }
    }
    if let Some(inner) = t.strip_prefix('!') {
        return !eval_local_if_expr(inner, vars);
    }
    if t.eq_ignore_ascii_case("true") {
        return true;
    }
    if t.eq_ignore_ascii_case("false") {
        return false;
    }
    if let Some(v) = vars.get(t) {
        return is_var_truthy(Some(v.as_str()));
    }
    if t.contains("{{") {
        let sub = substitute_template_vars(t, vars);
        return is_var_truthy(Some(sub.as_str()));
    }
    false
}

/// Recursively clones `tpl`, prefixes IDs, substitutes `{{...}}` template variables,
/// evaluates & strips local-scope `if` conditions, and merges `extra_attrs` onto the root.
pub(super) fn clone_with_vars(
    tpl: &UiTemplateNode,
    id_prefix: &str,
    vars: &HashMap<String, String>,
    extra_attrs: &[(&str, &str)],
) -> UiTemplateNode {
    let mut auto_seq = 0usize;
    let mut out = clone_with_vars_rec(tpl, id_prefix, vars, extra_attrs, true, &mut auto_seq);
    if out.condition_expr.is_some()
        || !out.bindings.is_empty()
        || out.children.iter().any(subtree_has_pending_exprs)
    {
        out.compile_expressions();
    }
    out
}

fn subtree_has_pending_exprs(node: &UiTemplateNode) -> bool {
    node.condition_expr.is_some()
        || !node.bindings.is_empty()
        || node.children.iter().any(subtree_has_pending_exprs)
}

fn clone_with_vars_rec(
    node: &UiTemplateNode,
    id_prefix: &str,
    vars: &HashMap<String, String>,
    extra_attrs: &[(&str, &str)],
    is_root: bool,
    auto_seq: &mut usize,
) -> UiTemplateNode {
    let mut out = node.clone();

    let base_id = if node.id.is_empty() {
        let idx = *auto_seq;
        *auto_seq += 1;
        format!("{}_{idx}", node.tag.to_ascii_lowercase())
    } else {
        node.id.clone()
    };
    out.id = if id_prefix.is_empty() {
        base_id
    } else {
        format!("{id_prefix}_{base_id}")
    };

    if let Some(ref mut n) = out.name {
        *n = substitute_template_vars_preserving_vm(n, vars);
    }
    if let Some(ref mut s) = out.inline_style {
        *s = substitute_template_vars_preserving_vm(s, vars);
    }
    if let Some(ref mut t) = out.text {
        *t = substitute_template_vars_preserving_vm(t, vars);
    }
    if let Some(ref mut te) = out.text_en {
        *te = substitute_template_vars_preserving_vm(te, vars);
    }
    if let Some(ref mut oc) = out.on_click {
        *oc = substitute_template_vars_preserving_vm(oc, vars);
    }
    if let Some(ref mut lk) = out.loc_key {
        *lk = substitute_template_vars_preserving_vm(lk, vars);
    }
    if let Some(ref mut la) = out.loc_args {
        *la = substitute_template_vars_preserving_vm(la, vars);
    }
    if let Some(ref mut l_asset) = out.loc_asset {
        *l_asset = substitute_template_vars_preserving_vm(l_asset, vars);
    }
    if let Some(ref mut gid) = out.guide_id {
        *gid = substitute_template_vars_preserving_vm(gid, vars);
    }

    let mut next_classes = Vec::with_capacity(node.classes.len());
    for c in &node.classes {
        let sub = substitute_template_vars_preserving_vm(c, vars);
        for tok in sub.split_whitespace() {
            if !tok.is_empty() {
                next_classes.push(tok.to_string());
            }
        }
    }
    out.classes = next_classes;

    let old_attrs = std::mem::take(&mut out.attrs);
    for (k, v) in old_attrs {
        out.attrs
            .insert(k, substitute_template_vars_preserving_vm(&v, vars));
    }

    if is_root {
        for &(k, v) in extra_attrs {
            out.attrs.insert(k.to_string(), v.to_string());
        }
    }

    // Resolve local-scope `:prop` bindings while preserving genuine `Vm.*` bindings.
    let old_bindings = std::mem::take(&mut out.bindings);
    let old_compiled_bindings = std::mem::take(&mut out.compiled_bindings);
    for (prop, expr) in old_bindings {
        if expr.contains("{{") || expr_references_local_template_scope(&expr) {
            match prop.as_str() {
                "disabled" | "selected" | "checked" => {
                    let b = eval_local_if_expr(&expr, vars);
                    out.attrs
                        .insert(prop, if b { "true" } else { "false" }.to_string());
                }
                "class" => {
                    let resolved = if expr.contains("{{") {
                        substitute_template_vars_preserving_vm(&expr, vars)
                    } else {
                        resolve_local_operand(&expr, vars).into_owned()
                    };
                    for tok in resolved.split_whitespace() {
                        if !tok.is_empty() && !out.classes.iter().any(|c| c == tok) {
                            out.classes.push(tok.to_string());
                        }
                    }
                }
                _ => {
                    let resolved = if expr.contains("{{") {
                        substitute_template_vars_preserving_vm(&expr, vars)
                    } else {
                        resolve_local_operand(&expr, vars).into_owned()
                    };
                    out.attrs.insert(prop, resolved);
                }
            }
        } else {
            if let Some(ce) = old_compiled_bindings.get(&prop) {
                out.compiled_bindings.insert(prop.clone(), ce.clone());
            }
            out.bindings.insert(prop, expr);
        }
    }

    // Evaluate local `if` conditions on the node; keep `Vm.*` conditions intact.
    if let Some(cond) = out.condition_expr.clone() {
        if expr_references_local_template_scope(&cond) {
            if eval_local_if_expr(&cond, vars) {
                out.condition_expr = None;
                out.compiled_condition = None;
            } else {
                // Root cannot be omitted by `clone_with_vars` return type; mark false so layout skips it.
                out.condition_expr = Some("false".to_string());
                out.compiled_condition = None;
            }
        }
    }

    let orig_children = std::mem::take(&mut out.children);
    let mut next_children = Vec::with_capacity(orig_children.len());
    for ch in &orig_children {
        if let Some(ref cond) = ch.condition_expr {
            if expr_references_local_template_scope(cond) && !eval_local_if_expr(cond, vars) {
                continue;
            }
        }
        next_children.push(clone_with_vars_rec(
            ch,
            id_prefix,
            vars,
            &[],
            false,
            auto_seq,
        ));
    }
    out.children = next_children;
    out
}

fn instantiate_template_children(
    tpl: &UiTemplateNode,
    id_prefix: &str,
    vars: &HashMap<String, String>,
) -> Option<UiTemplateNode> {
    if tpl.children.is_empty() {
        return None;
    }
    if tpl.children.len() == 1 {
        Some(clone_with_vars(&tpl.children[0], id_prefix, vars, &[]))
    } else {
        let wrapper = UiTemplateNode {
            tag: "Panel".to_string(),
            id: "wrap".to_string(),
            inline_style: Some("width: 100%; height: 100%; flex-direction: column;".to_string()),
            children: tpl.children.clone(),
            ..Default::default()
        };
        Some(clone_with_vars(&wrapper, id_prefix, vars, &[]))
    }
}

/// Instantiates a `<NodeTemplate>` / `<GraphNodeTemplate>` for a specific `GraphNode`.
pub(super) fn instantiate_node_template(
    tpl: &UiTemplateNode,
    canvas_id: &str,
    graph_id: &str,
    node: &GraphNode,
    is_selected: bool,
) -> Option<UiTemplateNode> {
    let mut vars = HashMap::with_capacity(8 + node.meta.len());
    vars.insert("Graph.Id".to_string(), graph_id.to_string());
    vars.insert("Node.Id".to_string(), node.id.clone());
    vars.insert("Node.Title".to_string(), node.title.clone());
    vars.insert(
        "Node.Icon".to_string(),
        node.icon.as_deref().unwrap_or("").to_string(),
    );
    vars.insert(
        "Node.Subtitle".to_string(),
        node.subtitle.as_deref().unwrap_or("").to_string(),
    );
    vars.insert(
        "Node.Badge".to_string(),
        node.badge.as_deref().unwrap_or("").to_string(),
    );
    vars.insert(
        "Node.Selected".to_string(),
        if is_selected { "true" } else { "false" }.to_string(),
    );
    for (k, v) in &node.meta {
        vars.insert(format!("Node.Meta.{k}"), v.clone());
    }
    let id_prefix = format!("{canvas_id}__node_{}", node.id);
    instantiate_template_children(tpl, &id_prefix, &vars)
}

fn strip_tree_cell_disclosure_prefix(raw: &str) -> &str {
    raw.strip_prefix("▾ ")
        .or_else(|| raw.strip_prefix("▸ "))
        .or_else(|| raw.strip_prefix("  "))
        .unwrap_or(raw)
}

/// Instantiates a `<CellTemplate>` for a specific `VisibleTreeRow` and `VisibleTreeCell`.
#[allow(clippy::too_many_arguments)]
pub(super) fn instantiate_cell_template(
    tpl: &UiTemplateNode,
    grid_node_id: &str,
    grid_key: &str,
    row: &VisibleTreeRow,
    cell: &VisibleTreeCell,
    col_id: &str,
    col_values: &[(String, String)],
    meta: Option<&std::collections::BTreeMap<String, String>>,
) -> Option<UiTemplateNode> {
    let extra_meta = meta.map_or(0, |m| m.len());
    let mut vars = HashMap::with_capacity(8 + col_values.len() + extra_meta);
    vars.insert("Grid.Id".to_string(), grid_key.to_string());
    vars.insert("Row.Id".to_string(), row.node_id.to_string());
    vars.insert("Row.SemanticId".to_string(), row.semantic_id.clone());
    vars.insert("Row.Depth".to_string(), row.depth.to_string());
    vars.insert(
        "Row.Selected".to_string(),
        if row.selected { "true" } else { "false" }.to_string(),
    );
    vars.insert(
        "Row.Expanded".to_string(),
        if row.expanded { "true" } else { "false" }.to_string(),
    );
    vars.insert(
        "Cell.Value".to_string(),
        strip_tree_cell_disclosure_prefix(&cell.text).to_string(),
    );
    vars.insert("Cell.Col".to_string(), col_id.to_string());
    for (cid, val) in col_values {
        vars.insert(
            format!("Row.Col.{cid}"),
            strip_tree_cell_disclosure_prefix(val).to_string(),
        );
    }
    if let Some(m) = meta {
        for (k, v) in m {
            vars.insert(format!("Row.Meta.{k}"), v.clone());
        }
    }
    let id_prefix = format!("{grid_node_id}__row_{}_col_{col_id}", row.node_id);
    instantiate_template_children(tpl, &id_prefix, &vars)
}

/// Depth-first search for a `UiTemplateNode` matching `id`.
pub(super) fn find_template_node_by_id<'a>(
    root: &'a UiTemplateNode,
    id: &str,
) -> Option<&'a UiTemplateNode> {
    if root.id == id {
        return Some(root);
    }
    for ch in &root.children {
        if let Some(found) = find_template_node_by_id(ch, id) {
            return Some(found);
        }
    }
    None
}

impl UniversalUiRuntime {
    pub(super) fn extract_node_template(&self, canvas_node_id: &str) -> Option<UiTemplateNode> {
        let root = self.template.as_deref()?;
        let canvas_node = find_template_node_by_id(root, canvas_node_id)?;
        canvas_node
            .find_child_tag("NodeTemplate")
            .or_else(|| canvas_node.find_child_tag("GraphNodeTemplate"))
            .cloned()
    }

    pub(super) fn extract_cell_templates(
        &self,
        grid_node_id: &str,
    ) -> HashMap<String, UiTemplateNode> {
        let mut out = HashMap::new();
        let Some(root) = self.template.as_deref() else {
            return out;
        };
        let Some(grid_node) = find_template_node_by_id(root, grid_node_id) else {
            return out;
        };
        for ch in grid_node.find_children_tag("CellTemplate") {
            let key = ch
                .attrs
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("column"))
                .map(|(_, v)| v.trim().to_ascii_lowercase())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "*".to_string());
            out.insert(key, ch.clone());
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_embedded_template_in_rect(
        &mut self,
        tpl_instance: &UiTemplateNode,
        parent_node_id: &str,
        target_w: f32,
        target_h: f32,
        origin_x: f32,
        origin_y: f32,
        clip_rect: [f32; 4],
        world_xf: Mat4,
        _stencil: UiStencilState,
        packet: &mut UiRenderPacket,
    ) {
        let Some(_guard) = EmbedDepthGuard::enter(4) else {
            return;
        };
        let mut local_layout = PersistentTaffyLayout::default();
        let mut seen_ids = None;
        let empty_ovr = HashMap::new();
        let mut total_vrows = 0u32;
        let mut inst_vrows = 0u32;
        let mut diagnostics = Vec::new();
        let Some(root_nid) = self.build_taffy_subtree_rec(
            &mut local_layout,
            &mut seen_ids,
            tpl_instance,
            &mut Vec::new(),
            &empty_ovr,
            None,
            &mut total_vrows,
            &mut inst_vrows,
            None,
            &mut diagnostics,
        ) else {
            return;
        };
        let atlas_ref = &self.atlas;
        let layout_dpi_scale = self.dpi_scale;
        let _ = local_layout.taffy.compute_layout_with_measure(
            root_nid,
            tf::Size {
                width: tf::AvailableSpace::Definite(target_w.max(1.0)),
                height: tf::AvailableSpace::Definite(target_h.max(1.0)),
            },
            |known_dimensions, available_space, _node_id, node_context, _style| {
                let Some(ctx) = node_context else {
                    return tf::Size::ZERO;
                };
                let Some(ref text) = ctx.text else {
                    return tf::Size {
                        width: known_dimensions.width.unwrap_or(0.0),
                        height: known_dimensions.height.unwrap_or(0.0),
                    };
                };
                let ind_reserve = if ctx.tag.eq_ignore_ascii_case("toggle") {
                    42.0
                } else if ctx.tag.eq_ignore_ascii_case("checkbox") {
                    22.0
                } else {
                    0.0
                };
                let max_w = if ctx.style.white_space_nowrap {
                    None
                } else {
                    known_dimensions
                        .width
                        .or(match available_space.width {
                            tf::AvailableSpace::Definite(w) => Some(w),
                            _ => None,
                        })
                        .map(|w| (w - ind_reserve).max(16.0))
                };
                let (mw, mh) = measure_rich_text_bounds_scaled(
                    atlas_ref,
                    text,
                    max_w,
                    ctx.style.font_size,
                    ctx.style.line_height,
                    ctx.style.font_family,
                    ctx.style.font_weight,
                    ctx.style.letter_spacing,
                    layout_dpi_scale,
                );
                tf::Size {
                    width: known_dimensions.width.unwrap_or(mw + ind_reserve),
                    height: known_dimensions.height.unwrap_or(if ind_reserve > 0.0 {
                        mh.max(20.0)
                    } else {
                        mh
                    }),
                }
            },
        );
        self.emit_subtree(
            &local_layout.taffy,
            root_nid,
            None,
            Some(parent_node_id),
            origin_x,
            origin_y,
            clip_rect,
            world_xf,
            &[],
            None,
            0.0,
            &mut false,
            &mut StencilCoverage::default(),
            &mut Vec::new(),
            packet,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node_graph_canvas::GraphNode;
    use crate::rhui::parse_rhui;
    use crate::tree_data_grid::{VisibleTreeCell, VisibleTreeRow};
    use crate::vm_slots::VmSlotRegistry;
    use std::collections::BTreeMap;

    #[test]
    fn substitute_template_vars_replaces_known_and_clears_missing() {
        let mut vars = HashMap::new();
        vars.insert("Node.Title".into(), "Albedo".into());
        vars.insert("Node.Badge".into(), "HDR".into());

        assert_eq!(substitute_template_vars("plain text", &vars), "plain text");
        assert_eq!(
            substitute_template_vars("{{Node.Title}} [{{Node.Badge}}] ({{Node.Missing}})", &vars),
            "Albedo [HDR] ()"
        );
    }

    #[test]
    fn rhui_and_vm_slots_preserve_local_scopes_and_track_vm_keys() {
        let src = r#"
        <Panel id="root">
            <NodeGraphCanvas id="shader_graph">
                <NodeTemplate>
                    <Panel id="card" class="node-card" if="Node.Selected">
                        <Text id="lbl">{{Node.Title}}</Text>
                        <Text id="global_lbl" if="Vm.ShowGlobal">{{Vm.GlobalTag}}</Text>
                        <Panel id="badge" if="Node.Meta.Kind != &quot;&quot;" :disabled="!Node.Selected" />
                    </Panel>
                </NodeTemplate>
            </NodeGraphCanvas>
            <TreeDataGrid id="scene_tree">
                <CellTemplate column="name">
                    <Text id="cell_lbl">{{Cell.Value}} ({{Row.Col.type}})</Text>
                </CellTemplate>
                <CellTemplate>
                    <Text id="fallback_lbl">{{Cell.Value}}</Text>
                </CellTemplate>
            </TreeDataGrid>
        </Panel>
        "#;
        let parsed = parse_rhui(src).expect("parse rhui with templates");
        let canvas = parsed.find_child_tag("nodegraphcanvas").expect("canvas");
        let nt = canvas.find_child_tag("nodetemplate").expect("nodetemplate");
        let card = &nt.children[0];
        assert!(
            card.compiled_condition.is_none(),
            "Node.Selected should not compile against global VM"
        );
        let global_lbl = &card.children[1];
        assert!(global_lbl.condition_expr.as_deref() == Some("Vm.ShowGlobal"));
        let badge = &card.children[2];
        assert!(
            badge.compiled_condition.is_none(),
            "Node.Meta.Kind should not compile against global VM"
        );
        assert!(!badge.compiled_bindings.contains_key("disabled"));

        let slots = VmSlotRegistry::build_from_template(&parsed);
        assert!(slots.key_to_slot.contains_key("Vm.ShowGlobal"));
        assert!(slots.key_to_slot.contains_key("Vm.GlobalTag"));
        assert!(!slots.key_to_slot.contains_key("Node.Selected"));
        assert!(!slots.key_to_slot.contains_key("Node.Title"));
        assert!(!slots.key_to_slot.contains_key("Node.Meta.Kind"));
        assert!(!slots.key_to_slot.contains_key("Cell.Value"));
        assert!(!slots.key_to_slot.contains_key("Row.Col.type"));
    }

    #[test]
    fn instantiate_node_and_cell_templates_and_emit_in_rect() {
        let src = r#"
        <Panel id="root">
            <NodeGraphCanvas id="graph_canvas">
                <GraphNodeTemplate>
                    <Panel id="card" class="card {{Node.Meta.Tone}}" @click="node.select:{{Node.Id}}">
                        <Text id="title">{{Node.Title}} - {{Vm.GlobalVer}}</Text>
                        <Text id="sub" if="Node.Subtitle">{{Node.Subtitle}}</Text>
                        <Text id="sel_only" if="Node.Selected">SELECTED</Text>
                        <Text id="unsel_only" if="!Node.Selected">UNSELECTED</Text>
                    </Panel>
                </GraphNodeTemplate>
            </NodeGraphCanvas>
            <TreeDataGrid id="tree_grid">
                <CellTemplate column="Status">
                    <Text id="st">{{Cell.Value}}</Text>
                    <Text id="kind">{{Row.Meta.Tag}}</Text>
                </CellTemplate>
                <CellTemplate>
                    <Text id="def">{{Cell.Col}}:{{Cell.Value}}</Text>
                </CellTemplate>
            </TreeDataGrid>
        </Panel>
        "#;
        let mut rt = UniversalUiRuntime::new(800.0, 600.0);
        rt.view_model.set_string("Vm.GlobalVer", "v2");
        rt.hot_reload_rhui(src).unwrap();

        let nt = rt
            .extract_node_template("graph_canvas")
            .expect("node template");
        let mut meta = BTreeMap::new();
        meta.insert("Tone".to_string(), "accent".to_string());
        let gnode = GraphNode {
            id: "n42".into(),
            title: "Noise".into(),
            subtitle: None,
            badge: Some("2D".into()),
            icon: None,
            meta,
            ..Default::default()
        };
        let inst = instantiate_node_template(&nt, "graph_canvas", "g1", &gnode, true)
            .expect("instantiated node");
        assert_eq!(inst.id, "graph_canvas__node_n42_card");
        assert!(inst.classes.contains(&"accent".to_string()));
        assert_eq!(inst.on_click.as_deref(), Some("node.select:n42"));
        // Subtitle omitted, unsel_only omitted; title & sel_only preserved!
        assert_eq!(inst.children.len(), 2);
        assert_eq!(
            inst.children[0].text.as_deref(),
            Some("Noise - {{Vm.GlobalVer}}")
        );
        assert_eq!(inst.children[1].text.as_deref(), Some("SELECTED"));

        let cell_tpls = rt.extract_cell_templates("tree_grid");
        assert!(cell_tpls.contains_key("status"));
        assert!(cell_tpls.contains_key("*"));

        let row = VisibleTreeRow {
            visible_index: 0,
            node_id: 7,
            semantic_id: "item_7".into(),
            depth: 1,
            has_children: false,
            expanded: false,
            selected: true,
            row_rect: [0.0, 0.0, 300.0, 24.0],
            arrow_rect: None,
            indent_px: 12.0,
            cells: vec![VisibleTreeCell {
                col_index: 1,
                text: "Active".into(),
                rect: [120.0, 0.0, 100.0, 24.0],
            }],
        };
        let mut rmeta = BTreeMap::new();
        rmeta.insert("Tag".to_string(), "Live".to_string());
        let cell_inst = instantiate_cell_template(
            &cell_tpls["status"],
            "tree_grid",
            "grid_k",
            &row,
            &row.cells[0],
            "status",
            &[
                ("name".into(), "Player".into()),
                ("status".into(), "Active".into()),
            ],
            Some(&rmeta),
        )
        .expect("multi-child cell template");
        assert_eq!(cell_inst.tag, "Panel");
        assert_eq!(cell_inst.children.len(), 2);
        assert_eq!(cell_inst.children[0].text.as_deref(), Some("Active"));
        assert_eq!(cell_inst.children[1].text.as_deref(), Some("Live"));

        let mut pkt = UiRenderPacket::default();
        rt.emit_embedded_template_in_rect(
            &inst,
            "graph_canvas",
            180.0,
            96.0,
            40.0,
            50.0,
            [0.0, 0.0, 800.0, 600.0],
            Mat4::IDENTITY,
            UiStencilState::default(),
            &mut pkt,
        );
        let card_node = pkt
            .nodes
            .iter()
            .find(|n| n.id == "graph_canvas__node_n42_card")
            .expect("embedded template root should be emitted into UiRenderPacket");
        assert!((card_node.rect[0] - 40.0).abs() <= 1.0 && (card_node.rect[1] - 50.0).abs() <= 1.0);
        assert!(pkt.nodes.iter().any(|n| n.id.ends_with("_title")));
        assert!(
            !pkt.vector_glyphs.is_empty()
                || !pkt.coverage_glyphs.is_empty()
                || !pkt.msdf_glyphs.is_empty()
                || !pkt.sdf_r8_glyphs.is_empty(),
            "embedded template text glyphs should be emitted"
        );
    }
}
