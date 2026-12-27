//! Font fallback and localization services for screen UI.
#![forbid(unsafe_code)]

pub mod assets;
pub mod fluent;

pub use assets::LocaleAssetRedirector;
pub use fluent::{
    FluentLocaleCatalog, FtlMessage, LocArg, format_ftl_pattern, parse_ftl_catalog,
    parse_langid_or_default,
};

use parking_lot::RwLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

/// Exclusive Cordis service key for localization (`RL-L10N01`).
pub const SVC_LOCALIZATION: &str = "svc.localization";

/// Per-locale typography, script direction, and CJK Han Unification font priority metadata.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleTypographyInfo {
    pub locale: String,
    pub is_rtl: bool,
    pub fallback_chain: Vec<String>,
    pub font_fallback_priority: Vec<String>,
}

/// Abstract swappable localization service contract consumed by `rh_ui`, `rh_runtime`, and C# Game SDK.
pub trait LocalizationService: Send + Sync {
    fn provider_id(&self) -> &str;
    fn active_locale(&self) -> String;
    fn set_locale(&self, locale: &str) -> Result<(), String>;
    fn pseudo_localize(&self) -> bool;
    fn set_pseudo_localize(&self, enabled: bool);
    fn locale_version(&self) -> u64;
    fn is_rtl(&self) -> bool;
    fn fallback_chain(&self) -> Vec<String>;
    fn font_fallback_priority(&self) -> Vec<String>;
    fn get(&self, key: &str, args: &BTreeMap<String, LocArg>, attr: Option<&str>)
    -> Option<String>;
    fn get_for_locale(
        &self,
        locale: &str,
        key: &str,
        args: &BTreeMap<String, LocArg>,
        attr: Option<&str>,
    ) -> Option<String> {
        let _ = locale;
        self.get(key, args, attr)
    }
    fn get_or_key(&self, key: &str, args: &BTreeMap<String, LocArg>, attr: Option<&str>) -> String {
        self.get(key, args, attr).unwrap_or_else(|| key.to_string())
    }
    fn get_compact(&self, key: &str, args: &BTreeMap<String, LocArg>) -> Option<String> {
        self.get(key, args, Some("compact"))
            .or_else(|| self.get(key, args, Some("short")))
    }
    fn has_key(&self, key: &str) -> bool;
    fn has_key_exact(&self, locale: &str, key: &str) -> bool {
        let _ = locale;
        self.has_key(key)
    }
    fn load_ftl(&self, locale: &str, ftl_source: &str) -> Result<usize, String>;
    fn register_asset_override(&self, logical_key: &str, locale: &str, asset_key: &str);
    fn load_asset_overrides_json(&self, json_str: &str) -> Result<usize, String>;
    fn register_known_asset_key(&self, asset_key: &str);
    fn resolve_asset(&self, logical_key: &str) -> String;
    fn typography_info(&self) -> LocaleTypographyInfo {
        LocaleTypographyInfo {
            locale: self.active_locale(),
            is_rtl: self.is_rtl(),
            fallback_chain: self.fallback_chain(),
            font_fallback_priority: self.font_fallback_priority(),
        }
    }
    fn snapshot_json(&self) -> Value;
}

/// Returns true if a BCP-47 locale uses a Right-to-Left script (`ar`, `he`, `fa`, `ur`).
pub fn is_rtl_locale(locale: &str) -> bool {
    let low = locale.trim().to_ascii_lowercase();
    let lang = low.split(['-', '_']).next().unwrap_or("");
    matches!(lang, "ar" | "he" | "iw" | "fa" | "ur" | "ps" | "yi")
}

/// Validates and canonicalizes a BCP-47 locale tag (`zh_cn` -> `zh-CN`), rejecting empty or malformed tags.
pub fn validate_locale_tag(locale: &str) -> Result<String, String> {
    let raw = locale.trim().replace('_', "-");
    if raw.is_empty() {
        return Err("invalid_locale:empty".to_string());
    }
    raw.parse::<unic_langid::LanguageIdentifier>()
        .map_err(|_| format!("invalid_locale:{locale}"))?;
    Ok(normalize_locale_tag(&raw))
}

