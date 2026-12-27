//! Precompiled pure expression bytecode, static `VmKey` dependency graph (`VmSlotRegistry`),
//! and zero-JSON binary ViewModel patch codec (`VMB1`) for RHEngine Universal UI.

use crate::rhui::{UiTemplateNode, UiViewModel, is_local_template_key};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const VM_BIN_MAGIC: u32 = 0x3142_4D56; // "VMB1" LE

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum VmDirtyClass {
    #[default]
    None = 0,
    PaintOnly = 1,
    TransformOnly = 2,
    Layout = 3,
}

impl VmDirtyClass {
    #[inline]
    pub fn merge(self, other: Self) -> Self {
        if (other as u8) > (self as u8) {
            other
        } else {
            self
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprOp {
    PushNum(f32),
    PushBool(bool),
    LoadVm(String),
    Not,
    Neg,
    Add,
    Sub,
    Mul,
    Div,
    Gt,
    Ge,
    Lt,
    Le,
    Eq,
    Ne,
    And,
    Or,
}

#[derive(Clone, Debug, PartialEq)]
enum ExprVal {
    Num(f32),
    Bool(bool),
    Str(String),
}

impl ExprVal {
    fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Num(n) => *n != 0.0,
            Self::Str(s) => !s.is_empty() && !s.eq_ignore_ascii_case("false") && s != "0",
        }
    }

    fn as_num(&self) -> Option<f32> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Self::Str(s) => s.trim().parse::<f32>().ok(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompiledExpr {
    pub ops: Vec<ExprOp>,
    pub referenced_keys: Vec<String>,
}

impl CompiledExpr {
    pub fn looks_like_expr(raw: &str) -> bool {
        raw.bytes().any(|b| {
            matches!(
                b,
                b'!' | b'&' | b'|' | b'>' | b'<' | b'=' | b'+' | b'-' | b'*' | b'/' | b'(' | b')'
            )
        })
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let tokens = tokenize_expr(raw)?;
        if tokens.is_empty() {
            return None;
        }
        let mut p = ExprParser {
            depth: 0,
            tokens: &tokens,
            pos: 0,
            ops: Vec::new(),
            refs: Vec::new(),
        };
        p.parse_or()?;
        if p.pos != tokens.len() {
            return None;
        }
        Some(Self {
            ops: p.ops,
            referenced_keys: p.refs,
        })
    }

    fn eval_stack(&self, vm: &UiViewModel) -> Option<ExprVal> {
        let mut stack: Vec<ExprVal> = Vec::with_capacity(8);
        for op in &self.ops {
            match op {
                ExprOp::PushNum(n) => stack.push(ExprVal::Num(*n)),
                ExprOp::PushBool(b) => stack.push(ExprVal::Bool(*b)),
                ExprOp::LoadVm(key) => {
                    if let Some(&f) = vm.floats.get(key) {
                        stack.push(ExprVal::Num(f));
                    } else if let Some(&b) = vm.bools.get(key) {
                        stack.push(ExprVal::Bool(b));
                    } else if let Some(s) = vm.strings.get(key) {
                        if let Ok(f) = s.trim().parse::<f32>() {
                            stack.push(ExprVal::Num(f));
                        } else {
                            stack.push(ExprVal::Str(s.clone()));
                        }
                    } else if let Some(&cnt) = vm.list_counts.get(key) {
                        stack.push(ExprVal::Num(cnt as f32));
                    } else {
                        stack.push(ExprVal::Num(0.0));
                    }
                }
                ExprOp::Not => {
                    let v = stack.pop()?;
                    stack.push(ExprVal::Bool(!v.as_bool()));
                }
                ExprOp::Neg => {
                    let v = stack.pop()?;
                    stack.push(ExprVal::Num(-v.as_num().unwrap_or(0.0)));
                }
                ExprOp::Add | ExprOp::Sub | ExprOp::Mul | ExprOp::Div => {
                    let b = stack.pop()?.as_num().unwrap_or(0.0);
                    let a = stack.pop()?.as_num().unwrap_or(0.0);
                    let res = match op {
                        ExprOp::Add => a + b,
                        ExprOp::Sub => a - b,
                        ExprOp::Mul => a * b,
                        ExprOp::Div => {
                            if b.abs() > 1e-6 {
                                a / b
                            } else {
                                0.0
                            }
                        }
                        _ => 0.0,
                    };
                    stack.push(ExprVal::Num(res));
                }
                ExprOp::Gt | ExprOp::Ge | ExprOp::Lt | ExprOp::Le => {
                    let b = stack.pop()?.as_num().unwrap_or(0.0);
                    let a = stack.pop()?.as_num().unwrap_or(0.0);
                    let res = match op {
                        ExprOp::Gt => a > b,
                        ExprOp::Ge => a >= b,
                        ExprOp::Lt => a < b,
                        ExprOp::Le => a <= b,
                        _ => false,
                    };
                    stack.push(ExprVal::Bool(res));
                }
                ExprOp::Eq | ExprOp::Ne => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    let eq = match (&a, &b) {
                        (ExprVal::Num(x), ExprVal::Num(y)) => (x - y).abs() <= 1e-5,
                        (ExprVal::Bool(x), ExprVal::Bool(y)) => x == y,
                        (ExprVal::Str(x), ExprVal::Str(y)) => x == y,
                        _ => match (a.as_num(), b.as_num()) {
                            (Some(x), Some(y)) => (x - y).abs() <= 1e-5,
                            _ => a.as_bool() == b.as_bool(),
                        },
                    };
                    stack.push(ExprVal::Bool(if matches!(op, ExprOp::Eq) {
                        eq
                    } else {
                        !eq
                    }));
                }
                ExprOp::And => {
                    let b = stack.pop()?.as_bool();
                    let a = stack.pop()?.as_bool();
                    stack.push(ExprVal::Bool(a && b));
                }
                ExprOp::Or => {
                    let b = stack.pop()?.as_bool();
                    let a = stack.pop()?.as_bool();
                    stack.push(ExprVal::Bool(a || b));
                }
            }
        }
        stack.pop()
    }

    pub fn eval_bool(&self, vm: &UiViewModel) -> bool {
        self.eval_stack(vm).is_some_and(|v| v.as_bool())
    }

    pub fn eval_float(&self, vm: &UiViewModel) -> Option<f32> {
        self.eval_stack(vm).and_then(|v| v.as_num())
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f32),
    Bool(bool),
    Ident(String),
    Not,
    Plus,
    Minus,
    Mul,
    Div,
    Gt,
    Ge,
    Lt,
    Le,
    Eq,
    Ne,
    And,
    Or,
    LParen,
    RParen,
}

fn tokenize_expr(raw: &str) -> Option<Vec<Tok>> {
    let b = raw.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let ch = b[i] as char;
        if ch.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match ch {
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            '+' => {
                out.push(Tok::Plus);
                i += 1;
            }
            '-' => {
                out.push(Tok::Minus);
                i += 1;
            }
            '*' => {
                out.push(Tok::Mul);
                i += 1;
            }
            '/' => {
                out.push(Tok::Div);
                i += 1;
            }
            '!' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    out.push(Tok::Ne);
                    i += 2;
                } else {
                    out.push(Tok::Not);
                    i += 1;
                }
            }
            '=' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    out.push(Tok::Eq);
                    i += 2;
                } else {
                    return None;
                }
            }
            '>' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    out.push(Tok::Ge);
                    i += 2;
                } else {
                    out.push(Tok::Gt);
                    i += 1;
                }
            }
            '<' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    out.push(Tok::Le);
                    i += 2;
                } else {
                    out.push(Tok::Lt);
                    i += 1;
                }
            }
            '&' => {
                if i + 1 < b.len() && b[i + 1] == b'&' {
                    out.push(Tok::And);
                    i += 2;
                } else {
                    return None;
                }
            }
            '|' => {
                if i + 1 < b.len() && b[i + 1] == b'|' {
                    out.push(Tok::Or);
                    i += 2;
                } else {
                    return None;
                }
            }
            '0'..='9' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                    i += 1;
                }
                let v = raw[start..i].parse::<f32>().ok()?;
                out.push(Tok::Num(v));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < b.len()
                    && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'_' | b'.' | b':'))
                {
                    i += 1;
                }
                let word = &raw[start..i];
                if word.eq_ignore_ascii_case("true") {
                    out.push(Tok::Bool(true));
                } else if word.eq_ignore_ascii_case("false") {
                    out.push(Tok::Bool(false));
                } else {
                    out.push(Tok::Ident(word.to_string()));
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

struct ExprParser<'a> {
    depth: u8,
    tokens: &'a [Tok],
    pos: usize,
    ops: Vec<ExprOp>,
    refs: Vec<String>,
}

