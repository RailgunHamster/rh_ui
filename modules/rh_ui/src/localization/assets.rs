//! Unified Asset-Level Locale Redirector (`LocaleAssetRedirector`).
//!
//! Resolves logical asset keys (2D UI artwork/logos/stamps, `.rhmotion` image slots,
//! 3D world signboard textures, VO audio clips) via:
//! 1. Explicit `Localization/asset_overrides.json` mappings along the active locale fallback chain.
//! 2. Convention suffix fallback (`foo.<locale>.png` / `ui:badge.<locale>` -> fallback locale -> base).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LocaleAssetRedirector {
    /// `logical_key -> (normalized_locale_lower -> resolved_asset_key)`
    pub overrides: BTreeMap<String, BTreeMap<String, String>>,
    /// Known resident/packed asset keys (e.g. `ui:ns_badge.zh-CN`, `ui:ns_badge.en-US`, `audio:vo_intro.ja-JP`)
    /// used for deterministic convention suffix fallback without guessing nonexistent keys!
    pub known_assets: BTreeSet<String>,
    /// Case-insensitive lookup index `lower_key -> canonical_key`
    known_lower: BTreeMap<String, String>,
}

impl LocaleAssetRedirector {
    pub fn register_override(&mut self, logical_key: &str, locale: &str, asset_key: &str) {
        let lk = logical_key.trim();
        let loc = locale.trim().to_ascii_lowercase();
        let ak = asset_key.trim();
        if lk.is_empty() || loc.is_empty() || ak.is_empty() {
            return;
        }
        self.overrides
            .entry(lk.to_string())
            .or_default()
            .insert(loc, ak.to_string());
    }

    pub fn register_known_asset_key(&mut self, asset_key: &str) {
        let ak = asset_key.trim();
        if ak.is_empty() {
            return;
        }
        self.known_assets.insert(ak.to_string());
        self.known_lower
            .insert(ak.to_ascii_lowercase(), ak.to_string());
    }

    /// Loads `Localization/asset_overrides.json`. Supports both:
    /// - `{ "overrides": { "ui.badge": { "zh-CN": "ui:ns_badge.zh-CN", "en-US": "ui:ns_badge.en-US" } } }`
    /// - Flat `{ "ui.badge": { "zh-CN": "...", "en-US": "..." } }`
    pub fn load_overrides_json(&mut self, json_str: &str) -> Result<usize, String> {
        let val: serde_json::Value = serde_json::from_str(json_str)
            .map_err(|e| format!("invalid asset_overrides.json: {e}"))?;
        let map_obj = if let Some(ov) = val.get("overrides") {
            ov.as_object().ok_or_else(|| {
                "asset_overrides.json 'overrides' must be a JSON object".to_string()
            })?
        } else {
            val.as_object()
                .ok_or_else(|| "asset_overrides.json must be a JSON object".to_string())?
        };
        let mut count = 0usize;
        for (logical_key, locale_map) in map_obj {
            if logical_key.trim().is_empty() {
                return Err("asset_overrides.json logical key cannot be empty".to_string());
            }
            let lm = locale_map.as_object().ok_or_else(|| {
                format!("asset_overrides.json entry '{logical_key}' must be a JSON object")
            })?;
            for (loc, target) in lm {
                if loc.trim().is_empty() {
                    return Err(format!(
                        "asset_overrides.json locale for '{logical_key}' cannot be empty"
                    ));
                }
                let target_s = target.as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| {
                    format!("asset_overrides.json target for '{logical_key}.{loc}' must be a non-empty string")
                })?;
                self.register_override(logical_key, loc, target_s);
                count += 1;
            }
        }
        Ok(count)
    }

    /// Resolves `logical_key` along `fallback_chain` (e.g. `["zh-TW", "zh-CN", "en-US"]`):
    /// 1. Explicit override matching exact locale or primary language subtag (`zh-TW`, `zh`, `zh-CN`, `en-US`, `en`, `default`).
    /// 2. Convention suffix lookup in `known_assets`:
    ///    - If `logical_key` has file extension (`foo.png`), tries `foo.<locale>.png` -> `foo.<lang>.png` -> `foo.png`.
    ///    - Otherwise (`ui:ns_badge`), tries `ui:ns_badge.<locale>` -> `ui:ns_badge.<lang>` -> `ui:ns_badge`.
    /// 3. Falls back cleanly to `logical_key` unchanged.
    pub fn resolve(&self, logical_key: &str, fallback_chain: &[String]) -> String {
        let key = logical_key.trim();
        if key.is_empty() {
            return String::new();
        }

        // 1. Explicit overrides along fallback chain
        if let Some(loc_map) = self.overrides.get(key) {
            for loc in fallback_chain {
                let low = loc.to_ascii_lowercase();
                if let Some(hit) = loc_map.get(&low) {
                    return hit.clone();
                }
                if let Some((lang, _)) = low.split_once('-') {
                    if let Some(hit) = loc_map.get(lang) {
                        return hit.clone();
                    }
                }
            }
            if let Some(hit) = loc_map.get("default").or_else(|| loc_map.get("*")) {
                return hit.clone();
            }
        }

        // 2. Convention suffix fallback against known resident/packed asset keys
        if !self.known_lower.is_empty() {
            let (stem, ext) = split_asset_extension(key);
            for loc in fallback_chain {
                let low = loc.to_ascii_lowercase();
                for tag in locale_candidate_tags(&low) {
                    let cand = if let Some(e) = ext {
                        format!("{stem}.{tag}.{e}")
                    } else {
                        format!("{stem}.{tag}")
                    };
                    if let Some(canonical) = self.known_lower.get(&cand.to_ascii_lowercase()) {
                        return canonical.clone();
                    }
                }
            }
            if let Some(canonical) = self.known_lower.get(&key.to_ascii_lowercase()) {
                return canonical.clone();
            }
        }

        key.to_string()
    }
}

fn split_asset_extension(key: &str) -> (&str, Option<&str>) {
    // Only treat the trailing `.ext` as a file extension if it looks like a real asset extension
    // (after the last `/` or `:`) so keys like `ui.nightshift_emblem` aren't split on `ui.`.
    let tail_start = key.rfind(['/', '\\', ':']).map(|p| p + 1).unwrap_or(0);
    let tail = &key[tail_start..];
    if let Some(dot_rel) = tail.rfind('.') {
        let ext = &tail[dot_rel + 1..];
        let is_known_ext = matches!(
            ext.to_ascii_lowercase().as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "webp"
                | "ktx2"
                | "dds"
                | "hdr"
                | "exr"
                | "ogg"
                | "wav"
                | "mp3"
                | "rhmotion"
                | "rhui"
        );
        if is_known_ext {
            return (&key[..tail_start + dot_rel], Some(ext));
        }
    }
    (key, None)
}

fn locale_candidate_tags(loc_lower: &str) -> Vec<&str> {
    let mut out = vec![loc_lower];
    if let Some((lang, _)) = loc_lower.split_once('-') {
        if !lang.is_empty() {
            out.push(lang);
        }
    }
    out
}