/// Canonicalizes locale tags like `zh_cn` -> `zh-CN`, `en_us` -> `en-US`, `ar_sa` -> `ar-SA`.
pub fn normalize_locale_tag(locale: &str) -> String {
    let raw = locale.trim().replace('_', "-");
    if raw.is_empty() {
        return "en-US".to_string();
    }
    let parts: Vec<&str> = raw.split('-').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [lang] => lang.to_ascii_lowercase(),
        [lang, region] if region.len() == 2 => {
            format!(
                "{}-{}",
                lang.to_ascii_lowercase(),
                region.to_ascii_uppercase()
            )
        }
        [lang, script] if script.len() == 4 => {
            let mut sc = script.to_ascii_lowercase();
            if let Some(first) = sc.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            format!("{}-{}", lang.to_ascii_lowercase(), sc)
        }
        [lang, script, region, ..] => {
            let mut sc = script.to_ascii_lowercase();
            if let Some(first) = sc.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            format!(
                "{}-{}-{}",
                lang.to_ascii_lowercase(),
                sc,
                region.to_ascii_uppercase()
            )
        }
        _ => raw,
    }
}

/// Computes deterministic locale fallback chain (e.g. `zh-TW -> zh-CN -> en-US`, `ar-SA -> ar -> en-US`).
pub fn default_fallback_chain(locale: &str) -> Vec<String> {
    let norm = normalize_locale_tag(locale);
    let low = norm.to_ascii_lowercase();
    let mut chain = vec![norm.clone()];
    let mut push_unique = |tag: &str| {
        if !chain.iter().any(|x| x.eq_ignore_ascii_case(tag)) {
            chain.push(tag.to_string());
        }
    };

    if low == "zh-tw" || low == "zh-hk" || low == "zh-hant" || low.starts_with("zh-hant-") {
        push_unique("zh-TW");
        push_unique("zh-CN");
        push_unique("zh");
        push_unique("en-US");
    } else if low.starts_with("zh") {
        push_unique("zh-CN");
        push_unique("zh");
        push_unique("en-US");
    } else {
        if let Some((lang, _)) = norm.split_once('-') {
            push_unique(&lang.to_ascii_lowercase());
        }
        push_unique("en-US");
        push_unique("en");
    }
    chain
}

/// Returns CJK Han Unification & script-specific font fallback priority prefixes for a locale.
pub fn default_font_fallback_priority(locale: &str) -> Vec<String> {
    let low = normalize_locale_tag(locale).to_ascii_lowercase();
    if low == "zh-tw" || low == "zh-hk" || low.starts_with("zh-hant") {
        vec![
            "NotoSansTC".into(),
            "MicrosoftJhengHei".into(),
            "NotoSansSC".into(),
            "SarasaUiSC".into(),
            "MicrosoftYaHei".into(),
            "Inter".into(),
            "SegoeUI".into(),
        ]
    } else if low.starts_with("zh") {
        vec![
            "NotoSansSC".into(),
            "SarasaUiSC".into(),
            "MiSans".into(),
            "MicrosoftYaHei".into(),
            "Inter".into(),
            "SegoeUI".into(),
        ]
    } else if low.starts_with("ja") {
        vec![
            "NotoSansJP".into(),
            "NotoSerifJP".into(),
            "YuGothic".into(),
            "Meiryo".into(),
            "NotoSansSC".into(),
            "Inter".into(),
            "SegoeUI".into(),
        ]
    } else if low.starts_with("ko") {
        vec![
            "NotoSansKR".into(),
            "MalgunGothic".into(),
            "NotoSansSC".into(),
            "Inter".into(),
            "SegoeUI".into(),
        ]
    } else if is_rtl_locale(&low) {
        vec![
            "NotoSansArabic".into(),
            "SegoeUI".into(),
            "Tahoma".into(),
            "Arial".into(),
            "Inter".into(),
            "NotoSansSC".into(),
        ]
    } else {
        vec![
            "Inter".into(),
            "IBMPlexSans".into(),
            "SegoeUI".into(),
            "NotoSansSC".into(),
            "MicrosoftYaHei".into(),
        ]
    }
}

