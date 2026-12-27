use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;
/// Persistent disk & network entity identity (never an array slot index).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PersistentEntityId(pub Uuid);

impl PersistentEntityId {
    pub fn from_name(name: &str) -> Self {
        Self(Uuid::new_v5(&Uuid::NAMESPACE_OID, name.as_bytes()))
    }

    pub fn parse(s: &str) -> Result<Self, uuid::Error> {
        Ok(Self(Uuid::parse_str(s)?))
    }

    pub fn nil() -> Self {
        Self(Uuid::nil())
    }

    pub fn is_nil(&self) -> bool {
        self.0.is_nil()
    }

    pub fn to_bytes(&self) -> [u8; 16] {
        *self.0.as_bytes()
    }

    pub fn from_bytes(b: [u8; 16]) -> Self {
        Self(Uuid::from_bytes(b))
    }

    pub fn to_u64_pair(&self) -> (u64, u64) {
        let b = self.0.as_bytes();
        let hi = u64::from_le_bytes(b[0..8].try_into().unwrap());
        let lo = u64::from_le_bytes(b[8..16].try_into().unwrap());
        (hi, lo)
    }

    pub fn from_u64_pair(hi: u64, lo: u64) -> Self {
        let mut b = [0u8; 16];
        b[0..8].copy_from_slice(&hi.to_le_bytes());
        b[8..16].copy_from_slice(&lo.to_le_bytes());
        Self(Uuid::from_bytes(b))
    }
}

impl fmt::Display for PersistentEntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Debug for PersistentEntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Entity({})", self.0)
    }
}
