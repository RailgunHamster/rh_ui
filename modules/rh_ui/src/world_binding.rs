//! Compile once at Cook or live-edit time. All frame reads share one publication.
//! The plan contains no type names, field names, paths, offsets or mutable World pointers.
use crate::PersistentEntityId as Id;
use crate::data::{DataSource, FieldKey, ReadCursor, Schema, Snapshot, key};
use crate::{
    UiComponentRegistry, UiComputedStyle, UiLength, UiTemplateNode as Node, UniversalUiRuntime,
    parse_rhui_document,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fmt::Write,
    sync::{Arc, Weak},
};

mod expression;
mod functions;
use expression::{Inputs, Op, check};
use functions::{Callback, Import};
pub use functions::{UiFunctionModule, UiFunctionSchema, UiFunctions, UiType};
pub(crate) const MAGIC: &str = "RHUIB1\n";
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Context {
    key: u64,
    fallback: Id,
}
fn context(name: &str) -> Result<Context, String> {
    let fallback = if let Some(s) = name
        .strip_prefix("Data.")
        .or_else(|| name.strip_prefix("World."))
    {
        if s.is_empty() || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return Err(format!("invalid context {name}"));
        }
        Id::from_name(s)
    } else if let Some(uuid) = name.strip_prefix("entity/") {
        Id::parse(uuid).map_err(|_| format!("invalid entity identity {name}"))?
    } else {
        return Err(format!(
            "expected Data.<name>, World.<name> or entity/<uuid>, got {name}"
        ));
    };
    Ok(Context {
        key: key(name),
        fallback,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Source {
    context: Context,
    field: FieldKey,
    lane: u8,
}
impl Source {
    fn valid(&self) -> bool {
        match self.field.kind {
            1..=11 => self.lane == 0,
            12..=15 => self.lane < (self.field.kind - 10).min(4) as u8,
            _ => false,
        }
    }
    fn number(&self, b: &[u8]) -> Option<f64> {
        macro_rules! read {
            ($t:ty) => {
                <$t>::from_le_bytes(b.try_into().ok()?) as f64
            };
        }
        let v = match self.field.kind {
            1 => read!(u8),
            2 => read!(i8),
            3 => (*b.first()? != 0) as u8 as f64,
            4 => read!(u16),
            5 => read!(i16),
            6 => read!(i32),
            7 => read!(u32),
            8 => read!(i64),
            9 => read!(u64),
            10 => read!(f32),
            11 => read!(f64),
            12..=15 => {
                let i = self.lane as usize * 4;
                f32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as f64
            }
            _ => return None,
        };
        v.is_finite().then_some(v)
    }
}
// Keep a field read, a constant and one operator inline. Larger expressions
// and multi-property controls spill to the heap without a change to the asset.
type Code = smallvec::SmallVec<[Op; 3]>;
#[derive(PartialEq, Serialize, Deserialize)]
enum Piece {
    Literal(String),
    Expr(Code),
    Format {
        code: Code,
        digits: u8,
        percent: bool,
    },
    Localized {
        key: String,
        args: Vec<(String, Code)>,
    },
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
enum Prop {
    Visible, // Structural if
    LocalIf, // Cook candidate, checked again against the resolved parent and style
    Show,
    Collapse,
    Fill,
    Opacity,
    Emissive,
    Material,
    WidthPct,
    Left,
    Top,
    Width,
    Height,
}
impl Prop {
    fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "ring-fill" | "progress" | "value" => Self::Fill,
            "visible" => Self::Show,
            "collapsed" => Self::Collapse,
            "opacity" => Self::Opacity,
            "emissive" => Self::Emissive,
            "mat-param0" => Self::Material,
            "width-pct" => Self::WidthPct,
            "left-px" => Self::Left,
            "top-px" => Self::Top,
            "width-px" => Self::Width,
            "height-px" => Self::Height,
            _ => return Err(format!("unsupported bound property {s}")),
        })
    }
    fn boolean(self) -> bool {
        matches!(
            self,
            Self::Visible | Self::LocalIf | Self::Show | Self::Collapse
        )
    }
    fn paint(self) -> bool {
        matches!(
            self,
            Self::Fill | Self::Opacity | Self::Material | Self::Emissive
        )
    }
}
#[derive(Default, PartialEq, Serialize, Deserialize)]
struct Target {
    properties: smallvec::SmallVec<[(Prop, Code); 1]>,
    text: Vec<Piece>,
}
#[derive(Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Program {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    imports: Vec<Import>,
    sources: Vec<Source>,
    targets: Vec<Target>,
}
#[derive(Serialize, Deserialize)]
struct Asset {
    #[serde(serialize_with = "crate::rhui::serialize_cooked_root")]
    root: Node,
    program: Program,
    styles: crate::style::prepared::PreparedStyles,
}

impl Asset {
    // The cooker always emits these three fields in order. Use the separators
    // only as hints: each entire value must pass its normal serde decoder. An
    // ambiguous boundary, thread creation failure or noncanonical JSON takes
    // the usual path. Only owned data crosses the join, before World linking.
    fn decode_sections(raw: &str) -> Option<Self> {
        if raw.len() < 512 * 1024 || std::thread::available_parallelism().ok()?.get() < 2 {
            return None;
        }
        let fields = raw.strip_prefix("{\"root\":")?.strip_suffix('}')?;
        let (root, rest) = fields.split_once(",\"program\":")?;
        let (program, styles) = rest.rsplit_once(",\"styles\":")?;
        // Decode styles alongside the smaller section. Independent bindings
        // can make the program larger than the entire node tree.
        let worker_styles = program.len() <= root.len();
        let parse_styles = || serde_json::from_str(styles);
        std::thread::scope(|scope| {
            let task = std::thread::Builder::new()
                .spawn_scoped(scope, || {
                    (
                        serde_json::from_str(program),
                        worker_styles.then(parse_styles),
                    )
                })
                .ok()?;
            let root = crate::rhui::decode_template_json(root);
            let local = (!worker_styles).then(parse_styles);
            let (program, remote) = task.join().ok()?;
            Some(Self {
                root: root.ok()?,
                program: program.ok()?,
                styles: local.or(remote)?.ok()?,
            })
        })
    }