/// Applies deterministic >= 1.5× pseudo-localization while preserving inline rich-text tags (`<...>`).
/// Example: `"Switch"` -> `"[Şŵîţĉĥ ~~~]"` (visibly expanded and accented to expose clipping/overflows).
pub fn pseudo_localize_string(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity((input.len() * 2) + 12);
    out.push('[');
    let mut visible_chars = 0usize;
    let mut in_tag = false;
    for ch in input.chars() {
        if ch == '<' {
            in_tag = true;
            out.push(ch);
            continue;
        }
        if ch == '>' && in_tag {
            in_tag = false;
            out.push(ch);
            continue;
        }
        if in_tag {
            out.push(ch);
            continue;
        }
        visible_chars += 1;
        out.push(pseudo_accent_char(ch));
    }
    // Expand by >= 50% visible character count (at least 3 pad glyphs) so 1.5x layout audit is rigorous!
    let extra = ((visible_chars as f32) * 0.5).ceil() as usize;
    let pad_count = extra.max(3);
    out.push(' ');
    for _ in 0..pad_count {
        out.push('~');
    }
    out.push(']');
    out
}

fn pseudo_accent_char(c: char) -> char {
    match c {
        'a' => 'á',
        'e' => 'é',
        'i' => 'î',
        'o' => 'ö',
        'u' => 'û',
        'A' => 'Á',
        'E' => 'É',
        'I' => 'Î',
        'O' => 'Ö',
        'U' => 'Û',
        'c' => 'ç',
        'n' => 'ñ',
        's' => 'š',
        'y' => 'ý',
        other => other,
    }
}

/// Parses inline `loc-args="count=3,name=Nikki"` or JSON `{"count": 3, "name": "Nikki"}` into `LocArg` map.
pub fn parse_loc_args_str(raw: &str) -> BTreeMap<String, LocArg> {
    let mut out = BTreeMap::new();
    let t = raw.trim();
    if t.is_empty() {
        return out;
    }
    if t.starts_with('{') {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(t) {
            for (k, v) in map {
                let arg = match v {
                    Value::Number(n) => {
                        if let Some(i) = n.as_i64() {
                            LocArg::Int(i)
                        } else if let Some(f) = n.as_f64() {
                            LocArg::Float(f)
                        } else {
                            LocArg::Text(n.to_string())
                        }
                    }
                    Value::String(s) => LocArg::Text(s),
                    Value::Bool(b) => LocArg::Text(b.to_string()),
                    other => LocArg::Text(other.to_string()),
                };
                out.insert(k, arg);
            }
            return out;
        }
    }
    for pair in t.split([',', ';']) {
        let p = pair.trim();
        if let Some((k, v)) = p.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                if let Ok(i) = val.parse::<i64>() {
                    out.insert(key.to_string(), LocArg::Int(i));
                } else if let Ok(f) = val.parse::<f64>() {
                    out.insert(key.to_string(), LocArg::Float(f));
                } else {
                    out.insert(key.to_string(), LocArg::Text(val.to_string()));
                }
            }
        }
    }
    out
}

#[derive(Default)]
struct LocalizationState {
    active_locale: String,
    pseudo_localize: bool,
    /// `locale_lower -> FluentLocaleCatalog` (official Mozilla `fluent-bundle` + `intl-memoizer`)
    catalogs: BTreeMap<String, FluentLocaleCatalog>,
    /// Custom per-locale fallback chains (overrides `default_fallback_chain` when present)
    custom_fallbacks: BTreeMap<String, Vec<String>>,
    /// Unified `LocaleAssetRedirector`
    assets: LocaleAssetRedirector,
}

/// Built-in Project Fluent + `LocaleAssetRedirector` localization service (`localization.default`).
pub struct DefaultLocalizationService {
    state: RwLock<LocalizationState>,
    version: AtomicU64,
}

/// Alias for [`DefaultLocalizationService`] matching the Project Fluent service name.
pub type FluentLocalizationService = DefaultLocalizationService;

