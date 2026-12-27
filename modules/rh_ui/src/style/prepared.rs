//! A document owns one declaration pool and a flat, length-prefixed index stream.
//! Only live templates get references to the pool. Selector matches, inherited
//! values, VM overrides and the layout result remain specific to each instance.
use super::*;
use crate::UiTemplateNode;
use std::hash::BuildHasher;
use std::ops::Range;
use std::sync::Arc;

#[derive(Default, Debug, Serialize, Deserialize)]
pub(crate) struct PreparedStyles {
    decls: Vec<CompiledDecl>,
    ops: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct InlinePlan {
    sheet: Arc<PreparedStyles>,
    base: Range<usize>,
    portrait: Range<usize>,
    landscape: Range<usize>,
    source: u64,
}

fn sources(n: &UiTemplateNode) -> [Option<&str>; 3] {
    [
        n.inline_style.as_deref(),
        n.attrs.get("style-portrait").map(String::as_str),
        n.attrs.get("style-landscape").map(String::as_str),
    ]
}

fn source_key(n: &UiTemplateNode) -> u64 {
    // A plan and its source stamp only live in this process. Include all
    // orientations and Option boundaries, even when an override is inactive.
    static HASHER: std::sync::LazyLock<hashbrown::DefaultHashBuilder> =
        std::sync::LazyLock::new(Default::default);
    HASHER.hash_one(sources(n))
}

impl InlinePlan {
    pub(crate) fn may_hide_children(&self) -> bool {
        [&self.base, &self.portrait, &self.landscape]
            .into_iter()
            .any(|range| {
                self.sheet.ops[range.clone()]
                    .iter()
                    .any(|&i| match &self.sheet.decls[i as usize] {
                        CompiledDecl::Display(UiDisplay::None) => true,
                        CompiledDecl::Dynamic(key, _) => key == "display",
                        _ => false,
                    })
            })
    }

    // Pool indices are local to each asset. Compare the actual instructions,
    // including inactive orientations, even when the source strings match.
    pub(crate) fn same_program(&self, other: &Self) -> bool {
        let equal = |a: &Range<usize>, b: &Range<usize>| {
            a.len() == b.len()
                && self.sheet.ops[a.clone()]
                    .iter()
                    .zip(&other.sheet.ops[b.clone()])
                    .all(|(&x, &y)| self.sheet.decls[x as usize] == other.sheet.decls[y as usize])
        };
        equal(&self.base, &other.base)
            && equal(&self.portrait, &other.portrait)
            && equal(&self.landscape, &other.landscape)
    }

    pub(crate) fn current(&self, node: &UiTemplateNode) -> bool {
        self.source == source_key(node)
    }

    pub(crate) fn apply(
        &self,
        sheet: &RhssStylesheet,
        env: &StyleMediaEnv,
        style: &mut UiComputedStyle,
    ) {
        let orientation = if env.viewport_h > env.viewport_w {
            &self.portrait
        } else {
            &self.landscape
        };
        let ops = &self.sheet.ops;
        for &i in ops[self.base.clone()]
            .iter()
            .chain(&ops[orientation.clone()])
        {
            match &self.sheet.decls[i as usize] {
                CompiledDecl::Dynamic(k, v) => sheet.apply_inline_value(style, k, v, env),
                d => apply_compiled_decl(style, d),
            }
        }
    }
}

impl PreparedStyles {
    /// Source reloads and subtree edits can use the same program as Cook without
    /// writing a temporary asset. Keep this before publishing the World bindings.
    pub(crate) fn prepare_source(root: &mut UiTemplateNode) -> Result<(), String> {
        let sheet = Self::compile(root);
        if !sheet.is_empty() {
            sheet.link(root)?;
        }
        Ok(())
    }

    pub(crate) fn compile(root: &UiTemplateNode) -> Self {
        let mut sheet = Self::default();
        sheet.visit(root, &mut hashbrown::HashMap::new());
        sheet
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.decls.is_empty()
    }

    fn visit<'a>(
        &mut self,
        node: &'a UiTemplateNode,
        indices: &mut hashbrown::HashMap<&'a str, u32>,
    ) {
        for src in sources(node).into_iter().flatten() {
            let start = self.ops.len();
            self.ops.push(0);
            for decl in split_declarations(src) {
                if let Some(&i) = indices.get(decl) {
                    self.ops.push(i);
                    continue;
                }
                let Some((key, v)) = decl.split_once(':') else {
                    continue;
                };
                let (key, v) = (key.trim(), v.trim());
                let op = if key.starts_with("--") || v.contains("var(") || v.contains("env(") {
                    CompiledDecl::Dynamic(key.into(), v.into())
                } else {
                    compile_declaration(&ascii_lower(key), v)
                };
                let i = self.decls.len() as u32;
                self.decls.push(op);
                indices.insert(decl, i);
                self.ops.push(i);
            }
            self.ops[start] = (self.ops.len() - start - 1) as u32;
        }
        for child in &node.children {
            self.visit(child, indices);
        }
    }

    pub(crate) fn link(self, root: &mut UiTemplateNode) -> Result<(), String> {
        // Validate all operands used as array indices before installing any state.
        for op in &self.decls {
            match op {
                CompiledDecl::PaddingIdx(i, _)
                | CompiledDecl::MarginIdx(i, _)
                | CompiledDecl::InsetIdx(i, _)
                    if *i >= 4 =>
                {
                    return Err("invalid cooked style edge".into());
                }
                CompiledDecl::MaterialTex(i, _) if *i >= 6 => {
                    return Err("invalid cooked material texture slot".into());
                }
                CompiledDecl::GridTemplateColumns(tokens, tracks)
                | CompiledDecl::GridTemplateRows(tokens, tracks)
                    if tokens.len() != tracks.len() =>
                {
                    return Err("inconsistent cooked grid tracks".into());
                }
                _ => {}
            }
        }
        let mut cursor = 0;
        let sheet = Arc::new(self);
        sheet.attach(root, &mut cursor)?;
        if cursor != sheet.ops.len() {
            return Err("trailing cooked style data".into());
        }
        Ok(())
    }

    fn attach(self: &Arc<Self>, n: &mut UiTemplateNode, cursor: &mut usize) -> Result<(), String> {
        let mut ranges = [0..0, 0..0, 0..0];
        let start = *cursor;
        for (src, range) in sources(n).into_iter().zip(&mut ranges) {
            if src.is_none() {
                continue;
            }
            let len = *self.ops.get(*cursor).ok_or("missing cooked style count")? as usize;
            *cursor += 1;
            if len > self.ops.len() - *cursor {
                return Err("truncated cooked style data".into());
            }
            *range = *cursor..*cursor + len;
            if self.ops[range.clone()]
                .iter()
                .any(|&i| i as usize >= self.decls.len())
            {
                return Err(format!("{} invalid cooked style index", n.id));
            }
            *cursor += len;
        }
        if *cursor != start {
            let [base, portrait, landscape] = ranges;
            n.style_plan = Some(Arc::new(InlinePlan {
                sheet: self.clone(),
                base,
                portrait,
                landscape,
                source: source_key(n),
            }));
        }
        for child in &mut n.children {
            self.attach(child, cursor)?;
        }
        Ok(())
    }
}