    fn decode(raw: &str) -> Result<(Node, Program), String> {
        let Self {
            mut root,
            program,
            styles,
        } = match Self::decode_sections(raw) {
            Some(asset) => asset,
            None => crate::rhui::decode_template_json(raw)
                .map_err(|e| format!("invalid RHUIB1: {e}"))?,
        };
        styles.link(&mut root)?;
        Ok((root, program))
    }
}

// Limited to one traversal and one schema catalog. Resolution of a field
// path can be shared, but the context and vector lane are part of a read.
#[derive(Default)]
struct ReadIndex {
    paths: hashbrown::HashMap<String, (FieldKey, u8)>,
    inputs: hashbrown::HashMap<(Context, u64, u32, u64, u32, u8), u16>,
}

impl ReadIndex {
    fn resolve(
        &mut self,
        inputs: &mut Vec<Source>,
        schemas: &[Schema],
        context: Context,
        path: &str,
    ) -> Result<Op, String> {
        let (field, lane) = if let Some(&pair) = self.paths.get(path) {
            pair
        } else {
            let pair = Self::resolve_field(schemas, path)?;
            self.paths.insert(path.to_owned(), pair);
            pair
        };
        let source = Source {
            context,
            field,
            lane,
        };
        if !source.valid() {
            return Err(format!("invalid lane {path}"));
        }
        // Number in traversal order, never by hash table iteration.
        let key = (
            context,
            field.component,
            field.version,
            field.field,
            field.kind,
            lane,
        );
        let index = match self.inputs.entry(key) {
            hashbrown::hash_map::Entry::Occupied(e) => *e.get(),
            hashbrown::hash_map::Entry::Vacant(e) => {
                let slot = u16::try_from(inputs.len()).map_err(|_| "too many UI dependencies")?;
                inputs.push(source);
                e.insert(slot);
                slot
            }
        };
        Ok(Op::Read(index))
    }

    fn resolve_field(schemas: &[Schema], path: &str) -> Result<(FieldKey, u8), String> {
        let parts: Vec<_> = path.split('.').collect();
        if parts.len() < 2 {
            return Err(format!("expected Component.Field: {path}"));
        }
        let mut candidates = Vec::new();
        for n in [1usize, 2] {
            if parts.len() <= n {
                continue;
            }
            let name = parts[..parts.len() - n].join(".");
            let exact = schemas.iter().any(|s| s.type_name == name);
            for s in schemas.iter().filter(|s| {
                if exact {
                    s.type_name == name
                } else {
                    s.type_name.rsplit('.').next() == Some(name.as_str())
                }
            }) {
                candidates.push((s, n));
            }
        }
        let [(s, n)] = candidates.as_slice() else {
            return Err(format!("missing or ambiguous schema {path}"));
        };
        let field = parts[parts.len() - n];
        let f = s
            .fields
            .iter()
            .find(|f| f.name == field)
            .ok_or_else(|| format!("unknown field {path}"))?;
        let kind = f.kind as u32;
        let lane = if *n == 2 {
            if !(12..=15).contains(&kind) {
                return Err(format!("not a vector: {path}"));
            }
            match parts.last().unwrap().to_ascii_lowercase().as_str() {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                "w" => 3,
                _ => return Err(format!("invalid vector lane {path}")),
            }
        } else {
            if kind >= 12 {
                return Err(format!("expected scalar or vector lane: {path}"));
            }
            0
        };
        Ok((
            FieldKey {
                component: key(&s.type_name),
                version: s.schema_version,
                field: key(field),
                kind,
            },
            lane,
        ))
    }
}

