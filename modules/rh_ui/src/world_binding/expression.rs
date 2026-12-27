//! Bounded World expressions. A branch owns two disjoint forward slices.
//! A cooked document must pass the same verifier as new source.
use super::{Code, Context, Program, Schema, Source, functions::*};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) enum Op {
    Num(f64),
    Bool(bool),
    Read(u16),
    Local(u8),
    Store,
    If(u16, u16),
    Builtin(Math),
    Call(u16),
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
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub(super) enum Math {
    Min,
    Max,
    Clamp,
    Lerp,
    Abs,
    Round,
    Floor,
    Ceil,
}
impl Math {
    fn parse(name: &str) -> Option<Self> {
        use Math::*;
        Some(match name {
            "min" => Min,
            "max" => Max,
            "clamp" => Clamp,
            "lerp" => Lerp,
            "abs" => Abs,
            "round" => Round,
            "floor" => Floor,
            "ceil" => Ceil,
            _ => return None,
        })
    }
    fn arity(self) -> usize {
        match self {
            Self::Min | Self::Max => 2,
            Self::Clamp | Self::Lerp => 3,
            _ => 1,
        }
    }
    fn run(self, v: &[f64]) -> Option<f64> {
        let x = v[0];
        Some(match self {
            Self::Min => x.min(v[1]),
            Self::Max => x.max(v[1]),
            Self::Clamp if v[1] <= v[2] => x.clamp(v[1], v[2]),
            Self::Clamp => return None,
            Self::Lerp => x + (v[1] - x) * v[2],
            Self::Abs => x.abs(),
            Self::Floor => x.floor(),
            Self::Ceil => x.ceil(),
            Self::Round => x.round(),
        })
    }
}
const MAX_DEPTH: usize = 32;
const MAX_LOCALS: usize = 16;
const MAX_STACK: usize = 64;
const MAX_OPS: usize = 256;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::{BinOp, Expr, Stmt, UnOp, parse::Parser};

// Syntax and read ordinals must not escape one compilation.
#[derive(Default)]
pub(super) struct Syntax {
    parsed: BTreeMap<String, Vec<Stmt>>,
    reads: super::ReadIndex,
}

use std::collections::BTreeMap;
impl Syntax {
    fn statements(&mut self, source: &str) -> Result<(&[Stmt], &mut super::ReadIndex), String> {
        if source.is_empty() {
            return Err("expected 1..512 bytes of binding source".into());
        }
        if !self.parsed.contains_key(source) {
            let tokens = source.parse::<TokenStream>().map_err(|e| e.to_string())?;
            let tokens = bounded_tokens(tokens, 0)?;
            let stmts = syn::Block::parse_within
                .parse2(tokens)
                .map_err(|e| e.to_string())?;
            if self.parsed.len() == 128 {
                self.parsed.clear()
            }
            self.parsed.insert(source.to_owned(), stmts);
        }
        Ok((&self.parsed[source], &mut self.reads))
    }
}

// Bound the input before descending into syn. RHUI's if(cond,a,b) spelling
// becomes a raw identifier call; ordinary Rust if/else is left untouched.
fn bounded_tokens(input: TokenStream, depth: usize) -> Result<TokenStream, String> {
    if depth > MAX_DEPTH {
        return Err("expression nested too deeply".into());
    }
    let mut output = TokenStream::new();
    let mut stream = input.into_iter().peekable();
    let mut prefix = 0;
    while let Some(mut token) = stream.next() {
        match &token {
            TokenTree::Group(g) => {
                token =
                    proc_macro2::Group::new(g.delimiter(), bounded_tokens(g.stream(), depth + 1)?)
                        .into();
            }
            TokenTree::Ident(name)
                if name == "if"
                    && matches!(stream.peek(),Some(TokenTree::Group(g))
                if g.delimiter()==Delimiter::Parenthesis && g.stream().into_iter().any(|t|matches!(t,TokenTree::Punct(p) if p.as_char()==','))) =>
            {
                token = proc_macro2::Ident::new_raw("if", name.span()).into();
            }
            TokenTree::Punct(p) if p.as_char() == '#' => {
                return Err("attributes are not allowed".into());
            }
            _ => {}
        }
        if matches!(token, TokenTree::Punct(_)) {
            prefix += 1;
            if prefix > MAX_DEPTH {
                return Err("too many consecutive operators".into());
            }
        } else {
            prefix = 0;
        }
        output.extend([token]);
    }
    Ok(output)
}

struct Lower<'a> {
    code: Code,
    locals: Vec<String>,
    program: &'a mut Program,
    reads: &'a mut super::ReadIndex,
    ctx: Context,
    schemas: &'a [Schema],
    catalog: &'a [UiFunctionSchema],
}

