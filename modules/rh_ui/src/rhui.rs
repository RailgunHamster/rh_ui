//! `.rhui` Plain-Text Declarative Template Parser & Reactive ViewModel Binding Evaluator.
//! Supports `<Panel>`, `<Text>`, `<Button>`, `<Image>`, `<ProgressRing>`, `<VirtualList>`,
//! `<RhMotion>`, `<Scene3DView>`, `<GpuVfxSlot>`, `<WorldPanel3D>`, plus `if`, `for-virtual`,
//! `:prop="Vm.X"` bindings, and `@click="OnCmd"` event bindings.

use crate::vm_slots::CompiledExpr;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

// Preserve the lookup representation. Sort only multi-entry maps when writing a plan.
fn serialize_sorted<S: serde::Serializer>(
    map: &HashMap<String, String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if map.len() < 2 {
        return map.serialize(serializer);
    }
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
    serializer.collect_map(entries)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UiPanelSpace {
    #[default]
    ScreenHud2D,
    WorldPanel3D,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum WorldPanel3dMode {
    #[default]
    Overlay,
    WorldLit, // Pre-Tonemap HDR with 3D scene depth test & volumetric fog!
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct VariantAxisDef {
    pub name: String,
    pub values: Vec<String>,
    pub default_value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct VariantOverrideRule {
    pub match_selector: String,
    pub target_name: String,
    #[serde(default)]
    #[serde(serialize_with = "serialize_sorted")]
    pub attrs: HashMap<String, String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub loc_key: Option<String>,
    #[serde(default)]
    pub visible: Option<bool>,
    #[serde(default)]
    pub motion_input: Option<(String, String)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiTemplateNode {
    pub tag: String,
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub classes: Vec<String>,
    pub inline_style: Option<String>,
    #[doc(hidden)]
    #[serde(skip)]
    pub style_plan: Option<std::sync::Arc<crate::style::prepared::InlinePlan>>,
    pub text: Option<String>,
    pub on_click: Option<String>,
    pub condition_expr: Option<String>,
    #[serde(default, serialize_with = "serialize_sorted")]
    pub bindings: HashMap<String, String>, // prop -> expr (e.g. "value" -> "Vm.HpRatio")
    #[serde(default, serialize_with = "serialize_sorted")]
    pub attrs: HashMap<String, String>,
    #[serde(default)]
    pub space: UiPanelSpace,
    #[serde(default)]
    pub screen_marker: Option<crate::UiScreenMarker>,
    #[serde(default)]
    pub world_mode: WorldPanel3dMode,
    #[serde(default = "default_world_pos")]
    pub world_pos: [f32; 3],
    #[serde(default = "default_world_size")]
    pub world_size: [f32; 2],
    /// Native AI Guide first-class metadata (`native-ai-guide-spec.md` §2.2)
    pub guide_id: Option<String>,
    pub guide_i18n_key: Option<String>,
    pub text_en: Option<String>,
    pub hot_target_id: Option<String>,
    pub reveal_chain: Option<String>,
    /// Componentized Localization bindings (`localization-and-ui-spec.md` `L10N-02`/`L10N-03`)
    pub loc_key: Option<String>,
    pub loc_args: Option<String>,
    pub loc_asset: Option<String>,
    #[serde(default)]
    pub variant_overrides: Vec<VariantOverrideRule>,
    #[serde(skip)]
    pub compiled_condition: Option<CompiledExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world_slot: Option<u32>,
    #[serde(skip)]
    pub compiled_bindings: HashMap<String, CompiledExpr>,
    #[serde(default, deserialize_with = "read_children")]
    pub children: Vec<UiTemplateNode>,
}

// Serde JSON arrays have no size hint. Give each wide, flat sibling list an
// empty Vec in preorder. Hints change only capacity, never which nodes to read.
// A scoped value keeps editor JSON and concurrent Cook loads independent.
thread_local! {
    static CHILD_CAPACITIES: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn read_children<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<UiTemplateNode>, D::Error> {
    let n = CHILD_CAPACITIES.with_borrow_mut(Vec::pop).unwrap_or(0);
    if n == 0 {
        return Vec::deserialize(d);
    }
    let mut v = Vec::with_capacity(n);
    Vec::deserialize_in_place(d, &mut v)?;
    Ok(v)
}

pub(crate) fn decode_template_json<T: serde::de::DeserializeOwned>(
    raw: &str,
) -> serde_json::Result<T> {
    let mut hints = Vec::new();
    if raw.len() >= 8192 {
        // Stop at the first unrecognised array. Skipping one (e.g. a JSON
        // escape in its key) could give a parent the hints for its children.
        let mut arrays = raw.split('[').peekable();
        while let Some(before) = arrays.next() {
            if !before.ends_with(",\"children\":") {
                break;
            }
            let Some(body) = arrays.peek().and_then(|s| s.strip_prefix("{\"tag\":")) else {
                break;
            };
            // Only scan to the next opening bracket. A nested list leaves
            // its parent a zero slot, preserving preorder in linear time.
            let n = body.split_once(']').map_or(0, |(items, _)| {
                1 + items
                    .split('}')
                    .skip(1)
                    .filter(|s| s.starts_with(",{\"tag\":"))
                    .take(16384)
                    .count()
            });
            hints.push(if (32..=16384).contains(&n) { n } else { 0 });
        }
        hints.reverse();
    }
    struct Restore(Vec<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CHILD_CAPACITIES.set(std::mem::take(&mut self.0));
        }
    }
    let _restore = Restore(CHILD_CAPACITIES.replace(hints));
    serde_json::from_str(raw)
}

// Cook leaves out default values without changing the JSON emitted for editor tools.
// Deserialize directly into UiTemplateNode. Keep the match exhaustive so adding a
// template field requires deciding how it should be stored in a cooked asset.
fn default_world_pos() -> [f32; 3] {
    [0.0, 1.5, 0.0]
}
fn default_world_size() -> [f32; 2] {
    [1.2, 0.5]
}

pub(crate) fn serialize_cooked_root<S: serde::Serializer>(
    node: &UiTemplateNode,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    struct Children<'a>(&'a [UiTemplateNode]);
    #[derive(Serialize)]
    struct Child<'a>(#[serde(serialize_with = "serialize_cooked_root")] &'a UiTemplateNode);
    impl Serialize for Children<'_> {
        fn serialize<T: serde::Serializer>(&self, s: T) -> Result<T::Ok, T::Error> {
            s.collect_seq(self.0.iter().map(Child))
        }
    }
    #[derive(Serialize)]
    struct Sorted<'a>(#[serde(serialize_with = "serialize_sorted")] &'a HashMap<String, String>);
    let UiTemplateNode {
        tag,
        id,
        classes,
        bindings,
        attrs,
        space,
        world_mode,
        world_pos,
        world_size,
        variant_overrides,
        children,
        compiled_bindings: _,
        compiled_condition: _,
        name,
        inline_style,
        style_plan: _,
        text,
        on_click,
        condition_expr,
        screen_marker,
        guide_id,
        guide_i18n_key,
        text_en,
        hot_target_id,
        reveal_chain,
        loc_key,
        loc_args,
        loc_asset,
        world_slot,
    } = node;
    let mut map = serializer.serialize_map(None)?;
    map.serialize_entry("tag", tag)?;
    map.serialize_entry("id", id)?;
    macro_rules! optional {
        ($($field:ident),*) => { $(if let Some(value) = $field {
            map.serialize_entry(stringify!($field), value)?;
        })* };
    }
    optional!(
        name,
        inline_style,
        text,
        on_click,
        condition_expr,
        screen_marker,
        guide_id,
        guide_i18n_key,
        text_en,
        hot_target_id,
        reveal_chain,
        loc_key,
        loc_args,
        loc_asset,
        world_slot
    );
    if !classes.is_empty() {
        map.serialize_entry("classes", classes)?;
    }
    if !bindings.is_empty() {
        map.serialize_entry("bindings", &Sorted(bindings))?;
    }
    if !attrs.is_empty() {
        map.serialize_entry("attrs", &Sorted(attrs))?;
    }
    if *space != UiPanelSpace::default() {
        map.serialize_entry("space", space)?;
    }
    if *world_mode != WorldPanel3dMode::default() {
        map.serialize_entry("world_mode", world_mode)?;
    }
    if world_pos.map(f32::to_bits) != default_world_pos().map(f32::to_bits) {
        map.serialize_entry("world_pos", world_pos)?;
    }
    if *world_size != default_world_size() {
        map.serialize_entry("world_size", world_size)?;
    }
    if !variant_overrides.is_empty() {
        map.serialize_entry("variant_overrides", variant_overrides)?;
    }
    if !children.is_empty() {
        map.serialize_entry("children", &Children(children))?;
    }
    map.end()
}

impl Default for UiTemplateNode {
    fn default() -> Self {
        Self::with_tag("Panel")
    }
}

impl UiTemplateNode {
    fn with_tag(tag: &str) -> Self {
        Self {
            tag: tag.into(),
            id: String::new(),
            name: None,
            classes: Vec::new(),
            inline_style: None,
            style_plan: None,
            text: None,
            on_click: None,
            condition_expr: None,
            bindings: HashMap::new(),
            attrs: HashMap::new(),
            space: UiPanelSpace::ScreenHud2D,
            screen_marker: None,
            world_mode: WorldPanel3dMode::Overlay,
            world_pos: default_world_pos(),
            world_size: default_world_size(),
            guide_id: None,
            guide_i18n_key: None,
            text_en: None,
            hot_target_id: None,
            reveal_chain: None,
            loc_key: None,
            loc_args: None,
            loc_asset: None,
            variant_overrides: Vec::new(),
            compiled_condition: None,
            world_slot: None,
            compiled_bindings: HashMap::new(),
            children: Vec::new(),
        }
    }
}

pub const LOCAL_TEMPLATE_SCOPE_PREFIXES: &[&str] = &["Node.", "Row.", "Cell.", "Graph.", "Grid."];

#[inline]
pub fn is_local_template_key(key: &str) -> bool {
    let k = key.trim().trim_start_matches('!');
    LOCAL_TEMPLATE_SCOPE_PREFIXES
        .iter()
        .any(|prefix| k.starts_with(prefix))
}

pub fn expr_references_local_template_scope(expr: &str) -> bool {
    let bytes = expr.as_bytes();
    for prefix in LOCAL_TEMPLATE_SCOPE_PREFIXES {
        let mut search_from = 0usize;
        while let Some(rel) = expr[search_from..].find(prefix) {
            let idx = search_from + rel;
            let boundary_ok =
                idx == 0 || !(bytes[idx - 1].is_ascii_alphanumeric() || bytes[idx - 1] == b'_');
            if boundary_ok {
                return true;
            }
            search_from = idx + prefix.len();
        }
    }
    false
}

impl UiTemplateNode {
    pub fn find_child_tag(&self, tag: &str) -> Option<&UiTemplateNode> {
        self.children
            .iter()
            .find(|c| c.tag.eq_ignore_ascii_case(tag))
    }

    pub fn find_children_tag(&self, tag: &str) -> Vec<&UiTemplateNode> {
        self.children
            .iter()
            .filter(|c| c.tag.eq_ignore_ascii_case(tag))
            .collect()
    }

    pub fn compile_expressions(&mut self) {
        self.compiled_condition = self
            .condition_expr
            .as_deref()
            .filter(|e| {
                !expr_references_local_template_scope(e) && CompiledExpr::looks_like_expr(e)
            })
            .and_then(CompiledExpr::parse);
        self.compiled_bindings.clear();
        for (prop, expr) in &self.bindings {
            if !expr_references_local_template_scope(expr) && CompiledExpr::looks_like_expr(expr) {
                if let Some(ce) = CompiledExpr::parse(expr) {
                    self.compiled_bindings.insert(prop.clone(), ce);
                }
            }
        }
        for ch in &mut self.children {
            ch.compile_expressions();
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiComponentDef {
    pub name: String,
    #[serde(default)]
    pub axes: Vec<VariantAxisDef>,
    #[serde(default)]
    pub state_flags: Vec<String>,
    #[serde(default)]
    pub prop_defaults: HashMap<String, String>,
    #[serde(default)]
    pub overrides: Vec<VariantOverrideRule>,
    pub template: UiTemplateNode,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UiComponentRegistry {
    pub components: HashMap<String, UiComponentDef>,
}

impl UiComponentRegistry {
    pub fn register_def(&mut self, def: UiComponentDef) {
        self.components.insert(def.name.clone(), def);
    }

    pub fn register_from_rhui(&mut self, src: &str) -> Result<Vec<String>, String> {
        let (defs, _) = parse_rhui_document(src)?;
        let mut names = Vec::with_capacity(defs.len());
        for d in defs {
            names.push(d.name.clone());
            self.register_def(d);
        }
        Ok(names)
    }

    pub fn validate_instance(
        &self,
        def: &UiComponentDef,
        inst: &UiTemplateNode,
    ) -> Result<HashMap<String, String>, String> {
        let mut resolved = def.prop_defaults.clone();
        for axis in &def.axes {
            let val = inst
                .attrs
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&axis.name))
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| axis.default_value.clone());
            if !axis.values.is_empty() && !axis.values.iter().any(|allowed| allowed == &val) {
                return Err(format!(
                    "Invalid value '{}' for VariantAxis '{}' on component '{}'; allowed: [{}]",
                    val,
                    axis.name,
                    def.name,
                    axis.values.join(", ")
                ));
            }
            resolved.insert(axis.name.clone(), val);
        }
        for (k, v) in &inst.attrs {
            resolved.insert(k.clone(), v.clone());
        }
        if let Some(ref txt) = inst.text {
            resolved
                .entry("label".into())
                .or_insert_with(|| txt.clone());
            resolved.entry("text".into()).or_insert_with(|| txt.clone());
        }
        Ok(resolved)
    }

    pub fn expand_tree(&self, root: &UiTemplateNode) -> Result<UiTemplateNode, String> {
        let mut out = root.clone();
        self.expand_in_place(&mut out, 0)?;
        out.compile_expressions();
        Ok(out)
    }

    // The tree is private to the caller until expansion succeeds. Clone only
    // component templates, never an ordinary node and its entire subtree.
    pub(crate) fn expand_in_place(
        &self,
        node: &mut UiTemplateNode,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 16 {
            return Err(format!(
                "Component expansion exceeded max depth (16) at <{}> ({})",
                node.tag, node.id
            ));
        }
        if let Some(def) = self.components.get(&node.tag).or_else(|| {
            self.components
                .values()
                .find(|c| c.name.eq_ignore_ascii_case(&node.tag))
        }) {
            let props = self.validate_instance(def, node)?;
            let mut expanded = def.template.clone();
            let inst_id = node.id.clone();

            // Apply edits to this copy only, before expanding nested components.
            let content = crate::instance::apply_edits(&mut expanded, node)?;
            substitute_and_scope(&mut expanded, &props, &inst_id, true, &content);

            // Overlay call-site attributes onto instantiated root
            expanded.id = inst_id;
            for cls in &node.classes {
                if !expanded.classes.iter().any(|c| c == cls) {
                    expanded.classes.push(cls.clone());
                }
            }
            if let Some(ref st) = node.inline_style {
                expanded.inline_style = Some(match expanded.inline_style.take() {
                    Some(base) if !base.trim().is_empty() => format!("{base}; {st}"),
                    _ => st.clone(),
                });
            }
            if node.on_click.is_some() {
                expanded.on_click = node.on_click.clone();
            }
            if node.condition_expr.is_some() {
                expanded.condition_expr = node.condition_expr.clone();
            }
            if node.guide_id.is_some() {
                expanded.guide_id = node.guide_id.clone();
            }
            if node.guide_i18n_key.is_some() {
                expanded.guide_i18n_key = node.guide_i18n_key.clone();
            }
            if node.text_en.is_some() {
                expanded.text_en = node.text_en.clone();
            }
            if node.hot_target_id.is_some() {
                expanded.hot_target_id = node.hot_target_id.clone();
            }
            if node.reveal_chain.is_some() {
                expanded.reveal_chain = node.reveal_chain.clone();
            }
            if let Some(ctx) = node.attrs.get("context") {
                expanded.attrs.insert("context".into(), ctx.clone());
            }
            for (k, v) in &props {
                expanded.attrs.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &node.bindings {
                expanded.bindings.insert(k.clone(), v.clone());
            }
            for axis in &def.axes {
                if let Some(v) = props.get(&axis.name) {
                    expanded.attrs.insert(axis.name.clone(), v.clone());
                }
            }
            for flag in &def.state_flags {
                if let Some(v) = node.attrs.get(flag) {
                    expanded.attrs.insert(flag.clone(), v.clone());
                }
            }
            expanded.variant_overrides.extend(def.overrides.clone());
            *node = expanded;
            return self.expand_children_rec(node, depth + 1);
        }
        self.expand_children_rec(node, depth)
    }

    fn expand_children_rec(&self, node: &mut UiTemplateNode, depth: usize) -> Result<(), String> {
        for ch in &mut node.children {
            self.expand_in_place(ch, depth + 1)?;
        }
        Ok(())
    }
}

fn substitute_props_str(input: &str, props: &HashMap<String, String>) -> String {
    if !input.contains('{') {
        return input.to_string();
    }
    let mut out = input.to_string();
    for (k, v) in props {
        let needle = format!("{{{k}}}");
        if out.contains(&needle) {
            out = out.replace(&needle, v);
        }
    }
    out
}

fn substitute_and_scope(
    node: &mut UiTemplateNode,
    props: &HashMap<String, String>,
    inst_id: &str,
    is_root: bool,
    slot_children: &[UiTemplateNode],
) {
    if !is_root {
        node.id = format!("{inst_id}__{}", node.id);
    }
    if let Some(ref mut n) = node.name {
        *n = substitute_props_str(n, props);
    }
    let mut next_classes = Vec::new();
    for c in &node.classes {
        let sub = substitute_props_str(c, props);
        for tok in sub.split_whitespace() {
            next_classes.push(tok.to_string());
        }
    }
    node.classes = next_classes;
    if let Some(ref mut s) = node.inline_style {
        *s = substitute_props_str(s, props);
    }
    for value in node
        .bindings
        .values_mut()
        .chain(node.on_click.iter_mut())
        .chain(node.condition_expr.iter_mut())
    {
        *value = substitute_props_str(value, props);
    }
    if let Some(ref mut t) = node.text {
        *t = substitute_props_str(t, props);
    }
    if let Some(ref mut lk) = node.loc_key {
        *lk = substitute_props_str(lk, props);
    }
    if let Some(ref mut la) = node.loc_args {
        *la = substitute_props_str(la, props);
    }
    if let Some(ref mut ls) = node.loc_asset {
        *ls = substitute_props_str(ls, props);
    }
    let old_attrs = std::mem::take(&mut node.attrs);
    for (k, v) in old_attrs {
        node.attrs.insert(k, substitute_props_str(&v, props));
    }
    // Check `loc_key` if substituted `text` became `@loc(...)`
    if node.loc_key.is_none() {
        if let Some(ref txt) = node.text.clone() {
            if let Some((lk, la)) = parse_at_loc_expr(txt) {
                node.loc_key = Some(lk);
                if node.loc_args.is_none() {
                    node.loc_args = la;
                }
                node.text = None;
            }
        }
    }

    let mut next_children = Vec::with_capacity(node.children.len());
    for mut ch in std::mem::take(&mut node.children) {
        if ch.tag.eq_ignore_ascii_case("Slot") {
            let name = ch.name.as_deref().unwrap_or("");
            let mut filled = false;
            for sc in slot_children
                .iter()
                .filter(|sc| sc.attrs.get("slot").map_or("", String::as_str) == name)
            {
                let mut child = sc.clone();
                child.attrs.remove("slot");
                next_children.push(child);
                filled = true;
            }
            if !filled {
                substitute_and_scope(&mut ch, props, inst_id, true, slot_children);
                next_children.extend(ch.children);
            }
        } else {
            substitute_and_scope(&mut ch, props, inst_id, false, slot_children);
            next_children.push(ch);
        }
    }
    node.children = next_children;
}

fn component_from_node(node: &UiTemplateNode) -> Result<UiComponentDef, String> {
    let comp_name = node
        .name
        .clone()
        .or_else(|| node.attrs.get("name").cloned())
        .unwrap_or_default()
        .trim()
        .to_string();
    if comp_name.is_empty() {
        return Err("<Component> requires a non-empty name attribute".into());
    }
    let mut axes = Vec::new();
    let mut state_flags = Vec::new();
    let mut prop_defaults = HashMap::new();
    let mut overrides = Vec::new();
    let mut template: Option<UiTemplateNode> = None;

    for sec in &node.children {
        let stag = sec.tag.to_ascii_lowercase();
        if stag == "props" {
            for p in &sec.children {
                let ptag = p.tag.to_ascii_lowercase();
                if ptag == "variantaxis" {
                    let aname = p
                        .name
                        .clone()
                        .or_else(|| p.attrs.get("name").cloned())
                        .unwrap_or_default();
                    if aname.is_empty() {
                        return Err(format!("<VariantAxis> in '{comp_name}' requires name"));
                    }
                    let values: Vec<String> = p
                        .attrs
                        .get("values")
                        .map(|s| {
                            s.split('|')
                                .map(|t| t.trim().to_string())
                                .filter(|t| !t.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    let default_value = p
                        .attrs
                        .get("default")
                        .cloned()
                        .or_else(|| values.first().cloned())
                        .unwrap_or_default();
                    prop_defaults.insert(aname.clone(), default_value.clone());
                    axes.push(VariantAxisDef {
                        name: aname,
                        values,
                        default_value,
                    });
                } else if ptag == "stateflags" {
                    if let Some(vals) = p.attrs.get("values") {
                        for f in vals.split('|').map(str::trim).filter(|s| !s.is_empty()) {
                            state_flags.push(f.to_string());
                        }
                    }
                } else if ptag == "prop" {
                    let pname = p
                        .name
                        .clone()
                        .or_else(|| p.attrs.get("name").cloned())
                        .unwrap_or_default();
                    if !pname.is_empty() {
                        let def_val = p.attrs.get("default").cloned().unwrap_or_default();
                        prop_defaults.insert(pname, def_val);
                    }
                }
            }
        } else if stag == "overrides" {
            for w in &sec.children {
                if !w.tag.eq_ignore_ascii_case("When") {
                    continue;
                }
                let match_selector = w.attrs.get("match").cloned().unwrap_or_default();
                let target_name = w
                    .attrs
                    .get("target")
                    .or_else(|| w.name.as_ref())
                    .cloned()
                    .unwrap_or_default();
                if match_selector.is_empty() || target_name.is_empty() {
                    return Err(format!(
                        "<When> in component '{comp_name}' requires non-empty match and target"
                    ));
                }
                let visible = w
                    .attrs
                    .get("visible")
                    .map(|v| !matches!(v.to_ascii_lowercase().as_str(), "false" | "0" | "none"));
                let motion_input = w
                    .attrs
                    .get("motion-input")
                    .and_then(|s| s.split_once('='))
                    .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()));
                let mut rule_attrs = HashMap::new();
                for (k, v) in &w.attrs {
                    if !matches!(k.as_str(), "match" | "target" | "visible" | "motion-input") {
                        rule_attrs.insert(k.clone(), v.clone());
                    }
                }
                if let Some(ref la) = w.loc_asset {
                    rule_attrs.insert("loc-asset".into(), la.clone());
                }
                overrides.push(VariantOverrideRule {
                    match_selector,
                    target_name,
                    attrs: rule_attrs,
                    text: w.text.clone(),
                    loc_key: w.loc_key.clone(),
                    visible,
                    motion_input,
                });
            }
        } else if stag == "template" {
            template = sec.children.first().cloned();
        }
    }

    let mut tpl = template.ok_or_else(|| {
        format!("<Component name=\"{comp_name}\"> missing <Template> child element")
    })?;
    if let Some(ty) = node.attrs.get("context-type") {
        if ty != "Entity" {
            return Err(format!("unknown context type {ty}"));
        }
        tpl.attrs.insert("context-type".into(), ty.clone());
    }
    Ok(UiComponentDef {
        name: comp_name,
        axes,
        state_flags,
        prop_defaults,
        overrides,
        template: tpl,
    })
}

/// Parses `@loc(key)` or `@loc(key, count=3, name=Vm.Name)` shorthand into `(key, optional_args)`.
pub fn parse_at_loc_expr(raw: &str) -> Option<(String, Option<String>)> {
    let t = raw.trim();
    let inner = t.strip_prefix("@loc(")?.strip_suffix(')')?.trim();
    if inner.is_empty() {
        return None;
    }
    if let Some((k, rest)) = inner.split_once(',') {
        let key = k.trim().trim_matches('"').trim_matches('\'').to_string();
        let args = rest.trim();
        if key.is_empty() {
            return None;
        }
        Some((
            key,
            if args.is_empty() {
                None
            } else {
                Some(args.to_string())
            },
        ))
    } else {
        let key = inner.trim_matches('"').trim_matches('\'').to_string();
        if key.is_empty() {
            None
        } else {
            Some((key, None))
        }
    }
}

/// Parses `@loc_asset(logical_key)` shorthand into `logical_key`.
pub fn parse_at_loc_asset_expr(raw: &str) -> Option<String> {
    let t = raw.trim();
    let inner = t.strip_prefix("@loc_asset(")?.strip_suffix(')')?.trim();
    let key = inner.trim_matches('"').trim_matches('\'').to_string();
    if key.is_empty() { None } else { Some(key) }
}

/// Reactive ViewModel bag supplied by C# (`RHEngine.UI`) or Rust gameplay systems.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UiViewModel {
    pub bools: HashMap<String, bool>,
    pub floats: HashMap<String, f32>,
    pub strings: HashMap<String, String>,
    pub list_counts: HashMap<String, usize>,
    #[serde(default)]
    pub lists: HashMap<String, Vec<String>>,
    #[serde(skip)]
    pub version: u64,
    #[serde(skip)]
    pub dirty_keys: HashSet<String>,
}

impl UiViewModel {
    #[inline]
    fn bump(&mut self, key: String) {
        self.version = self.version.wrapping_add(1).max(1);
        self.dirty_keys.insert(key);
    }

    pub fn take_dirty_keys(&mut self) -> HashSet<String> {
        std::mem::take(&mut self.dirty_keys)
    }

    pub fn set_bool(&mut self, k: impl Into<String>, v: bool) {
        let key = k.into();
        if self.bools.get(&key) != Some(&v) {
            self.bools.insert(key.clone(), v);
            self.bump(key);
        }
    }
    pub fn set_float(&mut self, k: impl Into<String>, v: f32) {
        let key = k.into();
        if self
            .floats
            .get(&key)
            .is_none_or(|&old| old.to_bits() != v.to_bits())
        {
            self.floats.insert(key.clone(), v);
            self.bump(key);
        }
    }
    pub fn set_string(&mut self, k: impl Into<String>, v: impl Into<String>) {
        let key = k.into();
        let val = v.into();
        if self.strings.get(&key).is_none_or(|old| old != &val) {
            self.strings.insert(key.clone(), val);
            self.bump(key);
        }
    }
    pub fn set_list_count(&mut self, k: impl Into<String>, count: usize) {
        let key = k.into();
        if self.list_counts.get(&key) != Some(&count) {
            self.list_counts.insert(key.clone(), count);
            self.bump(key);
        }
    }
    pub fn set_list(&mut self, k: impl Into<String>, items: Vec<String>) {
        let key = k.into();
        let same_count = self.list_counts.get(&key) == Some(&items.len());
        let same_items = same_count && self.lists.get(&key).is_some_and(|old| old == &items);
        if !same_items {
            self.list_counts.insert(key.clone(), items.len());
            self.lists.insert(key.clone(), items);
            self.bump(key);
        }
    }

    pub fn eval_bool(&self, expr: &str) -> bool {
        let e = expr.trim();
        if let Some(inner) = e.strip_prefix('!') {
            if !CompiledExpr::looks_like_expr(inner) {
                return !self.eval_bool(inner);
            }
        }
        if !CompiledExpr::looks_like_expr(e) {
            if let Some(&b) = self.bools.get(e) {
                return b;
            }
            if let Some(&f) = self.floats.get(e) {
                return f != 0.0;
            }
            return e.eq_ignore_ascii_case("true");
        }
        if let Some(ce) = CompiledExpr::parse(e) {
            return ce.eval_bool(self);
        }
        false
    }

    pub fn eval_float(&self, expr: &str) -> Option<f32> {
        let e = expr.trim();
        if !CompiledExpr::looks_like_expr(e) {
            if let Some(&f) = self.floats.get(e) {
                return Some(f);
            }
            if let Some(s) = self.strings.get(e) {
                if let Ok(f) = s.trim().parse::<f32>() {
                    return Some(f);
                }
            }
            return e.parse::<f32>().ok();
        }
        if let Some(ce) = CompiledExpr::parse(e) {
            return ce.eval_float(self);
        }
        e.parse::<f32>().ok()
    }

    pub fn interpolate_text(&self, template: &str) -> String {
        // Values are opaque data, including literal template delimiters.
        let mut out = String::with_capacity(template.len());
        let mut rest = template;
        while let Some(s) = rest.find("{{") {
            let Some(e_rel) = rest[s + 2..].find("}}") else {
                break;
            };
            out.push_str(&rest[..s]);
            let key = rest[s + 2..s + 2 + e_rel].trim();
            let val = if let Some(sv) = self.strings.get(key) {
                sv.clone()
            } else if let Some(&fv) = self.floats.get(key) {
                format!("{fv:.2}")
            } else if let Some(&bv) = self.bools.get(key) {
                bv.to_string()
            } else {
                String::new()
            };
            out.push_str(&val);
            rest = &rest[s + 4 + e_rel..];
        }
        out.push_str(rest);
        out
    }
}

/// Decodes standard XML character entities (`&lt;`, `&gt;`, `&amp;`, `&quot;`, `&apos;`).
pub fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Parses a `.rhui` document containing zero or more `<Component>` definitions and an optional root UI element.
pub fn parse_rhui_document(
    src: &str,
) -> Result<(Vec<UiComponentDef>, Option<UiTemplateNode>), String> {
    let (defs, mut root) = parse_uncompiled_document(src)?;
    if let Some(ref mut r) = root {
        r.compile_expressions();
    }
    Ok((defs, root))
}

// VM code is deliberately excluded from cooked assets. Compile it once, on
// the fully expanded template that will actually be used for display.
pub(crate) fn parse_uncompiled_document(
    src: &str,
) -> Result<(Vec<UiComponentDef>, Option<UiTemplateNode>), String> {
    parse_replacement_document(src, None)
}

pub(crate) fn parse_replacement_document(
    src: &str,
    prior: Option<&UiTemplateNode>,
) -> Result<(Vec<UiComponentDef>, Option<UiTemplateNode>), String> {
    let mut p = RhuiParser {
        src,
        pos: 0,
        auto_id: 0,
    };
    let mut defs = Vec::new();
    let mut root: Option<UiTemplateNode> = None;
    loop {
        p.skip_ws_and_comments();
        if p.rest().is_empty() {
            break;
        }
        let elem = p.parse_element(prior)?;
        if elem.tag.eq_ignore_ascii_case("Component") {
            defs.push(component_from_node(&elem)?);
        } else if root.is_none() {
            root = Some(elem);
        } else {
            return Err(format!(
                "Unexpected second root element <{}> in .rhui",
                elem.tag
            ));
        }
    }
    Ok((defs, root))
}

/// Parses a plain-text `.rhui` XML-like template into a `UiTemplateNode` tree.
pub fn parse_rhui(src: &str) -> Result<UiTemplateNode, String> {
    let (_, root) = parse_rhui_document(src)?;
    root.ok_or_else(|| "Expected root element in .rhui template".to_string())
}

struct RhuiParser<'a> {
    src: &'a str,
    pos: usize,
    auto_id: u32,
}

impl<'a> RhuiParser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            let before = self.pos;
            while let Some(ch) = self.rest().chars().next() {
                if ch.is_ascii_whitespace() {
                    self.pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if self.rest().starts_with("<!--") {
                if let Some(end) = self.rest().find("-->") {
                    self.pos += end + 3;
                } else {
                    self.pos = self.src.len();
                }
            }
            if self.pos == before {
                break;
            }
        }
    }

    fn parse_element(&mut self, prior: Option<&UiTemplateNode>) -> Result<UiTemplateNode, String> {
        self.skip_ws_and_comments();
        if !self.rest().starts_with('<') {
            return Err(format!("Expected '<' at byte {}", self.pos));
        }
        self.pos += 1;
        let tag = self.read_ident();
        if tag.is_empty() {
            return Err(format!("Empty tag name at byte {}", self.pos));
        }
        self.auto_id += 1;
        let mut explicit_id = None;
        let mut node = UiTemplateNode::with_tag(tag);
        if tag == "WorldPanel3D" {
            node.space = UiPanelSpace::WorldPanel3D;
        }

        // Parse attributes
        loop {
            self.skip_ws_and_comments();
            if self.rest().is_empty()
                || self.rest().starts_with("/>")
                || self.rest().starts_with('>')
            {
                break;
            }
            let attr_name = self.read_attr_name();
            if attr_name.is_empty() {
                break;
            }
            self.skip_ws_and_comments();
            let val = if self.rest().starts_with('=') {
                self.pos += 1;
                self.skip_ws_and_comments();
                self.read_attr_value()?
            } else {
                "true".to_string()
            };
            match attr_name {
                "id" => explicit_id = Some(val),
                "name" => node.name = Some(val),
                "class" => {
                    node.classes = val.split_whitespace().map(String::from).collect();
                }
                "style" => node.inline_style = Some(val),
                "if" => node.condition_expr = Some(val),
                "@click" | "on-click" => node.on_click = Some(val),
                "text" => node.text = Some(val),
                "guide-id" | "guide_id" => node.guide_id = Some(val),
                "guide-i18n-key" | "guide_i18n_key" => node.guide_i18n_key = Some(val),
                "guide-text-en" | "guide_text_en" => node.text_en = Some(val),
                "guide-hot-target" | "guide_hot_target" => node.hot_target_id = Some(val),
                "guide-reveal" | "guide_reveal" => node.reveal_chain = Some(val),
                "loc-key" => node.loc_key = Some(val),
                "loc-args" => node.loc_args = Some(val),
                "loc-asset" => {
                    let k = parse_at_loc_asset_expr(&val).unwrap_or(val);
                    node.loc_asset = Some(k);
                }
                "src" | "asset" => {
                    if let Some(lk) = parse_at_loc_asset_expr(&val) {
                        node.loc_asset = Some(lk);
                    } else {
                        node.attrs.insert(attr_name.to_owned(), val);
                    }
                }
                "world-mode" => {
                    node.world_mode = if val.eq_ignore_ascii_case("WorldLit") {
                        WorldPanel3dMode::WorldLit
                    } else {
                        WorldPanel3dMode::Overlay
                    };
                }
                "world-pos" => {
                    let v: Vec<f32> = val
                        .split(',')
                        .filter_map(|x| x.trim().parse().ok())
                        .collect();
                    if v.len() >= 3 {
                        node.world_pos = [v[0], v[1], v[2]];
                    }
                }
                "world-size" => {
                    let v: Vec<f32> = val
                        .split(',')
                        .filter_map(|x| x.trim().parse().ok())
                        .collect();
                    if v.len() >= 2 {
                        node.world_size = [v[0], v[1]];
                    }
                }
                other => {
                    if let Some(prop) = other.strip_prefix(':') {
                        node.bindings.insert(prop.to_string(), val);
                    } else {
                        node.attrs.insert(other.to_string(), val);
                    }
                }
            }
        }

        // Generated IDs retain document order, including explicitly named nodes.
        node.id =
            explicit_id.unwrap_or_else(|| format!("{}_{}", tag.to_ascii_lowercase(), self.auto_id));
        node.screen_marker = crate::UiScreenMarker::parse(&node.attrs, &node.id)?;
        if let Some(semantic) = node.attrs.get("graph-src")
            && (!node.tag.eq_ignore_ascii_case("TexturePreview") || semantic.trim().is_empty())
        {
            return Err(format!(
                "{}: graph-src requires a named color on a TexturePreview",
                node.id
            ));
        }
        if node.screen_marker.is_some() && node.space == UiPanelSpace::WorldPanel3D {
            return Err(format!(
                "{}: WorldPanel3D cannot also specify screen-marker",
                node.id
            ));
        }
        if self.rest().starts_with("/>") {
            self.pos += 2;
            return Ok(node);
        }
        if !self.rest().starts_with('>') {
            return Err(format!("Expected '>' closing <{tag}> at byte {}", self.pos));
        }
        self.pos += 1;

        // Special case: <Text> preserves inline rich-text markup (<color=...>, <b>, <wave>, <icon=.../>) verbatim until </Text>,
        // and <RichTextEditor>/<CodeEditor> preserve exact multi-line text (including '\n' line breaks) until closing tag!
        if tag.eq_ignore_ascii_case("RichTextEditor") || tag.eq_ignore_ascii_case("CodeEditor") {
            let close_tag = format!("</{tag}>");
            if let Some(end_rel) = self.rest().find(&close_tag) {
                let raw = decode_xml_entities(&self.rest()[..end_rel]);
                if !raw.is_empty() && node.text.is_none() {
                    node.text = Some(raw);
                }
                self.pos += end_rel + close_tag.len();
                return Ok(node);
            }
        }
        if tag.eq_ignore_ascii_case("Text") || tag.eq_ignore_ascii_case("Label") {
            let close_tag = format!("</{tag}>");
            if let Some(end_rel) = self.rest().find(&close_tag) {
                let raw = self.rest()[..end_rel].trim().to_string();
                if !raw.is_empty() {
                    if node.loc_key.is_none() {
                        if let Some((lk, la)) = parse_at_loc_expr(&raw) {
                            node.loc_key = Some(lk);
                            if node.loc_args.is_none() {
                                node.loc_args = la;
                            }
                        } else {
                            node.text = Some(raw);
                        }
                    } else {
                        node.text = Some(raw);
                    }
                }
                self.pos += end_rel + close_tag.len();
                return Ok(node);
            }
        }

        // Only borrow a size hint. Reparse every child even when IDs and order match.
        let prior = prior.filter(|old| old.tag == tag && old.id == node.id);
        // Parse child nodes & optional text content
        let mut text_buf = String::new();
        loop {
            self.skip_ws_and_comments();
            if self.rest().is_empty() {
                break;
            }
            if self.rest().starts_with("</") {
                if let Some(gt) = self.rest().find('>') {
                    self.pos += gt + 1;
                }
                break;
            }
            if self.rest().starts_with('<') {
                if node.children.is_empty() {
                    let hint = prior.map_or(0, |old| old.children.len());
                    if hint >= 32 {
                        node.children
                            .reserve_exact(hint.min(self.rest().len() / 8).min(16384));
                    }
                } else if node.children.len() == 32 && node.children.capacity() == 32 {
                    // Cold documents have no previous shape. Look ahead once on a
                    // wide run of self-closing siblings. Never advance the cursor.
                    let run = self
                        .rest()
                        .split('<')
                        .skip(1)
                        .take_while(|s| !s.starts_with(['!', '/']) && s.trim_end().ends_with("/>"))
                        .take(16384)
                        .count();
                    if (96..=16352).contains(&run) {
                        node.children.reserve_exact(run);
                    }
                }
                let old = prior.and_then(|n| n.children.get(node.children.len()));
                let child = self.parse_element(old)?;
                node.children.push(child);
            } else {
                let next_lt = self.rest().find('<').unwrap_or(self.rest().len());
                let chunk = self.rest()[..next_lt].trim();
                if !chunk.is_empty() {
                    if !text_buf.is_empty() {
                        text_buf.push(' ');
                    }
                    text_buf.push_str(chunk);
                }
                self.pos += next_lt;
            }
        }
        if node.text.is_none() && !text_buf.is_empty() {
            let decoded = decode_xml_entities(&text_buf);
            if node.loc_key.is_none() {
                if let Some((lk, la)) = parse_at_loc_expr(&decoded) {
                    node.loc_key = Some(lk);
                    if node.loc_args.is_none() {
                        node.loc_args = la;
                    }
                } else {
                    node.text = Some(decoded);
                }
            } else {
                node.text = Some(decoded);
            }
        }
        if let Some(ref existing_txt) = node.text {
            if node.loc_key.is_none() {
                if let Some((lk, la)) = parse_at_loc_expr(existing_txt) {
                    node.loc_key = Some(lk);
                    if node.loc_args.is_none() {
                        node.loc_args = la;
                    }
                    node.text = None;
                }
            }
        }
        Ok(node)
    }

    fn read_ident(&mut self) -> &'a str {
        let start = self.pos;
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        &self.src[start..self.pos]
    }

    fn read_attr_name(&mut self) -> &'a str {
        let start = self.pos;
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ':' | '@' | '.') {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        &self.src[start..self.pos]
    }

    fn read_attr_value(&mut self) -> Result<String, String> {
        let Some(quote) = self.rest().chars().next() else {
            return Err("EOF reading attr value".into());
        };
        if quote == '"' || quote == '\'' {
            self.pos += 1;
            let input = self.rest();
            let end = input.find(quote).ok_or("Unterminated attribute quote")?;
            self.pos += end + 1;
            Ok(decode_xml_entities(&input[..end]))
        } else {
            let start = self.pos;
            while let Some(ch) = self.rest().chars().next() {
                if ch.is_ascii_whitespace() || ch == '>' || ch == '/' {
                    break;
                }
                self.pos += ch.len_utf8();
            }
            Ok(decode_xml_entities(&self.src[start..self.pos]))
        }
    }
}