impl DefaultLocalizationService {
    pub fn new(initial_locale: impl Into<String>) -> Self {
        let loc = normalize_locale_tag(&initial_locale.into());
        Self {
            state: RwLock::new(LocalizationState {
                active_locale: loc,
                pseudo_localize: false,
                catalogs: BTreeMap::new(),
                custom_fallbacks: BTreeMap::new(),
                assets: LocaleAssetRedirector::default(),
            }),
            version: AtomicU64::new(1),
        }
    }

    pub fn set_custom_fallback_chain(&self, locale: &str, chain: Vec<String>) {
        let mut st = self.state.write();
        st.custom_fallbacks
            .insert(normalize_locale_tag(locale).to_ascii_lowercase(), chain);
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    fn resolve_chain_for_locale_locked(st: &LocalizationState, locale: &str) -> Vec<String> {
        let norm = normalize_locale_tag(locale);
        let low = norm.to_ascii_lowercase();
        if let Some(custom) = st.custom_fallbacks.get(&low) {
            return custom.clone();
        }
        default_fallback_chain(&norm)
    }

    fn resolve_chain_locked(st: &LocalizationState) -> Vec<String> {
        Self::resolve_chain_for_locale_locked(st, &st.active_locale)
    }

    /// Evaluates `key` for `locale` using its fallback chain WITHOUT mutating `active_locale`
    /// (safe for concurrent multi-user HTTP requests), respecting `pseudo_localize` if enabled.
    pub fn get_for_locale(
        &self,
        locale: &str,
        key: &str,
        args: &BTreeMap<String, LocArg>,
        attr: Option<&str>,
    ) -> Option<String> {
        let k = key.trim();
        if k.is_empty() {
            return None;
        }
        let st = self.state.read();
        let chain = Self::resolve_chain_for_locale_locked(&st, locale);
        let pseudo = st.pseudo_localize;

        for loc in &chain {
            let loc_low = loc.to_ascii_lowercase();
            if let Some(cat) = st.catalogs.get(&loc_low)
                && let Some(rendered) = cat.format(k, args, attr)
            {
                return Some(if pseudo {
                    pseudo_localize_string(&rendered)
                } else {
                    rendered
                });
            }
        }
        None
    }

    /// Returns true if `key` is explicitly defined in the exact normalized `locale` catalog
    /// (without falling back to parent or `en-US` locales).
    pub fn has_key_exact(&self, locale: &str, key: &str) -> bool {
        let k = key.trim();
        if k.is_empty() {
            return false;
        }
        let loc_low = normalize_locale_tag(locale).to_ascii_lowercase();
        let st = self.state.read();
        st.catalogs
            .get(&loc_low)
            .is_some_and(|cat| cat.has_message(k))
    }

    /// Parses `ftl_source` with the official `fluent_syntax::parser::parse` AST and returns
    /// structured inspection JSON (`ok`, `errors`, `messages`, `terms`, `duplicateIds`).
    pub fn inspect_ftl_source(ftl_source: &str) -> Value {
        inspect_ftl_source(ftl_source)
    }
}

/// Parses `ftl_source` using official `fluent_syntax::parser::parse` and returns:
/// `{ "ok": bool, "errors": [string], "messages": { "<id>": { "hasValue": bool, "attributes": [string], "variables": [string] } }, "terms": [string], "duplicateIds": [string] }`.
pub fn inspect_ftl_source(ftl_source: &str) -> Value {
    use fluent_syntax::ast;

    fn collect_inline_vars<'a>(expr: &ast::InlineExpression<&'a str>, vars: &mut BTreeSet<String>) {
        match expr {
            ast::InlineExpression::VariableReference { id } => {
                vars.insert(id.name.to_string());
            }
            ast::InlineExpression::Placeable { expression } => {
                collect_expr_vars(expression, vars);
            }
            ast::InlineExpression::FunctionReference { arguments, .. } => {
                collect_call_args_vars(arguments, vars);
            }
            ast::InlineExpression::TermReference {
                arguments: Some(arguments),
                ..
            } => {
                collect_call_args_vars(arguments, vars);
            }
            _ => {}
        }
    }

