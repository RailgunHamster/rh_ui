//! Resolve an instance against a private template copy. Keep source nodes untouched.
use crate::UiTemplateNode as Node;
use std::collections::HashSet;

fn identity(node: &Node) -> &str {
    node.attrs.get("uid").unwrap_or(&node.id)
}

fn visit(node: &Node, f: &mut impl FnMut(&Node)) {
    f(node);
    for ch in &node.children {
        visit(ch, f);
    }
}

fn find<'a>(node: &'a mut Node, target: &str) -> Option<&'a mut Node> {
    if identity(node) == target {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| find(child, target))
}

fn remove(node: &mut Node, target: &str) -> bool {
    if let Some(index) = node.children.iter().position(|ch| identity(ch) == target) {
        node.children.remove(index);
        return true;
    }
    node.children.iter_mut().any(|child| remove(child, target))
}

pub(super) fn apply_edits(root: &mut Node, instance: &Node) -> Result<Vec<Node>, String> {
    let mut content = Vec::new();
    for op in &instance.children {
        if !matches!(
            op.tag.as_str(),
            "InstanceOverride" | "InstanceRemove" | "InstanceInsert"
        ) {
            content.push(op.clone());
            continue;
        }
        let target = op
            .attrs
            .get("target")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("{}: {} requires target", instance.id, op.tag))?;
        let mut count = 0;
        visit(root, &mut |n| {
            if identity(n) == target {
                count += 1;
            }
        });
        let conflict = |msg: &str| format!("{}: {} target '{}' {msg}", instance.id, op.tag, target);
        if count != 1 {
            return Err(conflict("is missing or ambiguous"));
        }
        if op.tag == "InstanceRemove" {
            if !op.children.is_empty() || !remove(root, target) {
                return Err(conflict("cannot remove root or accept children"));
            }
            continue;
        }
        let node = find(root, target).ok_or_else(|| conflict("not found"))?;
        if op.tag == "InstanceInsert" {
            if op.children.is_empty() {
                return Err(conflict("requires children"));
            }
            let index = match op.attrs.get("before") {
                Some(anchor) => node
                    .children
                    .iter()
                    .position(|n| identity(n) == anchor)
                    .ok_or_else(|| conflict(&format!("has no child '{anchor}'")))?,
                None => node.children.len(),
            };
            node.children.splice(index..index, op.children.clone());
            continue;
        }
        if !op.children.is_empty() || op.attrs.contains_key("uid") {
            return Err(conflict("cannot change identity or children"));
        }
        if let Some(style) = &op.inline_style {
            let current = node.inline_style.get_or_insert_with(String::new);
            if !current.is_empty() {
                current.push(';');
            }
            current.push_str(style);
        }
        if op.text.is_some() {
            node.text.clone_from(&op.text);
        }
        if op.on_click.is_some() {
            node.on_click.clone_from(&op.on_click);
        }
        if op.condition_expr.is_some() {
            node.condition_expr.clone_from(&op.condition_expr);
        }
        if !op.classes.is_empty() {
            node.classes.clone_from(&op.classes);
        }
        node.attrs.extend(
            op.attrs
                .iter()
                .filter(|(k, _)| *k != "target")
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        node.bindings.extend(op.bindings.clone());
    }
    let mut slots = HashSet::new();
    let mut duplicate = None;
    visit(root, &mut |n| {
        if n.tag.eq_ignore_ascii_case("Slot") {
            let name = n.name.clone().unwrap_or_default();
            if !slots.insert(name.clone()) {
                duplicate = Some(name);
            }
        }
    });
    if let Some(name) = duplicate {
        return Err(format!("{}: duplicate slot '{name}'", instance.id));
    }
    for child in &content {
        let name = child.attrs.get("slot").map_or("", String::as_str);
        if !slots.contains(name) {
            return Err(format!(
                "{}: no slot '{name}' for child '{}'",
                instance.id, child.id
            ));
        }
    }
    Ok(content)
}