impl Program {
    fn visit(
        &mut self,
        node: &mut Node,
        schemas: &[Schema],
        parent: Option<Context>,
        catalog: &[UiFunctionSchema],
        syntax: &mut expression::Syntax,
    ) -> Result<(), String> {
        let scope = if let Some(c) = node.attrs.get("context").filter(|c| {
            c.starts_with("Data.") || c.starts_with("World.") || c.starts_with("entity/")
        }) {
            let ctx = context(c)?;
            node.attrs.remove("context");
            Some(ctx)
        } else {
            parent
        };
        if node.attrs.remove("context-type").is_some() && scope.is_none() {
            return Err(format!("{} requires an Entity context", node.id));
        }
        if let Some(ctx) = scope {
            let mut t = Target::default();
            let mut loc_args = vec![];
            // Keep deterministic property order without cloning keys or looking them up again.
            // VM bindings stay in the template for late evaluation.
            let is_vm = |s: &str| s.trim_start().starts_with("Vm.");
            let mut fields: smallvec::SmallVec<[(&String, &String); 2]> =
                node.bindings.iter().filter(|(_, s)| !is_vm(s)).collect();
            fields.sort_unstable_by_key(|&(name, _)| name);
            for (p, src) in fields {
                let code = self
                    .compile(schemas, ctx, src, catalog, syntax)
                    .map_err(|e| format!("{} :{p} {e}", node.id))?;
                if let Some(name) = p.strip_prefix("loc-arg-") {
                    if name.is_empty()
                        || !name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                        || check(&code, &self.sources, &self.imports)?
                    {
                        return Err(format!(
                            "{} invalid numeric localization argument {name}",
                            node.id
                        ));
                    }
                    loc_args.push((name.to_owned(), code));
                    node.compiled_bindings.remove(p);
                    continue;
                }
                let prop = Prop::parse(p)?;
                if check(&code, &self.sources, &self.imports)? != prop.boolean() {
                    return Err(format!(
                        "expected {} property {p}",
                        if prop.boolean() { "boolean" } else { "numeric" }
                    ));
                }
                t.properties.push((prop, code));
                node.compiled_bindings.remove(p);
            }
            node.bindings.retain(|_, src| is_vm(src));
            if let Some(s) = node
                .condition_expr
                .as_ref()
                .filter(|s| !s.trim_start().starts_with("Vm."))
            {
                let code = self
                    .compile(schemas, ctx, s, catalog, syntax)
                    .map_err(|e| format!("{} if {e}", node.id))?;
                if !check(&code, &self.sources, &self.imports)? {
                    return Err(format!("if requires bool: {s}"));
                }
                t.properties.push((Prop::Visible, code));
                node.condition_expr = None;
                node.compiled_condition = None;
            }
            if let Some(raw) = node
                .text
                .as_deref()
                .or_else(|| node.attrs.get("text").map(String::as_str))
            {
                let mut pieces = raw
                    .split("{{")
                    .skip(1)
                    .map(|expr| expr.trim_start().starts_with("Vm."));
                if let Some(is_vm) = pieces.next() {
                    if pieces.any(|v| v != is_vm) {
                        return Err("split mixed World/VM text across two nodes".into());
                    }
                }
            }
            if let Some(raw) = node
                .text
                .as_deref()
                .or_else(|| node.attrs.get("text").map(String::as_str))
                .filter(|s| {
                    s.split_once("{{")
                        .is_some_and(|(_, body)| !body.trim_start().starts_with("Vm."))
                })
            {
                let mut rest = raw;
                while let Some((prefix, body)) = rest.split_once("{{") {
                    let (expr, end) = expression::text_end(body)?;
                    let expr = crate::rhui::decode_xml_entities(expr);
                    t.text.push(Piece::Literal(prefix.into()));
                    let (body, format) = expression::format_spec(&expr)
                        .map_err(|e| format!("{} text {e}", node.id))?;
                    let code = self
                        .compile(schemas, ctx, body, catalog, syntax)
                        .map_err(|e| format!("{} text {e}", node.id))?;
                    t.text.push(if let Some((digits, percent)) = format {
                        if check(&code, &self.sources, &self.imports)? {
                            return Err(format!("{} expected numeric text value", node.id));
                        }
                        Piece::Format {
                            code,
                            digits,
                            percent,
                        }
                    } else {
                        Piece::Expr(code)
                    });
                    rest = end;
                }
                if !rest.is_empty() {
                    t.text.push(Piece::Literal(rest.into()))
                }
                node.text = None;
                node.attrs.remove("text");
                node.attrs.remove("bind-text");
            }
            if !loc_args.is_empty() {
                let key = node
                    .loc_key
                    .clone()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("{} requires loc-key", node.id))?;
                if node.loc_args.is_some() || !t.text.is_empty() {
                    return Err(format!(
                        "{} split dynamic loc arguments and inline text or loc-args",
                        node.id
                    ));
                }
                t.text.push(Piece::Localized {
                    key,
                    args: loc_args,
                });
            }
            if !t.text.is_empty() || !t.properties.is_empty() {
                if let [(p @ Prop::Visible, _)] = t.properties.as_mut_slice()
                    && t.text.is_empty()
                    && local_if_candidate(node)
                {
                    *p = Prop::LocalIf;
                }
                node.world_slot = Some(self.targets.len() as u32);
                self.targets.push(t);
            }
        }
        for ch in &mut node.children {
            self.visit(ch, schemas, scope, catalog, syntax)
                .map_err(|e| format!("{}: {e}", ch.id))?
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Impact {
    Same,
    Fill,
    Paint,
    Text,
    Layout,
    Visibility,
    Tree,
}

#[derive(Default)]
pub(crate) struct Output {
    pub visible: bool,
    pub hidden: bool,
    pub collapsed: bool,
    pub text: Option<String>,
    style: Vec<(Prop, f32)>,
}
impl Output {
    pub fn suppressed(&self) -> bool {
        !self.visible || self.hidden || self.collapsed
    }
    pub(crate) fn affects_layout(&self) -> bool {
        self.style.iter().any(|(p, _)| !p.paint())
    }
    pub fn apply(&self, s: &mut UiComputedStyle) {
        for &(p, x) in &self.style {
            match p {
                Prop::Fill => s.ring_fill = x.clamp(0., 1.),
                Prop::Opacity => s.opacity = x.clamp(0., 1.),
                Prop::WidthPct => s.width = UiLength::Percent(x.clamp(0., 100.)),
                Prop::Width => s.width = UiLength::Px(x.max(0.)),
                Prop::Height => s.height = UiLength::Px(x.max(0.)),
                Prop::Left => s.inset[3] = UiLength::Px(x),
                Prop::Top => s.inset[0] = UiLength::Px(x),
                Prop::Emissive => s.emissive = x.max(0.),
                Prop::Material => s.material_params[0] = x,
                Prop::Visible | Prop::LocalIf | Prop::Show | Prop::Collapse => {}
            }
        }
    }
    pub(crate) fn fill(&self) -> Option<f32> {
        self.style
            .iter()
            .rev()
            .find(|x| x.0 == Prop::Fill)
            .map(|x| x.1)
    }
    fn compare(&self, old: &Self) -> Impact {
        if self.visible != old.visible {
            return Impact::Tree;
        }
        if !self.visible {
            return Impact::Same;
        }
        if self.hidden != old.hidden || self.collapsed != old.collapsed {
            return Impact::Visibility;
        }
        if self.style.len() != old.style.len() {
            return Impact::Layout;
        }
        let mut effect = if self.text != old.text {
            Impact::Text
        } else {
            Impact::Same
        };
        for (&(p, val), &(prior, was)) in self.style.iter().zip(&old.style) {
            if prior != p {
                return Impact::Layout;
            }
            if val != was {
                effect = effect.max(if p == Prop::Fill {
                    Impact::Fill
                } else if p.paint() {
                    Impact::Paint
                } else {
                    Impact::Layout
                });
            }
        }
        effect
    }
    fn update(&mut self, t: &Target, inputs: &Inputs) -> bool {
        self.visible = true;
        self.hidden = false;
        self.collapsed = false;
        self.style.clear();
        for (p, code) in &t.properties {
            let Some(v) = inputs
                .eval(code)
                .map(|x| x as f32)
                .filter(|x| x.is_finite())
            else {
                self.visible = false;
                return false;
            };
            if matches!(p, Prop::Visible | Prop::LocalIf) {
                self.visible = v != 0.
            } else if *p == Prop::Show {
                self.hidden = v == 0.
            } else if *p == Prop::Collapse {
                self.collapsed = v != 0.
            } else {
                // Compare values in the domain consumed by layout and paint.
                let v = match p {
                    Prop::Fill | Prop::Opacity => v.clamp(0., 1.),
                    Prop::WidthPct => v.clamp(0., 100.),
                    Prop::Width | Prop::Height | Prop::Emissive => v.max(0.),
                    _ => v,
                };
                self.style.push((*p, v))
            }
        }
        if !t.text.is_empty() {
            let buf = self.text.get_or_insert_with(String::new);
            buf.clear();
            for piece in &t.text {
                match piece {
                    Piece::Literal(s) => buf.push_str(s),
                    Piece::Localized { key, args } => {
                        let mut values = BTreeMap::new();
                        for (name, code) in args {
                            let Some(x) = inputs.eval(code) else {
                                self.visible = false;
                                return false;
                            };
                            let value = if x.fract() == 0. && x.abs() <= (1u64 << 53) as f64 {
                                crate::localization::LocArg::Int(x as i64)
                            } else {
                                crate::localization::LocArg::Float(x)
                            };
                            values.insert(name.clone(), value);
                        }
                        if let Some(result) =
                            inputs.locale.and_then(|loc| loc.get(key, &values, None))
                        {
                            buf.push_str(&result);
                        } else {
                            buf.push_str(key);
                        }
                    }
                    Piece::Format {
                        code,
                        digits,
                        percent,
                    } => {
                        let Some(x) = inputs
                            .eval(code)
                            .map(|x| if *percent { x * 100. } else { x })
                            .filter(|x| x.is_finite())
                        else {
                            self.visible = false;
                            return false;
                        };
                        let _ = write!(buf, "{x:.prec$}", prec = *digits as usize);
                        if *percent {
                            buf.push('%');
                        }
                    }
                    Piece::Expr(code) => {
                        let Some(x) = inputs.eval(code) else {
                            self.visible = false;
                            buf.clear();
                            return false;
                        };
                        let _ = write!(buf, "{x}");
                    }
                }
            }
        }
        true
    }
}
#[derive(Default, Clone, Copy, Debug)]
pub struct WorldBindingStats {
    pub revision: u64,
    pub history: u64,
    pub fields: u32,
    /// Distinct taps actually sampled this poll (including failed lookups).
    pub sampled: u32,
    pub changed: u32,
    /// Target evaluations that failed on the most recent poll (excludes ordinary false conditions).
    pub failed: u32,
    pub cooked: bool,
}
#[derive(Default)]
pub(crate) struct Bindings {
    functions: Arc<UiFunctions>,
    source: Option<Arc<dyn DataSource>>,
    contexts: Arc<BTreeMap<u64, Id>>,
    pub(crate) original: Option<Arc<Node>>,
    live: Option<Live>,
}
// Index distinct inputs, not widgets. A thousand widgets sharing one source
// still take the single-tap path. The weak baseline never extends CoW lifetime.
#[derive(Default)]
struct SourceIndex {
    previous: Weak<Snapshot>,
    by_owner: Vec<(u64, Id, usize)>,
    candidates: Vec<usize>,
}

impl SourceIndex {
    fn select(
        &mut self,
        current: &Arc<Snapshot>,
        sources: &[Source],
        ids: &[Id],
        force: bool,
    ) -> Option<&[usize]> {
        let before = std::mem::replace(&mut self.previous, Arc::downgrade(current));
        if force {
            self.by_owner.clear();
            self.by_owner.extend(
                sources
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (s.field.component, ids[i], i)),
            );
            self.by_owner.sort_unstable();
            return None;
        }
        let previous = before.upgrade()?;
        let out = &mut self.candidates;
        out.clear();

        // Stop early on a dense publication, before scanning a whole column
        // and then doing a second full pass over its subscribers.
        let mut remaining = (sources.len() / 16).min(64);

        let mut rest = &self.by_owner[..];
        while let Some(&(component, _, i)) = rest.first() {
            let len = rest.partition_point(|r| r.0 == component);
            let (group, tail) = rest.split_at(len);
            rest = tail;

            if previous.history != current.history {
                return None;
            }
            let owners = current
                .values
                .changed_since(previous.revision, sources[i].field.component)?;
            if owners.len() > remaining {
                return None;
            }
            remaining -= owners.len();
            for &id in owners {
                let start = group.partition_point(|r| r.1 < id);
                for &(_, owner, index) in &group[start..] {
                    if owner != id {
                        break;
                    }
                    out.push(index);
                }
            }
        }
        // Each source has one owner and each changed slot is visited once.
        // Restore the compiled order for deterministic dependent scheduling.
        out.sort_unstable();
        out.dedup();
        Some(out)
    }
}

struct Live {
    index: Option<Box<SourceIndex>>,
    calls: Vec<Callback>,
    program: Program,
    taps: Vec<ReadCursor>,
    ids: Vec<Id>,
    values: Vec<Option<f64>>,
    outputs: Vec<Output>,
    dependents: Vec<smallvec::SmallVec<[usize; 1]>>,
    dirty: Vec<bool>,
    queue: Vec<usize>,
    changes: Vec<(usize, Impact)>,
    scratch: Vec<Output>,
    #[cfg(feature = "dev-tools")]
    prior: Vec<Option<f64>>,
    stats: WorldBindingStats,
    force: bool,
}
fn local_if_candidate(n: &Node) -> bool {
    n.children.is_empty()
        && n.tag.eq_ignore_ascii_case("Panel")
        && n.text.is_none()
        && n.bindings.is_empty()
        && n.inline_style.is_some()
        && n.screen_marker.is_none()
        && n.hot_target_id.is_none()
        && n.loc_key.is_none()
        && n.variant_overrides.is_empty()
        && n.condition_expr.is_none()
}
fn check_tree(node: &Node, count: &mut usize, targets: &[Target]) -> Result<(), String> {
    if let Some(i) = node.world_slot {
        if i as usize != *count {
            return Err("invalid binding target".into());
        }
        let t = targets.get(*count).ok_or("missing binding target")?;
        if t.properties.iter().any(|(p, _)| *p == Prop::LocalIf)
            && (!local_if_candidate(node) || t.properties.len() != 1 || !t.text.is_empty())
        {
            return Err("invalid local if target".into());
        }
        *count += 1
    }
    for child in &node.children {
        check_tree(child, count, targets)?
    }
    Ok(())
}
impl Bindings {
    // A source edit relinks every target. Only reuse unedited outputs when
    // both programs have actually sampled the same World and no refresh is due.
    pub(crate) fn sampled_revision(&self) -> Option<(u64, u64, usize)> {
        match &self.live {
            None => Some((0, 0, 0)),
            Some(l) if l.force || !l.queue.is_empty() || l.stats.failed != 0 => None,
            Some(l) => Some((l.stats.history, l.stats.revision, l.outputs.len())),
        }
    }