impl Program {
    pub(super) fn compile(
        &mut self,
        schemas: &[Schema],
        ctx: Context,
        src: &str,
        catalog: &[UiFunctionSchema],
        syntax: &mut Syntax,
    ) -> Result<Code, String> {
        if src.len() > 512 {
            return Err("expected 1..512 bytes of binding source".into());
        }
        let mut lower = || -> Result<Code, String> {
            let (mut stmts, reads) = syntax.statements(src.trim())?;
            let mut p = Lower {
                reads,
                code: Code::new(),
                locals: vec![],
                program: self,
                ctx,
                schemas,
                catalog,
            };
            if let [Stmt::Expr(Expr::Block(b), None)] = stmts
                && b.label.is_none()
            {
                stmts = &b.block.stmts;
            }
            let Some((Stmt::Expr(value, None), lets)) = stmts.split_last() else {
                return Err("expected final expression without a semicolon".into());
            };
            for stmt in lets {
                let Stmt::Local(local) = stmt else {
                    return Err("only immutable let bindings may precede the result".into());
                };
                let syn::Pat::Ident(pat) = &local.pat else {
                    return Err("expected a single local name".into());
                };
                let name = pat.ident.to_string();
                let init = local.init.as_ref().ok_or("let requires an initializer")?;
                if init.diverge.is_some()
                    || pat.by_ref.is_some()
                    || pat.mutability.is_some()
                    || pat.subpat.is_some()
                    || p.locals.contains(&name)
                    || p.locals.len() >= MAX_LOCALS
                {
                    return Err(format!(
                        "invalid or duplicate immutable local {name} (limit 16)"
                    ));
                }
                p.expr(&init.expr, 0)?;
                p.code.push(Op::Store);
                p.locals.push(name);
            }
            p.expr(value, 0)?;
            check(&p.code, &p.program.sources, &p.program.imports)?;
            Ok(p.code)
        };
        lower().map_err(|e| {
            let mut error = e;
            for (i, line) in src.lines().enumerate() {
                use std::fmt::Write;
                let _ = write!(error, "\n{}: {}", i + 1, line);
            }
            error
        })
    }
}

