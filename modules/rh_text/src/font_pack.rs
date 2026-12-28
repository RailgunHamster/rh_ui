//! Explicit, per-engine font instances. A pack can only address files below its directory.
use super::*;
use std::collections::BTreeMap;
use std::io::Read;

#[derive(Clone, Debug, PartialEq, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct FontInstance {
    pub axes: BTreeMap<String, f32>,
    pub features: BTreeMap<String, u32>,
    pub palette: u16,
    /// Inclusive scalar ranges. An empty list permits the full cmap.
    pub ranges: Vec<[u32; 2]>,
    /// Prefer this instance within its family and ranges.
    pub preferred: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    fonts: Vec<PackFace>,
    #[serde(default)]
    locale: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackFace {
    name: String,
    path: PathBuf,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    index: u32,
    #[serde(default)]
    family: FontFamilyKind,
    #[serde(default = "regular")]
    weight: u16,
    #[serde(default)]
    instance: FontInstance,
}
fn regular() -> u16 {
    400
}

fn tag(name: &str) -> Result<ttf_parser::Tag, String> {
    if name.len() != 4 || !name.bytes().all(|b| (32..=126).contains(&b)) {
        return Err("an OpenType tag must have four printable ASCII bytes".into());
    }
    Ok(ttf_parser::Tag::from_bytes(
        name.as_bytes().try_into().unwrap(),
    ))
}

impl FontInstance {
    pub(super) fn allows(&self, c: char) -> bool {
        self.ranges.is_empty()
            || self
                .ranges
                .iter()
                .any(|[lo, hi]| (*lo..=*hi).contains(&(c as u32)))
    }
    fn validate(&self, face: &ttf_parser::Face<'_>) -> Result<(), String> {
        if self.ranges.len() > 256
            || self.axes.len() > 32
            || self.features.len() > 64
            || self
                .ranges
                .iter()
                .any(|[a, b]| a > b || *b > 0x10ffff || (*a <= 0xdfff && *b >= 0xd800))
        {
            return Err("invalid font ranges or instance limits".into());
        }
        if self.palette >= face.color_palettes().map_or(1, |n| n.get()) {
            return Err("palette index out of range".into());
        }
        for name in self.features.keys() {
            tag(name)?;
        }
        for (name, value) in &self.axes {
            let key = tag(name)?;
            let axis = face
                .variation_axes()
                .into_iter()
                .find(|v| v.tag == key)
                .ok_or_else(|| format!("unknown axis {name}"))?;
            if !value.is_finite() || !(axis.min_value..=axis.max_value).contains(value) {
                return Err(format!("out of range axis {name}"));
            }
        }
        Ok(())
    }
}
impl FontSource {
    pub(super) fn coordinates(&self, weight: u16) -> impl Iterator<Item = (&str, f32)> {
        self.instance
            .axes
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .chain(
                (self.is_variable_wght && !self.instance.axes.contains_key("wght"))
                    .then_some(("wght", weight as f32)),
            )
    }
}

pub(super) fn bounded(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err("font resource exceeds size limit".into());
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > limit {
        return Err("font resource grew during read".into());
    }
    Ok(data)
}
impl TextShapingEngine {
    /// Register an independent face, including a collection member or a named variable instance.
    pub fn register_font(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        index: u32,
        family: FontFamilyKind,
        weight: u16,
        instance: FontInstance,
    ) -> Result<usize, String> {
        if name.trim().is_empty()
            || name.len() > 128
            || self.fonts.iter().any(|f| f.name == name)
            || !(1..=1000).contains(&weight)
            || bytes.len() > 64 * 1024 * 1024
        {
            return Err("invalid or duplicate font registration".into());
        }
        let face =
            ttf_parser::Face::parse(&bytes, index).map_err(|e| format!("invalid font: {e}"))?;
        instance.validate(&face)?;
        let id = self.fonts.len();
        self.add_font_bytes_styled(name, bytes, index, family, weight, !instance.preferred)?;
        Arc::get_mut(&mut self.fonts[id].source)
            .expect("newly created face")
            .instance = instance;
        Ok(id)
    }

    /// Returns a new revision only after every file and instance has passed validation.
    pub fn load_font_pack(&mut self, manifest: &Path) -> Result<usize, String> {
        let path = manifest.canonicalize().map_err(|e| e.to_string())?;
        let root = path.parent().ok_or("missing pack directory")?;
        self.load_font_pack_with(&bounded(&path, 256 * 1024)?, |rel, limit| {
            let file = root.join(rel).canonicalize().map_err(|e| e.to_string())?;
            if !file.starts_with(root) {
                return Err("font outside pack".into());
            }
            bounded(&file, limit)
        })
    }