    fn collect_call_args_vars<'a>(args: &ast::CallArguments<&'a str>, vars: &mut BTreeSet<String>) {
        for pos in &args.positional {
            collect_inline_vars(pos, vars);
        }
        for named in &args.named {
            collect_inline_vars(&named.value, vars);
        }
    }

    fn collect_expr_vars<'a>(expr: &ast::Expression<&'a str>, vars: &mut BTreeSet<String>) {
        match expr {
            ast::Expression::Inline(inline) => collect_inline_vars(inline, vars),
            ast::Expression::Select { selector, variants } => {
                collect_inline_vars(selector, vars);
                for variant in variants {
                    collect_pattern_vars(&variant.value, vars);
                }
            }
        }
    }

    fn collect_pattern_vars<'a>(pattern: &ast::Pattern<&'a str>, vars: &mut BTreeSet<String>) {
        for elem in &pattern.elements {
            if let ast::PatternElement::Placeable { expression } = elem {
                collect_expr_vars(expression, vars);
            }
        }
    }

    let (resource, errors): (ast::Resource<&str>, Vec<String>) =
        match fluent_syntax::parser::parse(ftl_source) {
            Ok(res) => (res, Vec::new()),
            Err((partial, errs)) => (
                partial,
                errs.into_iter().map(|e| format!("{e:?}")).collect(),
            ),
        };

    let mut messages = Map::new();
    let mut terms = BTreeSet::new();
    let mut seen_msg_ids = BTreeSet::new();
    let mut seen_term_ids = BTreeSet::new();
    let mut duplicate_ids = BTreeSet::new();

    for entry in &resource.body {
        match entry {
            ast::Entry::Message(msg) => {
                let id = msg.id.name.to_string();
                if !seen_msg_ids.insert(id.clone()) {
                    duplicate_ids.insert(id.clone());
                }
                let mut vars = BTreeSet::new();
                if let Some(val_pat) = &msg.value {
                    collect_pattern_vars(val_pat, &mut vars);
                }
                let mut attrs = BTreeSet::new();
                for attr in &msg.attributes {
                    attrs.insert(attr.id.name.to_string());
                    collect_pattern_vars(&attr.value, &mut vars);
                }
                messages.insert(
                    id,
                    json!({
                        "hasValue": msg.value.is_some(),
                        "attributes": attrs.into_iter().collect::<Vec<String>>(),
                        "variables": vars.into_iter().collect::<Vec<String>>(),
                    }),
                );
            }
            ast::Entry::Term(term) => {
                let tid = term.id.name.to_string();
                if !seen_term_ids.insert(tid.clone()) {
                    duplicate_ids.insert(format!("-{tid}"));
                }
                terms.insert(tid);
            }
            _ => {}
        }
    }

    json!({
        "ok": errors.is_empty(),
        "errors": errors,
        "messages": Value::Object(messages),
        "terms": terms.into_iter().collect::<Vec<String>>(),
        "duplicateIds": duplicate_ids.into_iter().collect::<Vec<String>>(),
    })
}

impl Default for DefaultLocalizationService {
    fn default() -> Self {
        Self::new("zh-CN")
    }
}

impl LocalizationService for DefaultLocalizationService {
    fn provider_id(&self) -> &str {
        "localization.default"
    }

    fn active_locale(&self) -> String {
        self.state.read().active_locale.clone()
    }