fn qualified(e: &Expr) -> Result<String, String> {
    let invalid = "expected a plain field or registered function path";
    match e {
        Expr::Path(p) if p.qself.is_none() && p.path.leading_colon.is_none() => {
            let mut name = String::new();
            for part in &p.path.segments {
                if !part.arguments.is_none() {
                    return Err(invalid.into());
                }
                if !name.is_empty() {
                    name.push('.')
                }
                name.push_str(&part.ident.to_string());
            }
            Ok(name)
        }
        Expr::Field(f) => {
            let syn::Member::Named(id) = &f.member else {
                return Err(invalid.into());
            };
            let mut base = qualified(&f.base)?;
            base.push('.');
            base.push_str(&id.to_string());
            Ok(base)
        }
        _ => Err(invalid.into()),
    }
}
fn only_expr(b: &syn::Block) -> Result<&Expr, String> {
    if let [Stmt::Expr(e, None)] = b.stmts.as_slice() {
        Ok(e)
    } else {
        Err("expected a single branch value".into())
    }
}
impl Lower<'_> {
    fn expr(&mut self, e: &Expr, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("expression nested too deeply".into());
        }
        let d = depth + 1;
        use Op::*;
        let op = match e {
            Expr::Paren(p) => return self.expr(&p.expr, d),
            Expr::Lit(v) => match &v.lit {
                syn::Lit::Bool(b) => Bool(b.value),
                syn::Lit::Int(n) if n.suffix().is_empty() => {
                    Num(n.base10_parse::<f32>().map_err(|_| "bad number")? as f64)
                }
                syn::Lit::Float(n) if n.suffix().is_empty() => {
                    Num(n.base10_parse::<f32>().map_err(|_| "bad number")? as f64)
                }
                _ => return Err("expected a bool or unsuffixed number".into()),
            },
            Expr::Path(_) | Expr::Field(_) => {
                let name = qualified(e)?;
                if let Some(i) = self.locals.iter().position(|n| n == &name) {
                    Local(i as u8)
                } else {
                    self.reads
                        .resolve(&mut self.program.sources, self.schemas, self.ctx, &name)?
                }
            }
            Expr::Unary(u) => {
                self.expr(&u.expr, d)?;
                match u.op {
                    UnOp::Neg(_) => Neg,
                    UnOp::Not(_) => Not,
                    _ => return Err("invalid unary operator".into()),
                }
            }
            Expr::Binary(b) => {
                self.expr(&b.left, d)?;
                self.expr(&b.right, d)?;
                match b.op {
                    BinOp::Add(_) => Add,
                    BinOp::Sub(_) => Sub,
                    BinOp::Mul(_) => Mul,
                    BinOp::Div(_) => Div,
                    BinOp::Gt(_) => Gt,
                    BinOp::Ge(_) => Ge,
                    BinOp::Lt(_) => Lt,
                    BinOp::Le(_) => Le,
                    BinOp::Eq(_) => Eq,
                    BinOp::Ne(_) => Ne,
                    BinOp::And(_) => And,
                    BinOp::Or(_) => Or,
                    _ => return Err("invalid binding operator".into()),
                }
            }
            Expr::If(i) => {
                let no = &i.else_branch.as_ref().ok_or("if requires else")?.1;
                return self.branch(&i.cond, only_expr(&i.then_branch)?, no, d);
            }
            Expr::Block(b) if b.label.is_none() => return self.expr(only_expr(&b.block)?, d),
            Expr::Call(c) => {
                let name = qualified(&c.func)?;
                if name == "r#if" && c.args.len() == 3 {
                    return self.branch(&c.args[0], &c.args[1], &c.args[2], d);
                }
                return self.call(&name, &c.args, d);
            }
            Expr::MethodCall(c) if c.turbofish.is_none() => {
                let name = format!("{}.{}", qualified(&c.receiver)?, c.method);
                return self.call(&name, &c.args, d);
            }
            _ => return Err("expression outside the RHUI pure subset".into()),
        };
        self.code.push(op);
        Ok(())
    }
    fn branch(&mut self, cond: &Expr, yes: &Expr, no: &Expr, d: usize) -> Result<(), String> {
        self.expr(cond, d)?;
        let pos = self.code.len();
        self.code.push(Op::If(0, 0));
        self.expr(yes, d)?;
        let middle = self.code.len();
        self.expr(no, d)?;
        self.code[pos] = Op::If((middle - pos - 1) as u16, (self.code.len() - middle) as u16);
        Ok(())
    }
    fn call(
        &mut self,
        name: &str,
        args: &syn::punctuated::Punctuated<Expr, syn::Token![,]>,
        depth: usize,
    ) -> Result<(), String> {
        let count = args.len();
        for arg in args {
            self.expr(arg, depth)?
        }

        let (op, arity) = if let Some(m) = Math::parse(name) {
            (Op::Builtin(m), m.arity())
        } else {
            let row = self
                .catalog
                .iter()
                .find(|f| f.name == name)
                .ok_or_else(|| format!("unknown pure function {name}"))?;
            let req = row.import();
            let imports = &mut self.program.imports;
            let i = imports.iter().position(|q| q == &req).unwrap_or_else(|| {
                imports.push(req);
                imports.len() - 1
            });
            (
                Op::Call(i.try_into().map_err(|_| "too many functions")?),
                row.params.len(),
            )
        };
        if count != arity {
            return Err(format!("{name} expects {arity} arguments, got {count}"));
        }
        self.code.push(op);
        Ok(())
    }
}
pub(super) fn check(code: &[Op], sources: &[Source], imports: &[Import]) -> Result<bool, String> {
    if code.len() > MAX_OPS {
        return Err("expression too long (256 ops)".into());
    }
    verify(code, sources, imports, &mut Vec::new(), 0, 0)
}
fn verify(
    mut code: &[Op],
    sources: &[Source],
    imports: &[Import],
    locals: &mut Vec<bool>,
    depth: usize,
    base: usize,
) -> Result<bool, String> {
    use Op::*;
    let bad = "invalid typed binding bytecode";
    if depth > MAX_DEPTH {
        return Err(bad.into());
    }
    let mut stack = Vec::new();
    while let Some((&op, tail)) = code.split_first() {
        code = tail;
        let boolean = match op {
            Read(i) => sources.get(i as usize).ok_or(bad)?.field.kind == 3,
            Bool(_) => true,
            Num(v) if v.is_finite() => false,
            Num(_) => return Err(bad.into()),
            Store => {
                if depth != 0 || stack.len() != 1 || locals.len() >= MAX_LOCALS {
                    return Err(bad.into());
                }
                locals.push(stack.pop().unwrap());
                continue;
            }
            Local(i) => *locals.get(i as usize).ok_or(bad)?,
            If(a, b) => {
                if stack.pop() != Some(true) {
                    return Err("if requires a bool condition".into());
                }
                let (yes, rest) = code.split_at_checked(a as usize).ok_or(bad)?;
                let (no, rest) = rest.split_at_checked(b as usize).ok_or(bad)?;
                code = rest;
                let ty = verify(yes, sources, imports, locals, depth + 1, base + stack.len())?;
                if ty != verify(no, sources, imports, locals, depth + 1, base + stack.len())? {
                    return Err("if branches must return the same type".into());
                }
                ty
            }
            Builtin(m) => {
                for _ in 0..m.arity() {
                    if stack.pop() != Some(false) {
                        return Err(format!("{m:?} requires numbers"));
                    }
                }
                false
            }
            Call(i) => {
                let req = imports.get(i as usize).ok_or(bad)?;
                for (j, t) in req.params.iter().enumerate().rev() {
                    if stack.pop() != Some(*t == UiType::Bool) {
                        return Err(format!("function argument {} requires {t:?}", j + 1));
                    }
                }
                req.result == UiType::Bool
            }
            Not | Neg => {
                let t = stack.pop().ok_or(bad)?;
                if t != matches!(op, Not) {
                    return Err("wrong unary operand type".into());
                }
                t
            }
            _ => {
                let a = stack.pop().ok_or(bad)?;
                let b = stack.pop().ok_or(bad)?;
                if a != b || (!matches!(op, Eq | Ne) && a != matches!(op, And | Or)) {
                    return Err("operator operand type mismatch".into());
                }
                !matches!(op, Add | Sub | Mul | Div)
            }
        };
        stack.push(boolean);
        if base + stack.len() > MAX_STACK {
            return Err("binding stack exceeds 64 entries".into());
        }
    }
    if stack.len() != 1 {
        return Err(bad.into());
    }
    Ok(stack[0])
}