    /// In-memory equivalent for Web, APK assets and sandboxed hosts. Resources are resolved
    /// only after path checks. Pass a trusted manifest and return the original font bytes.
    pub fn load_font_pack_with(
        &mut self,
        json: &[u8],
        mut read: impl FnMut(&Path, usize) -> Result<Vec<u8>, String>,
    ) -> Result<usize, String> {
        use sha2::{Digest, Sha256};
        if json.len() > 256 * 1024 {
            return Err("oversize font manifest".into());
        }
        let pack: Pack = serde_json::from_slice(json).map_err(|e| e.to_string())?;
        let n = pack.fonts.len();
        if !(1..=256).contains(&n) {
            return Err("a pack must have 1 to 256 faces".into());
        }
        let mut next = self.fork();
        let mut budget = 256 * 1024 * 1024;
        for f in pack.fonts {
            let raw = f.path.to_str().ok_or("non-UTF8 font path")?;
            if raw.is_empty()
                || raw.contains(['\\', ':', '\0', '?', '#', '%'])
                || raw.split('/').any(|p| matches!(p, "" | "." | ".."))
                || !f
                    .path
                    .components()
                    .all(|p| matches!(p, std::path::Component::Normal(_)))
            {
                return Err("font paths must be pack-relative".into());
            }
            let limit = budget.min(64 * 1024 * 1024);
            let bytes = read(&f.path, limit)?;
            if bytes.len() > limit {
                return Err("font resource exceeds size limit".into());
            }
            budget -= bytes.len();
            if let Some(expected) = f.sha256 {
                if !format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(&expected) {
                    return Err(format!("font checksum mismatch: {}", f.name));
                }
            }
            next.register_font(&f.name, bytes, f.index, f.family, f.weight, f.instance)?;
        }
        if let Some(locale) = pack.locale {
            if locale.is_empty()
                || locale.len() > 63
                || !locale
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return Err("invalid language tag".into());
            }
            next.active_locale = locale;
        }
        *self = next;
        Ok(n)
    }

    /// Remove a named instance and invalidate all dependent font indices.
    pub fn remove_font(&mut self, name: &str) -> bool {
        let Some(i) = self.fonts.iter().position(|f| f.name == name) else {
            return false;
        };
        self.fonts.remove(i);
        self.font_revision = next_font_revision();
        self.resolve_cache.clear_poison();
        self.shape_cache.clear_poison();
        self.resolve_cache.get_mut().unwrap().clear();
        self.shape_cache.get_mut().unwrap().clear();
        true
    }

    /// Only activated by an explicit host environment setting. A failed pack leaves defaults intact.
    pub fn install_configured_fonts(&mut self) -> Result<usize, String> {
        if let Some(file) = std::env::var_os("RH_TEXT_FONT_PACK").filter(|s| !s.is_empty()) {
            self.load_font_pack(Path::new(&file))
        } else {
            Ok(0)
        }
    }
}
#[cfg(test)]
mod portable_pack_tests {
    use super::*;
    use sha2::{Digest, Sha256};
    #[test]
    fn portable_assets_are_transactional_and_checked_before_use() {
        let font = include_bytes!("NotoColorEmoji-flagsonly.ttf");
        let hash = format!("{:x}", Sha256::digest(font));
        let mut e = TextShapingEngine::new_empty();
        let before = e.font_revision();
        for invalid in [
            "../a",
            "C:/fonts/a",
            "//server/a",
            "a%2f..",
            "https://foo",
            "a\\b",
        ] {
            let m = serde_json::json!({"fonts":[{"name":"A","path":invalid}]});
            assert!(
                e.load_font_pack_with(m.to_string().as_bytes(), |_, _| panic!(
                    "resolved invalid asset"
                ))
                .is_err()
            );
        }
        let first = serde_json::json!({"name":"A","path":"a.ttf","sha256":hash});
        let both = serde_json::json!({"fonts":[first,{"name":"B","path":"b.ttf","sha256":"bad"}]});
        assert!(
            e.load_font_pack_with(both.to_string().as_bytes(), |_, _| Ok(font.to_vec()))
                .is_err()
        );
        assert_eq!(e.font_revision(), before);
        assert!(e.font_names().is_empty());
        let ok = serde_json::json!({"fonts":[first]});
        assert_eq!(
            e.load_font_pack_with(ok.to_string().as_bytes(), |_, _| Ok(font.to_vec()))
                .unwrap(),
            1
        );
        assert_ne!(e.font_revision(), before);
    }
}