    fn set_locale(&self, locale: &str) -> Result<(), String> {
        let norm = validate_locale_tag(locale)?;
        let mut st = self.state.write();
        if st.active_locale != norm {
            st.active_locale = norm;
            self.version.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    fn pseudo_localize(&self) -> bool {
        self.state.read().pseudo_localize
    }

    fn set_pseudo_localize(&self, enabled: bool) {
        let mut st = self.state.write();
        if st.pseudo_localize != enabled {
            st.pseudo_localize = enabled;
            self.version.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn locale_version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    fn is_rtl(&self) -> bool {
        is_rtl_locale(&self.state.read().active_locale)
    }

    fn fallback_chain(&self) -> Vec<String> {
        let st = self.state.read();
        Self::resolve_chain_locked(&st)
    }

    fn font_fallback_priority(&self) -> Vec<String> {
        default_font_fallback_priority(&self.state.read().active_locale)
    }

    fn get(
        &self,
        key: &str,
        args: &BTreeMap<String, LocArg>,
        attr: Option<&str>,
    ) -> Option<String> {
        let k = key.trim();
        if k.is_empty() {
            return None;
        }
        let st = self.state.read();
        let chain = Self::resolve_chain_locked(&st);
        let pseudo = st.pseudo_localize;

        for loc in &chain {
            let loc_low = loc.to_ascii_lowercase();
            if let Some(cat) = st.catalogs.get(&loc_low)
                && let Some(rendered) = cat.format(k, args, attr)
            {
                return Some(if pseudo {
                    pseudo_localize_string(&rendered)
                } else {
                    rendered
                });
            }
        }
        None
    }

    fn get_for_locale(
        &self,
        locale: &str,
        key: &str,
        args: &BTreeMap<String, LocArg>,
        attr: Option<&str>,
    ) -> Option<String> {
        DefaultLocalizationService::get_for_locale(self, locale, key, args, attr)
    }

    fn has_key(&self, key: &str) -> bool {
        let k = key.trim();
        let st = self.state.read();
        let chain = Self::resolve_chain_locked(&st);
        for loc in &chain {
            if let Some(cat) = st.catalogs.get(&loc.to_ascii_lowercase()) {
                if cat.has_message(k) {
                    return true;
                }
            }
        }
        false
    }

    fn has_key_exact(&self, locale: &str, key: &str) -> bool {
        DefaultLocalizationService::has_key_exact(self, locale, key)
    }

    fn load_ftl(&self, locale: &str, ftl_source: &str) -> Result<usize, String> {
        let canonical_loc = validate_locale_tag(locale)?;
        let norm_low = canonical_loc.to_ascii_lowercase();
        let mut st = self.state.write();
        let entry = st
            .catalogs
            .entry(norm_low)
            .or_insert_with(|| FluentLocaleCatalog::new(&canonical_loc));
        let count = entry.add_ftl_source(ftl_source)?;
        self.version.fetch_add(1, Ordering::Relaxed);
        Ok(count)
    }

    fn register_asset_override(&self, logical_key: &str, locale: &str, asset_key: &str) {
        let mut st = self.state.write();
        st.assets.register_override(logical_key, locale, asset_key);
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    fn load_asset_overrides_json(&self, json_str: &str) -> Result<usize, String> {
        let mut st = self.state.write();
        let n = st.assets.load_overrides_json(json_str)?;
        self.version.fetch_add(1, Ordering::Relaxed);
        Ok(n)
    }

    fn register_known_asset_key(&self, asset_key: &str) {
        let mut st = self.state.write();
        st.assets.register_known_asset_key(asset_key);
    }

    fn resolve_asset(&self, logical_key: &str) -> String {
        let st = self.state.read();
        let chain = Self::resolve_chain_locked(&st);
        st.assets.resolve(logical_key, &chain)
    }

    fn snapshot_json(&self) -> Value {
        let st = self.state.read();
        let chain = Self::resolve_chain_locked(&st);
        let locales: Vec<String> = st.catalogs.keys().cloned().collect();
        let total_keys: usize = st.catalogs.values().map(|c| c.entry_count()).sum();
        json!({
            "providerId": self.provider_id(),
            "activeLocale": st.active_locale,
            "isRtl": is_rtl_locale(&st.active_locale),
            "pseudoLocalize": st.pseudo_localize,
            "localeVersion": self.version.load(Ordering::Relaxed),
            "fallbackChain": chain,
            "fontFallbackPriority": default_font_fallback_priority(&st.active_locale),
            "loadedLocales": locales,
            "totalCatalogEntries": total_keys,
            "assetOverrideKeys": st.assets.overrides.len(),
            "knownAssetKeys": st.assets.known_assets.len(),
        })
    }
}