pub(super) struct Inputs<'a> {
    pub values: &'a [Option<f64>],
    pub imports: &'a [Import],
    pub calls: &'a [Callback],
    pub locale: Option<&'a dyn crate::localization::LocalizationService>,
}
impl Inputs<'_> {
    pub fn eval(&self, code: &[Op]) -> Option<f64> {
        self.run(code, &mut [0.; MAX_STACK], &mut [0.; MAX_LOCALS])
    }
    // Only verified slices can reach this point. Nested branches share a bounded stack.
    fn run(&self, mut code: &[Op], s: &mut [f64], locals: &mut [f64]) -> Option<f64> {
        use Op::*;
        let mut top = 0;
        let mut next = 0;
        while let Some((&op, tail)) = code.split_first() {
            code = tail;
            let x = match op {
                Read(i) => self.values[i as usize]?,
                Num(n) => n,
                Bool(b) => u8::from(b) as f64,
                Local(i) => locals[i as usize],
                Store => {
                    top -= 1;
                    locals[next] = s[top];
                    next += 1;
                    continue;
                }
                If(a, b) => {
                    top -= 1;
                    let (yes, rest) = code.split_at(a as usize);
                    let (no, rest) = rest.split_at(b as usize);
                    code = rest;
                    self.run(if s[top] != 0. { yes } else { no }, &mut s[top..], locals)?
                }
                Builtin(m) => {
                    top -= m.arity();
                    m.run(&s[top..])?
                }
                Call(i) => {
                    let req = &self.imports[i as usize];
                    let end = top;
                    top -= req.params.len();
                    let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        self.calls[i as usize](&s[top..end])
                    }))
                    .ok()??;
                    if req.result == UiType::Bool && value != 0. && value != 1. {
                        return None;
                    }
                    value
                }
                Not => {
                    top -= 1;
                    u8::from(s[top] == 0.) as f64
                }
                Neg => {
                    top -= 1;
                    -s[top]
                }
                _ => {
                    top -= 2;
                    let (a, b) = (s[top], s[top + 1]);
                    match op {
                        Add => a + b,
                        Sub => a - b,
                        Mul => a * b,
                        Div => {
                            if b == 0. {
                                0.
                            } else {
                                a / b
                            }
                        }
                        _ => u8::from(match op {
                            Gt => a > b,
                            Ge => a >= b,
                            Lt => a < b,
                            Le => a <= b,
                            Eq => a == b,
                            Ne => a != b,
                            And => a != 0. && b != 0.,
                            Or => a != 0. || b != 0.,
                            _ => unreachable!(),
                        }) as f64,
                    }
                }
            };
            if !x.is_finite() {
                return None;
            }
            s[top] = x;
            top += 1;
        }
        Some(s[0])
    }
}
/// Find the interpolation terminator after any brace-delimited if branches.
pub(super) fn text_end(body: &str) -> Result<(&str, &str), String> {
    let mut depth = 0usize;
    for (i, c) in body.bytes().enumerate() {
        match c {
            b'{' => depth += 1,
            b'}' if depth > 0 => depth -= 1,
            b'}' if body[i..].starts_with("}}") => return Ok((&body[..i], &body[i + 2..])),
            _ => {}
        }
    }
    Err("unterminated text binding".into())
}

/// These are terminal text formatters. The numeric VM never handles a string.
pub(super) fn format_spec(expr: &str) -> Result<(&str, Option<(u8, bool)>), String> {
    if expr.len() > 512 {
        return Err("binding too long (512 bytes)".into());
    }
    for (name, percent) in [("fixed", false), ("percent", true)] {
        let Some(rest) = expr
            .trim()
            .strip_prefix(name)
            .and_then(|s| s.trim_start().strip_prefix('('))
        else {
            continue;
        };
        let (body, digits) = rest
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once(','))
            .ok_or("expected (expression, precision)")?;
        let digits = digits
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|n| *n <= 6)
            .ok_or("expected constant precision 0..6")?;
        return Ok((body, Some((digits, percent))));
    }
    Ok((expr, None))
}
