//! Pristine default atlases share an immutable zero slice. First write allocates
//! zeroed storage directly, without copying a 16 MiB template or requiring a lock.
use std::{
    ops::{Deref, DerefMut},
    sync::OnceLock,
};

const R8: usize = 2048 * 2048;
const RGBA: usize = R8 * 4;

pub struct AtlasPixels {
    len: usize,
    owned: Option<Vec<u8>>,
}

impl AtlasPixels {
    pub(crate) fn new(len: usize) -> Self {
        // Keep nonstandard sizes independent; never grow a global size-keyed cache.
        let owned = (!matches!(len, R8 | RGBA)).then(|| vec![0; len]);
        Self { len, owned }
    }

    /// Only true while the pixels are guaranteed zero, without scanning the image.
    pub fn is_pristine(&self) -> bool {
        self.owned.is_none()
    }

    pub(crate) fn reset(&mut self) {
        if matches!(self.len, R8 | RGBA) {
            self.owned = None;
        } else {
            self.owned.as_mut().unwrap().fill(0);
        }
    }
}

impl Deref for AtlasPixels {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        static ZERO: OnceLock<Vec<u8>> = OnceLock::new();
        match &self.owned {
            Some(pixels) => pixels,
            None => &ZERO.get_or_init(|| vec![0; RGBA])[..self.len],
        }
    }
}
impl DerefMut for AtlasPixels {
    fn deref_mut(&mut self) -> &mut [u8] {
        self.owned.get_or_insert_with(|| vec![0; self.len])
    }
}
