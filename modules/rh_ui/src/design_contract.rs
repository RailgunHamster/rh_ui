//! Language-independent bindings for a UI view. A field's id persists across
//! renames. Local VM slots remain an implementation detail of the current tree.
use crate::{UiTemplateNode, UiViewModel, VmSlotRegistry};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ViewContract {
    pub type_id: String,
    pub version: u32,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub kind: Kind,
}

#[derive(Copy, Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Bool,
    Float,
    Int64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ViewSnapshot {
    pub type_id: String,
    pub version: u32,
    pub values: BTreeMap<u32, Value>,
}

#[derive(Clone, Debug)]
pub struct Bindings {
    type_id: String,
    version: u32,
    fields: BTreeMap<u32, (Kind, Vec<String>)>,
}

impl ViewContract {
    pub fn compile(&self, root: &UiTemplateNode) -> Result<Bindings, String> {
        if self.version == 0 || self.type_id.trim().is_empty() {
            return Err("missing type_id or version".into());
        }
        let mut by_name = BTreeMap::new();
        let mut fields = BTreeMap::new();
        for f in &self.fields {
            if f.id == 0 || fields.insert(f.id, (f.kind, Vec::new())).is_some() {
                return Err(format!(
                    "{}: invalid or duplicate field id {}",
                    self.type_id, f.id
                ));
            }
            for key in std::iter::once(&f.name).chain(&f.aliases) {
                if !key.split('.').all(|part| {
                    !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                }) || by_name.insert(key.as_str(), f.id).is_some()
                {
                    return Err(format!(
                        "{}: invalid or duplicate name '{key}'",
                        self.type_id
                    ));
                }
            }
        }
        let mut ids = BTreeSet::new();
        fn check_ids<'a>(n: &'a UiTemplateNode, ids: &mut BTreeSet<&'a str>) -> Result<(), String> {
            if !ids.insert(&n.id) {
                return Err(format!("duplicate node id '{}'", n.id));
            }
            for c in &n.children {
                check_ids(c, ids)?;
            }
            Ok(())
        }
        check_ids(root, &mut ids)?;
        let slots = VmSlotRegistry::build_from_template(root);
        for (index, key) in slots.slot_to_key.iter().enumerate() {
            let id = by_name.get(key.as_str()).ok_or_else(|| {
                format!(
                    "{}: unbound field '{}' on {:?}",
                    self.type_id, key, slots.slot_deps[index]
                )
            })?;
            fields.get_mut(id).unwrap().1.push(key.clone());
        }
        Ok(Bindings {
            type_id: self.type_id.clone(),
            version: self.version,
            fields,
        })
    }
}

impl Bindings {
    /// Snapshots require all fields. No dirty flags are changed until the whole
    /// update has been checked. Setter equality checks keep unchanged data clean.
    pub fn apply(&self, snapshot: &ViewSnapshot, vm: &mut UiViewModel) -> Result<(), String> {
        if snapshot.type_id != self.type_id || snapshot.version != self.version {
            return Err(format!(
                "expected {} v{}, got {} v{}",
                self.type_id, self.version, snapshot.type_id, snapshot.version
            ));
        }
        for id in snapshot.values.keys() {
            if !self.fields.contains_key(id) {
                return Err(format!("unknown field id {id}"));
            }
        }
        for (id, (kind, _)) in &self.fields {
            let v = snapshot
                .values
                .get(id)
                .ok_or_else(|| format!("missing field {id}"))?;
            let valid = match kind {
                Kind::Text => v.is_string(),
                Kind::Bool => v.is_boolean(),
                Kind::Float => v.as_f64().is_some_and(|n| (n as f32).is_finite()),
                Kind::Int64 => v.is_i64(),
            };
            if !valid {
                return Err(format!("field {id} expected {kind:?}"));
            }
        }
        for (id, (kind, keys)) in &self.fields {
            let value = &snapshot.values[id];
            for k in keys {
                match kind {
                    Kind::Text => vm.set_string(k, value.as_str().unwrap()),
                    Kind::Bool => vm.set_bool(k, value.as_bool().unwrap()),
                    Kind::Float => vm.set_float(k, value.as_f64().unwrap() as f32),
                    // Text-only projection avoids losing integer precision to f32.
                    Kind::Int64 => vm.set_string(k, value.as_i64().unwrap().to_string()),
                }
            }
        }
        Ok(())
    }
}