    /// Share only immutable configuration. Taps, queues and dependency indexes are per page.
    pub(crate) fn for_new_page(&self) -> Self {
        Self {
            functions: self.functions.clone(),
            source: self.source.clone(),
            contexts: self.contexts.clone(),
            ..Self::default()
        }
    }

    pub(crate) fn can_reuse_program(&self) -> bool {
        let Some(live) = &self.live else { return true };
        let Some(world) = self.source.as_ref() else {
            return false;
        };
        let s = world.snapshot();
        live.stats.history == s.history
            && (live.stats.revision == s.revision
                || live.program.sources.iter().all(|src| src.field.visible(&s)))
    }
    pub fn active(&self) -> bool {
        self.live.is_some()
    }
    pub fn clear(&mut self) {
        self.original = None;
        self.live = None
    }
    // A retained layout may only be relinked when each old dynamic style
    // field will be overwritten. Text, visibility and sizing need a new walk.
    pub(crate) fn paint_masks(&self) -> Option<Vec<u8>> {
        let program = &self.live.as_ref()?.program;
        if !program.imports.is_empty() {
            return None;
        }
        program
            .targets
            .iter()
            .map(|target| {
                if !target.text.is_empty() {
                    return None;
                }
                target.properties.iter().try_fold(0, |mask, (prop, _)| {
                    Some(
                        mask | match prop {
                            Prop::Fill => 1,
                            Prop::Opacity => 2,
                            Prop::Material => 4,
                            Prop::Emissive => 8,
                            _ => return None,
                        },
                    )
                })
            })
            .collect()
    }