impl<'a> ExprParser<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn parse_or(&mut self) -> Option<()> {
        self.parse_and()?;
        while matches!(self.peek(), Some(Tok::Or)) {
            self.pos += 1;
            self.parse_and()?;
            self.ops.push(ExprOp::Or);
        }
        Some(())
    }

    fn parse_and(&mut self) -> Option<()> {
        self.parse_eq()?;
        while matches!(self.peek(), Some(Tok::And)) {
            self.pos += 1;
            self.parse_eq()?;
            self.ops.push(ExprOp::And);
        }
        Some(())
    }

    fn parse_eq(&mut self) -> Option<()> {
        self.parse_cmp()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Tok::Eq => ExprOp::Eq,
                Tok::Ne => ExprOp::Ne,
                _ => break,
            };
            self.pos += 1;
            self.parse_cmp()?;
            self.ops.push(op);
        }
        Some(())
    }

    fn parse_cmp(&mut self) -> Option<()> {
        self.parse_add()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Tok::Gt => ExprOp::Gt,
                Tok::Ge => ExprOp::Ge,
                Tok::Lt => ExprOp::Lt,
                Tok::Le => ExprOp::Le,
                _ => break,
            };
            self.pos += 1;
            self.parse_add()?;
            self.ops.push(op);
        }
        Some(())
    }

    fn parse_add(&mut self) -> Option<()> {
        self.parse_mul()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Tok::Plus => ExprOp::Add,
                Tok::Minus => ExprOp::Sub,
                _ => break,
            };
            self.pos += 1;
            self.parse_mul()?;
            self.ops.push(op);
        }
        Some(())
    }

    fn parse_mul(&mut self) -> Option<()> {
        self.parse_unary()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Tok::Mul => ExprOp::Mul,
                Tok::Div => ExprOp::Div,
                _ => break,
            };
            self.pos += 1;
            self.parse_unary()?;
            self.ops.push(op);
        }
        Some(())
    }

    fn parse_unary(&mut self) -> Option<()> {
        // This speculative VM parse also sees World bindings before their
        // context is known. Bound both prefix and parenthesized recursion.
        if self.depth >= 64 {
            return None;
        }
        self.depth += 1;
        let result = self.unary_inner();
        self.depth -= 1;
        result
    }
    fn unary_inner(&mut self) -> Option<()> {
        match self.peek() {
            Some(Tok::Not) => {
                self.pos += 1;
                self.parse_unary()?;
                self.ops.push(ExprOp::Not);
                Some(())
            }
            Some(Tok::Minus) => {
                self.pos += 1;
                self.parse_unary()?;
                self.ops.push(ExprOp::Neg);
                Some(())
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<()> {
        match self.peek()?.clone() {
            Tok::Num(n) => {
                self.pos += 1;
                self.ops.push(ExprOp::PushNum(n));
                Some(())
            }
            Tok::Bool(b) => {
                self.pos += 1;
                self.ops.push(ExprOp::PushBool(b));
                Some(())
            }
            Tok::Ident(id) => {
                self.pos += 1;
                if !self.refs.iter().any(|r| r == &id) {
                    self.refs.push(id.clone());
                }
                self.ops.push(ExprOp::LoadVm(id));
                Some(())
            }
            Tok::LParen => {
                self.pos += 1;
                self.parse_or()?;
                if matches!(self.peek(), Some(Tok::RParen)) {
                    self.pos += 1;
                    Some(())
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// Static dependency index mapping every referenced `Vm.*` key to a compact `SlotId(u16)`
/// and the nodes/dirty-classes affected when that key mutates.
#[derive(Clone, Debug, Default)]
pub struct VmSlotRegistry {
    pub key_to_slot: HashMap<String, u16>,
    pub slot_to_key: Vec<String>,
    pub slot_deps: Vec<Vec<(String, VmDirtyClass)>>,
    pub slot_max_dirty: Vec<VmDirtyClass>,
}

fn binding_dirty_class(prop: &str) -> VmDirtyClass {
    match prop {
        "ring-fill" | "opacity" | "emissive" | "color" | "background" | "background-color"
        | "border-color" | "material-params" | "mat-params" | "progress" => VmDirtyClass::PaintOnly,
        "transform" | "scale" | "rotate" | "translate" => VmDirtyClass::TransformOnly,
        _ => VmDirtyClass::Layout,
    }
}

fn is_template_slot_tag(tag: &str) -> bool {
    tag.eq_ignore_ascii_case("NodeTemplate")
        || tag.eq_ignore_ascii_case("GraphNodeTemplate")
        || tag.eq_ignore_ascii_case("CellTemplate")
        || tag.eq_ignore_ascii_case("RowTemplate")
}

fn collect_interpolated_keys(template: &str, out: &mut Vec<String>) {
    let mut rest = template;
    while let Some(s) = rest.find("{{") {
        let Some(e_rel) = rest[s + 2..].find("}}") else {
            break;
        };
        let key = rest[s + 2..s + 2 + e_rel].trim();
        if !key.is_empty() && !is_local_template_key(key) && !out.iter().any(|k| k == key) {
            out.push(key.to_string());
        }
        rest = &rest[s + 2 + e_rel + 2..];
    }
}

fn collect_expr_keys(expr: &str, out: &mut Vec<String>) {
    if let Some(c) = CompiledExpr::parse(expr) {
        for k in c.referenced_keys {
            if !is_local_template_key(&k) && !out.iter().any(|existing| existing == &k) {
                out.push(k);
            }
        }
    } else {
        let trimmed = expr.trim().trim_start_matches('!');
        if !trimmed.is_empty()
            && !trimmed.eq_ignore_ascii_case("true")
            && !trimmed.eq_ignore_ascii_case("false")
            && !is_local_template_key(trimmed)
        {
            if !out.iter().any(|existing| existing == trimmed) {
                out.push(trimmed.to_string());
            }
        }
    }
}

impl VmSlotRegistry {
    pub fn build_from_template(root: &UiTemplateNode) -> Self {
        let mut reg = Self::default();
        reg.visit_node(root);
        reg
    }

    fn record_dep(&mut self, key: &str, node_id: &str, class: VmDirtyClass) {
        if key.is_empty() || is_local_template_key(key) {
            return;
        }
        let slot_idx = if let Some(&sid) = self.key_to_slot.get(key) {
            sid as usize
        } else {
            let sid = self.slot_to_key.len();
            if sid >= u16::MAX as usize {
                return;
            }
            self.key_to_slot.insert(key.to_string(), sid as u16);
            self.slot_to_key.push(key.to_string());
            self.slot_deps.push(Vec::new());
            self.slot_max_dirty.push(VmDirtyClass::None);
            sid
        };
        self.slot_deps[slot_idx].push((node_id.to_string(), class));
        self.slot_max_dirty[slot_idx] = self.slot_max_dirty[slot_idx].merge(class);
    }

    fn visit_node(&mut self, node: &UiTemplateNode) {
        self.visit_node_rec(node, false);
    }

    fn visit_node_rec(&mut self, node: &UiTemplateNode, in_template: bool) {
        let child_in_template = in_template || is_template_slot_tag(&node.tag);
        let mut keys = Vec::new();
        if let Some(ref cond) = node.condition_expr {
            keys.clear();
            collect_expr_keys(cond, &mut keys);
            for k in &keys {
                self.record_dep(k, &node.id, VmDirtyClass::Layout);
            }
        }
        if let Some(ref txt) = node.text {
            keys.clear();
            collect_interpolated_keys(txt, &mut keys);
            for k in &keys {
                self.record_dep(k, &node.id, VmDirtyClass::Layout);
            }
        }
        if let Some(ref args) = node.loc_args {
            for part in args.split(',') {
                if let Some((_, val)) = part.split_once('=') {
                    let v = val.trim();
                    if v.starts_with("Vm.") {
                        self.record_dep(v, &node.id, VmDirtyClass::Layout);
                    }
                }
            }
        }
        for (prop, expr) in &node.bindings {
            let cls = binding_dirty_class(prop);
            keys.clear();
            collect_expr_keys(expr, &mut keys);
            for k in &keys {
                self.record_dep(k, &node.id, cls);
            }
        }
        for (attr_k, attr_v) in &node.attrs {
            let k_low = attr_k.to_ascii_lowercase();
            if matches!(
                k_low.as_str(),
                "source"
                    | "tris-source"
                    | "segs-source"
                    | "dots-source"
                    | "tabs-source"
                    | "active-source"
                    | "bind"
                    | "vm-key"
                    | "filter"
                    | "filter-bind"
                    | "reveal-bind"
            ) || attr_v.starts_with("Vm.")
            {
                let trimmed = attr_v.trim();
                if !(child_in_template && is_local_template_key(trimmed)) {
                    let cls = if node.tag.eq_ignore_ascii_case("UiStageCanvas") && k_low == "source"
                    {
                        VmDirtyClass::PaintOnly
                    } else {
                        VmDirtyClass::Layout
                    };
                    self.record_dep(trimmed, &node.id, cls);
                }
            }
        }
        if !child_in_template {
            let is = |tag: &str| node.tag.eq_ignore_ascii_case(tag);
            if is("virtuallist") {
                let src = node
                    .attrs
                    .get("source")
                    .map(String::as_str)
                    .unwrap_or("Vm.Items");
                self.record_dep(src, &node.id, VmDirtyClass::Layout);
            } else if is("textinput") || is("input") || is("richtexteditor") || is("searchbox") {
                let k = node
                    .bindings
                    .get("value")
                    .or_else(|| node.attrs.get("bind"))
                    .or_else(|| node.attrs.get("vm-key"));
                if k.is_none() {
                    self.record_dep(
                        &format!("Vm.Input_{}", node.id),
                        &node.id,
                        VmDirtyClass::Layout,
                    );
                }
            } else if is("checkbox") || is("toggle") {
                let k = node
                    .bindings
                    .get("checked")
                    .or_else(|| node.bindings.get("value"))
                    .or_else(|| node.attrs.get("bind"));
                if k.is_none() {
                    self.record_dep(
                        &format!("Vm.Toggle_{}", node.id),
                        &node.id,
                        VmDirtyClass::Layout,
                    );
                }
            } else if is("slider") {
                if node
                    .bindings
                    .get("value")
                    .or_else(|| node.attrs.get("bind"))
                    .is_none()
                {
                    self.record_dep(
                        &format!("Vm.Slider_{}", node.id),
                        &node.id,
                        VmDirtyClass::Layout,
                    );
                }
            } else if is("select") || is("combobox") {
                if node
                    .bindings
                    .get("value")
                    .or_else(|| node.attrs.get("bind"))
                    .is_none()
                {
                    self.record_dep(
                        &format!("Vm.Select_{}", node.id),
                        &node.id,
                        VmDirtyClass::Layout,
                    );
                }
            } else if is("radiobutton") {
                if node
                    .bindings
                    .get("value")
                    .or_else(|| node.attrs.get("bind"))
                    .or_else(|| node.attrs.get("group"))
                    .is_none()
                {
                    self.record_dep("Vm.RadioGroup", &node.id, VmDirtyClass::Layout);
                }
            } else if is("dragnumber") {
                if node
                    .bindings
                    .get("value")
                    .or_else(|| node.attrs.get("bind"))
                    .is_none()
                {
                    self.record_dep(
                        &format!("Vm.Drag_{}", node.id),
                        &node.id,
                        VmDirtyClass::Layout,
                    );
                }
            } else if is("colorpicker") {
                if node
                    .bindings
                    .get("value")
                    .or_else(|| node.attrs.get("bind"))
                    .is_none()
                {
                    self.record_dep(
                        &format!("Vm.Color_{}", node.id),
                        &node.id,
                        VmDirtyClass::Layout,
                    );
                }
            } else if is("collapsiblesection") {
                if node
                    .bindings
                    .get("expanded")
                    .or_else(|| node.attrs.get("bind"))
                    .is_none()
                {
                    self.record_dep(
                        &format!("Vm.Expanded_{}", node.id),
                        &node.id,
                        VmDirtyClass::Layout,
                    );
                }
            }
        }
        for ch in &node.children {
            self.visit_node_rec(ch, child_in_template);
        }
    }

    pub fn classify_dirty_keys(&self, dirty_keys: &HashSet<String>) -> VmDirtyClass {
        if dirty_keys.is_empty() {
            return VmDirtyClass::None;
        }
        let mut max_cls = VmDirtyClass::None;
        for k in dirty_keys {
            if k.starts_with("__Input.") {
                return VmDirtyClass::Layout;
            }
            if let Some(&sid) = self.key_to_slot.get(k) {
                max_cls = max_cls.merge(self.slot_max_dirty[sid as usize]);
                if max_cls == VmDirtyClass::Layout {
                    return VmDirtyClass::Layout;
                }
            }
        }
        max_cls
    }

    pub fn affected_nodes(&self, dirty_keys: &HashSet<String>) -> HashMap<String, VmDirtyClass> {
        let mut out: HashMap<String, VmDirtyClass> = HashMap::new();
        for k in dirty_keys {
            if let Some(&sid) = self.key_to_slot.get(k) {
                for (nid, cls) in &self.slot_deps[sid as usize] {
                    out.entry(nid.clone())
                        .and_modify(|cur| *cur = cur.merge(*cls))
                        .or_insert(*cls);
                }
            }
        }
        out
    }

    pub fn to_schema_json(&self) -> String {
        serde_json::json!({
            "slots": self.key_to_slot,
            "count": self.slot_to_key.len(),
        })
        .to_string()
    }
}

struct BinCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> BinCursor<'a> {
    fn read_u8(&mut self) -> Result<u8, &'static str> {
        let b = *self.buf.get(self.pos).ok_or("eof_u8")?;
        self.pos += 1;
        Ok(b)
    }

    fn read_u16(&mut self) -> Result<u16, &'static str> {
        let end = self.pos.checked_add(2).ok_or("overflow_u16")?;
        let s = self.buf.get(self.pos..end).ok_or("eof_u16")?;
        self.pos = end;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, &'static str> {
        let end = self.pos.checked_add(4).ok_or("overflow_u32")?;
        let s = self.buf.get(self.pos..end).ok_or("eof_u32")?;
        self.pos = end;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn read_f32(&mut self) -> Result<f32, &'static str> {
        let end = self.pos.checked_add(4).ok_or("overflow_f32")?;
        let s = self.buf.get(self.pos..end).ok_or("eof_f32")?;
        self.pos = end;
        Ok(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn read_str(&mut self, len: usize) -> Result<String, &'static str> {
        let end = self.pos.checked_add(len).ok_or("overflow_str")?;
        let s = self.buf.get(self.pos..end).ok_or("eof_str")?;
        self.pos = end;
        std::str::from_utf8(s)
            .map(|v| v.to_string())
            .map_err(|_| "invalid_utf8")
    }
}

/// Applies a `VMB1` zero-JSON binary ViewModel patch onto `vm`.
pub fn apply_vm_binary_patch(
    data: &[u8],
    vm: &mut UiViewModel,
    slots: &VmSlotRegistry,
) -> Result<usize, &'static str> {
    let mut cur = BinCursor { buf: data, pos: 0 };
    let magic = cur.read_u32()?;
    if magic != VM_BIN_MAGIC {
        return Err("bad_magic");
    }
    let _flags = cur.read_u16()?;
    let entry_count = cur.read_u16()? as usize;

    for _ in 0..entry_count {
        let kind = cur.read_u8()?;
        let key = if kind < 10 {
            let sid = cur.read_u16()? as usize;
            slots
                .slot_to_key
                .get(sid)
                .cloned()
                .ok_or("unknown_slot_id")?
        } else {
            let klen = cur.read_u16()? as usize;
            cur.read_str(klen)?
        };
        let op_kind = if kind >= 10 { kind - 10 } else { kind };
        match op_kind {
            1 => {
                let v = cur.read_f32()?;
                vm.set_float(key, v);
            }
            2 => {
                let v = cur.read_u8()? != 0;
                vm.set_bool(key, v);
            }
            3 => {
                let len = cur.read_u32()? as usize;
                let s = cur.read_str(len)?;
                vm.set_string(key, s);
            }
            4 => {
                let cnt = cur.read_u32()? as usize;
                vm.set_list_count(key, cnt);
            }
            5 => {
                let item_cnt = cur.read_u32()? as usize;
                let mut items = Vec::with_capacity(item_cnt.min(16384));
                for _ in 0..item_cnt {
                    let slen = cur.read_u32()? as usize;
                    items.push(cur.read_str(slen)?);
                }
                vm.set_list(key, items);
            }
            _ => return Err("unknown_entry_kind"),
        }
    }
    Ok(entry_count)
}

#[derive(Clone, Debug)]
pub enum VmBinPatchItem<'a> {
    SlotFloat(u16, f32),
    SlotBool(u16, bool),
    SlotString(u16, &'a str),
    SlotListCount(u16, u32),
    KeyFloat(&'a str, f32),
    KeyBool(&'a str, bool),
    KeyString(&'a str, &'a str),
    KeyListCount(&'a str, u32),
}

pub fn encode_vm_binary_patch(items: &[VmBinPatchItem<'_>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + items.len() * 16);
    out.extend_from_slice(&VM_BIN_MAGIC.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(items.len().min(u16::MAX as usize) as u16).to_le_bytes());
    for item in items.iter().take(u16::MAX as usize) {
        match item {
            VmBinPatchItem::SlotFloat(sid, v) => {
                out.push(1);
                out.extend_from_slice(&sid.to_le_bytes());
                out.extend_from_slice(&v.to_le_bytes());
            }
            VmBinPatchItem::SlotBool(sid, v) => {
                out.push(2);
                out.extend_from_slice(&sid.to_le_bytes());
                out.push(u8::from(*v));
            }
            VmBinPatchItem::SlotString(sid, s) => {
                out.push(3);
                out.extend_from_slice(&sid.to_le_bytes());
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s.as_bytes());
            }
            VmBinPatchItem::SlotListCount(sid, c) => {
                out.push(4);
                out.extend_from_slice(&sid.to_le_bytes());
                out.extend_from_slice(&c.to_le_bytes());
            }
            VmBinPatchItem::KeyFloat(k, v) => {
                out.push(11);
                out.extend_from_slice(&(k.len() as u16).to_le_bytes());
                out.extend_from_slice(k.as_bytes());
                out.extend_from_slice(&v.to_le_bytes());
            }
            VmBinPatchItem::KeyBool(k, v) => {
                out.push(12);
                out.extend_from_slice(&(k.len() as u16).to_le_bytes());
                out.extend_from_slice(k.as_bytes());
                out.push(u8::from(*v));
            }
            VmBinPatchItem::KeyString(k, s) => {
                out.push(13);
                out.extend_from_slice(&(k.len() as u16).to_le_bytes());
                out.extend_from_slice(k.as_bytes());
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s.as_bytes());
            }
            VmBinPatchItem::KeyListCount(k, c) => {
                out.push(14);
                out.extend_from_slice(&(k.len() as u16).to_le_bytes());
                out.extend_from_slice(k.as_bytes());
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
    }
    out
}
