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
        let pack: Pack =
            serde_json::from_slice(&bounded(&path, 256 * 1024)?).map_err(|e| e.to_string())?;
        let n = pack.fonts.len();
        if !(1..=64).contains(&n) {
            return Err("a pack must have 1 to 64 faces".into());
        }
        let mut next = self.fork();
        let mut budget = 256 * 1024 * 1024;
        for f in pack.fonts {
            if !f
                .path
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_)))
            {
                return Err("font paths must be pack-relative".into());
            }
            let file = root
                .join(&f.path)
                .canonicalize()
                .map_err(|e| e.to_string())?;
            if !file.starts_with(root) {
                return Err("font outside pack".into());
            }
            let bytes = bounded(&file, budget.min(64 * 1024 * 1024))?;
            budget -= bytes.len();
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