    pub fn output(&self, n: &Node) -> Option<&Output> {
        self.live.as_ref()?.outputs.get(n.world_slot? as usize)
    }
    pub fn stage_source(&self, node: &mut Node) -> Result<Program, String> {
        let mut program = Program::default();
        if has_context(node) {
            let world = self.source.as_ref().ok_or("Data source unavailable")?;
            let s = world.snapshot();
            program.visit(
                node,
                &s.schemas,
                None,
                &self.functions.schemas(),
                &mut Default::default(),
            )?;
        }
        Ok(program)
    }
    // Equality permits draw range reuse only. Always revalidate and reinstall.
    // External callbacks may have changed independently of the program.
    fn same_program(&self, next: &Program) -> bool {
        next.imports.is_empty()
            && self.live.as_ref().map_or_else(
                || next.targets.is_empty() && next.sources.is_empty(),
                |old| old.program == *next,
            )
    }
    pub fn compile_tree(&mut self, node: &mut Node) -> Result<bool, String> {
        let original = has_context(node).then(|| Arc::new(node.clone()));
        let program = self.stage_source(node)?;
        let same = self.same_program(&program);
        self.install(node, program, false)?;
        self.original = original;
        Ok(same)
    }
    pub fn load(
        &mut self,
        raw: &str,
        registry: &UiComponentRegistry,
    ) -> Result<(Node, bool), String> {
        let (mut root, program) = Asset::decode(raw)?;
        load_stage!("decode");
        // A standalone styled template can use components installed after Cook.
        // Their expansion may introduce World bindings. Stage the entire replacement.
        if program.targets.is_empty()
            && program.imports.is_empty()
            && program.sources.is_empty()
            && !registry.components.is_empty()
        {
            registry.expand_in_place(&mut root, 0)?;
            root.compile_expressions();
            let same = self.compile_tree(&mut root)?;
            return Ok((root, same));
        }
        root.compile_expressions();
        load_stage!("vm");
        let same = self.same_program(&program);
        self.install(&root, program, true)?;
        load_stage!("install");
        self.original = None;
        Ok((root, same))
    }
    // Build all indexes off to the side. A failed check must never detach the live program.
    pub fn install(&mut self, node: &Node, program: Program, cooked: bool) -> Result<(), String> {
        let calls = self.functions.link(&program.imports)?;
        let mut count = 0;
        check_tree(node, &mut count, &program.targets)?;
        if count != program.targets.len() {
            return Err("incomplete binding target table".into());
        }
        if count == 0 {
            self.clear();
            return Ok(());
        }
        load_stage!("targets");
        let w = self.source.as_ref().ok_or("UI requires a data source")?;
        let snapshot = w.snapshot();
        let n = program.sources.len();
        let mut ids = Vec::with_capacity(n);
        for s in &program.sources {
            if !s.valid() || !s.field.visible(&snapshot) {
                return Err(format!(
                    "stale or inaccessible player field {}.{}",
                    s.field.component, s.field.field
                ));
            }
            ids.push(
                *self
                    .contexts
                    .get(&s.context.key)
                    .unwrap_or(&s.context.fallback),
            );
        }
        load_stage!("sources");
        let mut dependents = vec![smallvec::SmallVec::<[usize; 1]>::new(); n];
        for (i, t) in program.targets.iter().enumerate() {
            let mut link = |code: &Code| -> Result<bool, String> {
                let is_bool = check(code, &program.sources, &program.imports)?;
                for op in code {
                    if let Op::Read(k) = op {
                        let list = &mut dependents[*k as usize];
                        if list.last() != Some(&i) {
                            list.push(i)
                        }
                    }
                }
                Ok(is_bool)
            };
            for (p, c) in &t.properties {
                if link(c)? != p.boolean() {
                    return Err("binding result type".into());
                }
            }
            for piece in &t.text {
                match piece {
                    Piece::Expr(code) => {
                        link(code)?;
                    }
                    Piece::Format { code, digits, .. } => {
                        if *digits > 6 || link(code)? {
                            return Err("invalid number format".into());
                        }
                    }
                    Piece::Localized { args, key } => {
                        if key.is_empty() || args.is_empty() || t.text.len() != 1 {
                            return Err("invalid localization".into());
                        }
                        for (_, code) in args {
                            if link(code)? {
                                return Err("invalid localization argument".into());
                            }
                        }
                    }
                    Piece::Literal(_) => {}
                }
            }
        }
        load_stage!("link");
        let mut taps = vec![ReadCursor::default(); n];
        // The generation lock belongs to a component instance, not a specific
        // field. Preserve the first matching lock when fields or targets move.
        if let Some(old) = &self.live {
            let identity = |s: &Source| (s.context, s.field.component, s.field.version);
            let mut prior = hashbrown::HashMap::with_capacity(old.taps.len());
            for (j, source) in old.program.sources.iter().enumerate() {
                prior.entry(identity(source)).or_insert(j);
            }
            for (i, source) in program.sources.iter().enumerate() {
                if let Some(&j) = prior.get(&identity(source))
                    && old.ids[j] == ids[i]
                {
                    taps[i].clone_from(&old.taps[j]);
                }
            }
        }
        load_stage!("identity");
        self.live = Some(Live {
            index: (n >= 128).then(Box::default),
            calls,
            program,
            taps,
            ids,
            dependents,
            values: vec![None; n],
            outputs: (0..count).map(|_| Output::default()).collect(),
            dirty: vec![true; count],
            queue: (0..count).collect(),
            changes: Vec::with_capacity(count),
            scratch: (0..count).map(|_| Output::default()).collect(),
            #[cfg(feature = "dev-tools")]
            prior: Vec::new(),
            stats: WorldBindingStats {
                cooked,
                ..Default::default()
            },
            force: true,
        });
        Ok(())
    }
    pub(crate) fn changes(&self) -> &[(usize, Impact)] {
        self.live.as_ref().map_or(&[], |l| l.changes.as_slice())
    }
    pub(crate) fn local_if(&self, i: usize) -> bool {
        matches!(
            self.live.as_ref().unwrap().program.targets[i]
                .properties
                .as_slice(),
            [(Prop::LocalIf, _)]
        )
    }
    // A standalone structural condition may keep private Taffy handles.
    // Never treat failed reads of other properties as an ordinary if.
    pub(crate) fn structural(&self, i: usize) -> bool {
        let target = &self.live.as_ref().unwrap().program.targets[i];
        target.text.is_empty()
            && matches!(
                target.properties.as_slice(),
                [(Prop::Visible | Prop::LocalIf, _)]
            )
    }
    pub(crate) fn collapsible(&self, i: usize) -> bool {
        matches!(
            self.live.as_ref().unwrap().program.targets[i]
                .properties
                .as_slice(),
            [(Prop::Collapse, _)]
        )
    }
    // poll swaps the previous output into scratch for each changed slot.
    // Only a complete binary inversion proves the packet from two states ago
    // matches every target. A failed field read must not masquerade as collapse.
    pub(crate) fn reverses_all_gates(&self) -> bool {
        let Some(l) = &self.live else { return false };
        l.changes.len() >= 64
            && l.changes.len() == l.outputs.len()
            && l.changes.iter().all(|&(i, _)| {
                let (a, b) = (&l.outputs[i], &l.scratch[i]);
                self.gate(i)
                    && a.suppressed() != b.suppressed()
                    && (self.local_if(i) || (a.visible && b.visible))
            })
    }
    pub(crate) fn gate(&self, i: usize) -> bool {
        matches!(
            self.live.as_ref().unwrap().program.targets[i]
                .properties
                .as_slice(),
            [(Prop::LocalIf | Prop::Show | Prop::Collapse, _)]
        ) && self.live.as_ref().unwrap().program.targets[i]
            .text
            .is_empty()
    }
    pub(crate) fn slot(&self, i: usize) -> &Output {
        &self.live.as_ref().unwrap().outputs[i]
    }
    pub(crate) fn len(&self) -> usize {
        self.live.as_ref().map_or(0, |l| l.outputs.len())
    }
    pub(crate) fn locale_changed(&mut self) {
        if let Some(live) = &mut self.live {
            for (i, t) in live.program.targets.iter().enumerate() {
                if matches!(t.text.as_slice(), [Piece::Localized { .. }])
                    && !std::mem::replace(&mut live.dirty[i], true)
                {
                    live.queue.push(i);
                }
            }
        }
    }
    pub fn poll(
        &mut self,
        _tracing: bool,
        locale: Option<&dyn crate::localization::LocalizationService>,
    ) -> Impact {
        let Some(live) = &mut self.live else {
            return Impact::Same;
        };
        let stats = &mut live.stats;
        stats.sampled = 0;
        stats.changed = 0;
        stats.failed = 0;
        live.changes.clear();
        #[cfg(feature = "dev-tools")]
        if !_tracing {
            live.prior.clear();
        }
        let current = self.source.as_ref().map(|w| w.snapshot());
        if !live.force
            && live.queue.is_empty()
            && current
                .as_ref()
                .is_some_and(|s| s.history == stats.history && s.revision == stats.revision)
        {
            return Impact::Same;
        }
        let rebinding = live.force;
        live.force = false;
        stats.history = current.as_ref().map_or(0, |s| s.history);
        stats.revision = current.as_ref().map_or(0, |s| s.revision);
        stats.fields = live.program.sources.len() as u32;
        let sources = &live.program.sources;
        let selected = match (&mut live.index, &current) {
            (Some(index), Some(s)) => index.select(s, sources, &live.ids, rebinding),
            _ => None,
        };
        stats.sampled = selected.map_or(sources.len(), <[usize]>::len) as u32;
        let mut sample = |i: usize, source: &Source, tap: &mut ReadCursor, id: Id| {
            let next = current
                .as_ref()
                .and_then(|s| tap.sample(s, id, source.field))
                .and_then(|b| source.number(b));
            if next != live.values[i] {
                #[cfg(feature = "dev-tools")]
                if _tracing && stats.changed == 0 {
                    if rebinding {
                        live.prior.clear();
                    } else {
                        live.prior.clone_from(&live.values);
                    }
                }
                live.values[i] = next;
                stats.changed += 1;
                for &j in &live.dependents[i] {
                    if !std::mem::replace(&mut live.dirty[j], true) {
                        live.queue.push(j)
                    }
                }
            }
        };
        if let Some(indices) = selected {
            for &i in indices {
                sample(i, &sources[i], &mut live.taps[i], live.ids[i]);
            }
        } else {
            for (i, ((source, tap), &id)) in sources
                .iter()
                .zip(&mut live.taps)
                .zip(&live.ids)
                .enumerate()
            {
                sample(i, source, tap, id);
            }
        }
        let mut impact = Impact::Same;
        for i in live.queue.drain(..) {
            live.dirty[i] = false;
            let next = &mut live.scratch[i];
            let valid = next.update(
                &live.program.targets[i],
                &Inputs {
                    values: &live.values,
                    imports: &live.program.imports,
                    calls: &live.calls,
                    locale,
                },
            );
            stats.failed += u32::from(!valid);
            let effect = next.compare(&live.outputs[i]);
            if effect != Impact::Same {
                std::mem::swap(next, &mut live.outputs[i]);
                live.changes.push((i, effect));
                impact = impact.max(effect);
            }
        }
        impact
    }
}
#[cfg(feature = "dev-tools")]
impl Bindings {
    pub(crate) fn forget_trace(&mut self) {
        if let Some(l) = self.live.as_mut() {
            l.prior = Vec::new();
        }
    }
    // Only this on-demand Dev query resolves symbols. Re-check the player
    // projection against the same publication before describing any source.
    pub(crate) fn describe(&self, slot: usize) -> Vec<serde_json::Value> {
        use serde_json::json;
        let Some(l) = self.live.as_ref() else {
            return vec![];
        };
        let Some(w) = self.source.as_ref() else {
            return vec![];
        };
        let snapshot = w.snapshot();
        if l.force || snapshot.history != l.stats.history || snapshot.revision != l.stats.revision {
            return vec![];
        }
        let Some(target) = l.program.targets.get(slot) else {
            return vec![];
        };
        let mut sources = BTreeMap::<usize, Vec<String>>::new();
        let mut add = |ops: &Code, name: String| {
            for op in ops {
                if let Op::Read(i) = op {
                    let p = sources.entry(*i as usize).or_default();
                    if !p.contains(&name) {
                        p.push(name.clone())
                    }
                }
            }
        };
        for (prop, ops) in &target.properties {
            add(ops, format!("{prop:?}"));
        }
        for p in &target.text {
            match p {
                Piece::Expr(ops) | Piece::Format { code: ops, .. } => add(ops, "Text".into()),
                Piece::Localized { args, .. } => {
                    for (name, ops) in args {
                        add(ops, format!("loc-arg-{name}"));
                    }
                }
                Piece::Literal(_) => {}
            }
        }
        sources.into_iter().filter_map(|(i,properties)|{
            let src=&l.program.sources[i];
            let f=src.field;
            if !f.visible(&snapshot) {return None}
            let schema=snapshot.schemas.iter().find(|r|key(&r.type_name)==f.component)?;
            let field=schema.fields.iter().find(|q|key(&q.name)==f.field)?;
            let entity=l.ids[i];
            let reference=format!("entity/{entity}/component/{}",f.component);
            // Never resolve a dead tap to a replacement instance.
            let instance=l.values[i].and_then(|_|l.taps[i].token.map(|(_,generation)| generation));
            Some(json!({"ref":reference,"instance":instance,"entity":entity,
                "component":f.component.to_string(),"field":f.field.to_string(),"version":f.version,"lane":src.lane,
                "name":format!("{}.{}",schema.type_name,field.name),"properties":properties,
                "previous":l.prior.get(i),"value":l.values[i],"changed":l.prior.get(i).is_some_and(|p|*p!=l.values[i])}))
        }).collect()
    }
}

impl UniversalUiRuntime {
    /// A Studio document can contain ViewContract and World bindings at once.
    /// Both are checked before a reset can invalidate any visible state.
    pub fn install_world_document(
        &mut self,
        source: &str,
        contract: crate::design_contract::ViewContract,
        snapshot: crate::design_contract::ViewSnapshot,
        viewport: Option<(u32, u32)>,
    ) -> Result<(Node, u32), String> {
        let (mut root, program, original) =
            if let Some(raw) = source.trim_start().strip_prefix(MAGIC) {
                let (root, program) = Asset::decode(raw)?;
                (root, program, None)
            } else {
                let (defs, root) = parse_rhui_document(source)?;
                let mut registry = UiComponentRegistry::default();
                for def in defs {
                    if registry
                        .components
                        .keys()
                        .any(|k| k.eq_ignore_ascii_case(&def.name))
                    {
                        return Err(format!("duplicate component {}", def.name));
                    }
                    registry.register_def(def);
                }
                let mut root = registry.expand_tree(&root.ok_or("missing root")?)?;
                let original = root.clone();
                let program = self.world_bindings.stage_source(&mut root)?;
                (root, program, Some(original))
            };
        root.compile_expressions();
        let schema = contract.compile(&root)?;
        let mut vm = Default::default();
        schema.apply(&snapshot, &mut vm)?;
        self.world_bindings
            .install(&root, program, original.is_none())?;
        let mut bindings = std::mem::take(&mut self.world_bindings);
        bindings.original = original
            .as_ref()
            .filter(|n| has_context(n))
            .cloned()
            .map(Arc::new);
        let description = original.unwrap_or_else(|| root.clone());
        let generation = self.template_generation();
        if let Some((w, h)) = viewport {
            self.reset_document(w, h);
        }
        self.view_model = vm;
        let rev = self.install_document(root, schema);
        self.world_bindings = bindings;
        self.template_generation = generation.wrapping_add(1);
        Ok((description, rev))
    }
    /// Resolve every live import before dropping any old provider. An implementation
    /// change dirties the current outputs even if the World revision is unchanged.
    pub fn set_ui_functions(&mut self, functions: UiFunctions) -> Result<(), String> {
        let bindings = &mut self.world_bindings;
        if let Some(live) = &mut bindings.live {
            let calls = functions.link(&live.program.imports)?;
            if !calls.is_empty() {
                live.calls = calls;
                live.force = true;
                for (i, dirty) in live.dirty.iter_mut().enumerate() {
                    if !std::mem::replace(dirty, true) {
                        live.queue.push(i);
                    }
                }
            }
        }
        bindings.functions = Arc::new(functions);
        self.invalidate_page_requests();
        Ok(())
    }
    pub fn template_generation(&self) -> u64 {
        self.template_generation
    }
    pub fn reload_if_current(&mut self, expected: u64, source: &str) -> Result<u64, String> {
        if expected != self.template_generation() {
            return Err("stale RHUI generation".into());
        }
        self.hot_reload_rhui(source)
    }
    /// Connect a host-provided snapshot source without linking the host runtime.
    pub fn set_data_source(&mut self, source: Option<Arc<dyn DataSource>>) {
        self.invalidate_ui_state();
        self.invalidate_page_requests();
        self.world_bindings.source = source;
        if let Some(live) = &mut self.world_bindings.live {
            live.taps.fill(ReadCursor::default());
            live.force = true;
        }
    }
    pub fn bind_context(&mut self, name: &str, id: Id) -> Result<(), String> {
        let selector = context(name)?;
        if !name.starts_with("World.") && !name.starts_with("Data.") {
            return Err("literal identity cannot be rebound".into());
        }
        if self.world_bindings.contexts.get(&selector.key) != Some(&id) {
            self.invalidate_page_requests();
            Arc::make_mut(&mut self.world_bindings.contexts).insert(selector.key, id);
        }
        if let Some(live) = &mut self.world_bindings.live {
            for (i, src) in live.program.sources.iter().enumerate() {
                if src.context.key == selector.key {
                    live.ids[i] = id;
                    live.taps[i] = ReadCursor::default();
                    #[cfg(feature = "dev-tools")]
                    live.prior.clear();
                    live.force = true;
                }
            }
        }
        Ok(())
    }
    pub fn world_stats(&self) -> WorldBindingStats {
        self.binding_stats()
    }
    pub fn binding_stats(&self) -> WorldBindingStats {
        self.world_bindings
            .live
            .as_ref()
            .map_or_else(Default::default, |l| l.stats)
    }
}
fn has_context(n: &Node) -> bool {
    n.attrs.contains_key("context-type")
        || n.attrs.get("context").is_some_and(|s| {
            s.starts_with("Data.") || s.starts_with("World.") || s.starts_with("entity/")
        })
        || n.children.iter().any(has_context)
}
/// Serialize numeric instructions and expanded UI together so Cook and hot reload cannot mix versions.
pub fn cook_world_ui(src: &str, schemas: &[Schema]) -> Result<String, String> {
    cook_world_ui_with_functions(src, schemas, &[])
}
pub fn cook_world_ui_with_functions(
    src: &str,
    schemas: &[Schema],
    catalog: &[UiFunctionSchema],
) -> Result<String, String> {
    functions::validate_catalog(catalog)?;
    let world = src.contains("Data.")
        || src.contains("World.")
        || src.contains("entity/")
        || src.contains("context-type");
    if src.trim_start().starts_with("<RhPatch") || (!world && !src.contains("style")) {
        return Ok(src.into());
    }
    let (defs, root) = crate::rhui::parse_uncompiled_document(src)?;
    load_stage!("parse");
    // Keep library registration (including definitions next to a standalone root) live.
    if !defs.is_empty() && (root.is_none() || !world) {
        return Ok(src.into());
    }
    let mut registry = UiComponentRegistry::default();
    for d in defs {
        if registry
            .components
            .keys()
            .any(|k| k.eq_ignore_ascii_case(&d.name))
        {
            return Err(format!("duplicate component {}", d.name));
        }
        registry.register_def(d)
    }
    let mut root = root.ok_or("missing world UI root")?;
    registry.expand_in_place(&mut root, 0)?;
    load_stage!("expand");
    let mut program = Program::default();
    let has_world = has_context(&root);
    if has_world {
        program.visit(&mut root, schemas, None, catalog, &mut Default::default())?;
    }
    let styles = crate::style::prepared::PreparedStyles::compile(&root);
    if !has_world && styles.is_empty() {
        return Ok(src.into());
    }
    load_stage!("compile");
    let mut bytes = Vec::with_capacity(src.len().saturating_mul(4));
    bytes.extend_from_slice(MAGIC.as_bytes());
    serde_json::to_writer(
        &mut bytes,
        &Asset {
            root,
            program,
            styles,
        },
    )
    .map_err(|e| e.to_string())?;
    let output = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    load_stage!("encode");
    Ok(output)
}
