//! A host supplies one immutable snapshot per revision. Only fields exposed
//! to the UI belong in the schema. The host keeps ownership of its data.
use crate::PersistentEntityId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Stable FNV-1a key used by the template compiler and data providers.
pub fn key(name: &str) -> u64 {
    name.as_bytes().iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    U8 = 1,
    I8,
    Bool,
    U16,
    I16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Vec2,
    Vec3,
    Vec4,
    Quaternion,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub kind: FieldKind,
}

#[derive(Clone, Debug)]
pub struct Schema {
    pub type_name: String,
    pub schema_version: u32,
    pub fields: Vec<Field>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldKey {
    pub component: u64,
    pub version: u32,
    pub field: u64,
    pub kind: u32,
}
impl FieldKey {
    pub(crate) fn visible(self, snapshot: &Snapshot) -> bool {
        snapshot.schemas.iter().any(|s| {
            key(&s.type_name) == self.component
                && s.schema_version == self.version
                && s.fields
                    .iter()
                    .any(|f| key(&f.name) == self.field && f.kind as u32 == self.kind)
        })
    }
}

/// The generation must change when a record is replaced, even if the key is reused.
/// Numbers and vector lanes use little-endian bytes. Return None for a missing value.
pub struct Sample<'a> {
    pub generation: u64,
    pub bytes: &'a [u8],
}

pub trait Values: Send + Sync {
    fn get(&self, owner: PersistentEntityId, field: FieldKey) -> Option<Sample<'_>>;

    /// Optional sparse update. Return None when a full refresh is needed.
    fn changed_since(&self, _revision: u64, _component: u64) -> Option<&[PersistentEntityId]> {
        None
    }
}

pub struct Snapshot {
    pub history: u64,
    pub revision: u64,
    pub schemas: Arc<[Schema]>,
    pub values: Arc<dyn Values>,
}

pub trait DataSource: Send + Sync {
    fn snapshot(&self) -> Arc<Snapshot>;
}

impl<F: Fn() -> Arc<Snapshot> + Send + Sync> DataSource for F {
    fn snapshot(&self) -> Arc<Snapshot> {
        self()
    }
}

#[derive(Default, Clone)]
pub(crate) struct ReadCursor {
    pub(crate) token: Option<(u64, u64)>,
    ended: bool,
}

impl ReadCursor {
    pub fn sample<'a>(
        &mut self,
        s: &'a Snapshot,
        owner: PersistentEntityId,
        field: FieldKey,
    ) -> Option<&'a [u8]> {
        if self.ended {
            return None;
        }
        if !field.visible(s) {
            self.ended = true;
            return None;
        }
        let Some(value) = s.values.get(owner, field) else {
            self.ended = self.token.is_some();
            return None;
        };
        let next = (s.history, value.generation);
        if self.token.is_some_and(|old| old != next) {
            self.ended = true;
            return None;
        }
        self.token = Some(next);
        Some(value.bytes)
    }
}
