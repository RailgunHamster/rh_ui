//! Official Mozilla Project Fluent (`.ftl`) Engine Integration (`fluent-bundle` + `unic-langid` + `intl-memoizer`).
//!
//! Supports the complete Project Fluent 1.0 specification on both Native and `wasm32-unknown-unknown`:
//! - `-term` definitions, parameterized `-term(case: "...")` references, and `-term.attr` attributes
//! - Message references (`{ msg-id }`, `{ msg-id.attr }`) and parameterized `.attribute` variants (`.compact`, `.short`, `.tooltip`, etc.)
//! - Full CLDR 6-form cardinal & ordinal plural categories (`zero`, `one`, `two`, `few`, `many`, `other`,
//!   including Arabic `ar`, Russian `ru`, Polish `pl`, Welsh `cy`, English `en`, CJK `zh`/`ja`/`ko`)
//! - Built-in `NUMBER(...)` and `DATETIME(...)` formatting & selector functions.

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::types::{
    FluentNumber, FluentNumberCurrencyDisplayStyle, FluentNumberOptions, FluentNumberStyle,
    FluentNumberType,
};
use fluent_bundle::{FluentArgs, FluentError, FluentResource, FluentValue};
use fluent_syntax::ast;
use intl_memoizer::concurrent::IntlLangMemoizer;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use unic_langid::LanguageIdentifier;

/// Runtime argument passed into `.ftl` message evaluation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocArg {
    Int(i64),
    Float(f64),
    Text(String),
}

impl LocArg {
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(v) => Some(*v),
            Self::Float(f) => Some(f.round() as i64),
            Self::Text(s) => s.trim().parse::<i64>().ok(),
        }
    }

    pub fn to_display_string(&self) -> String {
        match self {
            Self::Int(v) => v.to_string(),
            Self::Float(f) => {
                if (f.fract()).abs() < 1e-5 {
                    format!("{}", f.round() as i64)
                } else {
                    format!("{f:.2}")
                }
            }
            Self::Text(s) => s.clone(),
        }
    }

    pub(crate) fn to_fluent_value(&self) -> FluentValue<'_> {
        match self {
            Self::Int(v) => FluentValue::from(*v),
            Self::Float(f) => FluentValue::from(*f),
            Self::Text(s) => FluentValue::from(s.as_str()),
        }
    }
}

impl From<&str> for LocArg {
    fn from(s: &str) -> Self {
        if let Ok(i) = s.trim().parse::<i64>() {
            Self::Int(i)
        } else {
            Self::Text(s.to_string())
        }
    }
}

impl From<String> for LocArg {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}

impl From<i64> for LocArg {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}

impl From<i32> for LocArg {
    fn from(v: i32) -> Self {
        Self::Int(v as i64)
    }
}

impl From<usize> for LocArg {
    fn from(v: usize) -> Self {
        Self::Int(v as i64)
    }
}

impl From<f32> for LocArg {
    fn from(v: f32) -> Self {
        Self::Float(v as f64)
    }
}

impl From<f64> for LocArg {
    fn from(v: f64) -> Self {
        Self::Float(v)
    }
}

/// Extracted summary of a parsed Fluent message entry for inspection APIs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FtlMessage {
    pub value: Option<String>,
    pub attributes: BTreeMap<String, String>,
}

/// Thread-safe (`Send + Sync`) official Mozilla `FluentBundle` wrapper for a single locale.
pub struct FluentLocaleCatalog {
    locale_tag: String,
    bundle: FluentBundle<Arc<FluentResource>>,
    entry_count: usize,
}

impl FluentLocaleCatalog {
    pub fn new(locale: &str) -> Self {
        let lang_id = parse_langid_or_default(locale);
        let mut bundle: FluentBundle<Arc<FluentResource>> =
            FluentBundle::new_concurrent(vec![lang_id]);
        // Disable invisible FSI/PDI bidi isolation marks (`\u{2068}`/`\u{2069}`) so rendered UI strings
        // remain clean UTF-8 text (`rh_text` handles HarfBuzz/BiDi shaping directly).
        bundle.set_use_isolating(false);
        bundle.set_formatter(Some(custom_fluent_formatter));
        register_builtin_functions(&mut bundle, locale);

        Self {
            locale_tag: locale.to_string(),
            bundle,
            entry_count: 0,
        }
    }

    pub fn locale_tag(&self) -> &str {
        &self.locale_tag
    }

    pub fn entry_count(&self) -> usize {
        self.entry_count
    }

    /// Parses `ftl_source` with official `fluent-syntax` AST parser and merges all messages and `-term`s
    /// into this locale's `FluentBundle` (overriding colliding IDs cleanly).
    pub fn add_ftl_source(&mut self, ftl_source: &str) -> Result<usize, String> {
        let res = match FluentResource::try_new(ftl_source.to_string()) {
            Ok(r) => r,
            Err((_partial, errs)) => {
                let summary: Vec<String> = errs.iter().map(|e| format!("{e:?}")).collect();
                return Err(format!(
                    "Fluent syntax error in '{}' catalog: {}",
                    self.locale_tag,
                    summary.join("; ")
                ));
            }
        };

        let mut added = 0usize;
        for entry in res.entries() {
            if matches!(entry, ast::Entry::Message(_) | ast::Entry::Term(_)) {
                added += 1;
            }
        }
        let had_before = self.bundle_message_count_approx(added);
        self.bundle.add_resource_overriding(Arc::new(res));
        self.entry_count = had_before;
        Ok(added)
    }

    fn bundle_message_count_approx(&self, newly_added: usize) -> usize {
        self.entry_count.saturating_add(newly_added)
    }

    pub fn has_message(&self, key: &str) -> bool {
        self.bundle.has_message(key)
    }

    pub fn format(
        &self,
        key: &str,
        args: &BTreeMap<String, LocArg>,
        attr: Option<&str>,
    ) -> Option<String> {
        let msg = self.bundle.get_message(key)?;
        let pattern = match attr {
            Some(attr_name) => msg.get_attribute(attr_name)?.value(),
            None => msg.value()?,
        };

        let mut f_args = FluentArgs::with_capacity(args.len());
        for (k, v) in args {
            f_args.set(k.as_str(), v.to_fluent_value());
        }

        let mut errors: Vec<FluentError> = Vec::new();
        let rendered = if args.is_empty() {
            self.bundle.format_pattern(pattern, None, &mut errors)
        } else {
            self.bundle
                .format_pattern(pattern, Some(&f_args), &mut errors)
        };
        Some(rendered.into_owned())
    }
}

pub fn parse_langid_or_default(locale: &str) -> LanguageIdentifier {
    let cleaned = locale.trim().replace('_', "-");
    cleaned
        .parse::<LanguageIdentifier>()
        .or_else(|_| {
            cleaned
                .split('-')
                .next()
                .unwrap_or("en")
                .parse::<LanguageIdentifier>()
        })
        .unwrap_or_else(|_| "en-US".parse::<LanguageIdentifier>().expect("valid en-US"))
}

fn custom_fluent_formatter(val: &FluentValue<'_>, _intls: &IntlLangMemoizer) -> Option<String> {
    let FluentValue::Number(num) = val else {
        return None;
    };
    // Plain `{$count}` variables carry `FluentNumberOptions::default()` (where `minimum_integer_digits` is `None`
    // and `style` is `Decimal`). Format bare variables without thousands separators so `{$year}` / `{$port}` /
    // `{$count}` render cleanly, while `NUMBER(...)` invocations set explicit formatting options.
    if num.options == FluentNumberOptions::default() {
        return Some(num.as_string().into_owned());
    }
    Some(format_fluent_number(num))
}

fn format_fluent_number(num: &FluentNumber) -> String {
    let opts = &num.options;
    let raw_val = match opts.style {
        FluentNumberStyle::Percent => num.value * 100.0,
        _ => num.value,
    };

    if !raw_val.is_finite() {
        return raw_val.to_string();
    }

    let is_neg = raw_val.is_sign_negative() && raw_val != 0.0;
    let abs_val = raw_val.abs();

    let min_fd = opts.minimum_fraction_digits.unwrap_or(match opts.style {
        FluentNumberStyle::Currency => 2,
        _ => 0,
    });
    let max_fd = opts
        .maximum_fraction_digits
        .unwrap_or_else(|| match opts.style {
            FluentNumberStyle::Currency => 2.max(min_fd),
            FluentNumberStyle::Percent => {
                min_fd.max(if (abs_val.fract()).abs() < 1e-9 { 0 } else { 2 })
            }
            FluentNumberStyle::Decimal => {
                if (abs_val.fract()).abs() < 1e-9 {
                    min_fd
                } else {
                    min_fd.max(6)
                }
            }
        })
        .max(min_fd);

    let formatted_fixed = format!("{abs_val:.prec$}", prec = max_fd);
    let (int_raw, frac_raw) = match formatted_fixed.split_once('.') {
        Some((i, f)) => (i, f),
        None => (formatted_fixed.as_str(), ""),
    };

    // Trim trailing zeros down to `min_fd` when `maximum_fraction_digits` wasn't forcing trailing zeros
    let mut frac_trimmed = frac_raw.to_string();
    while frac_trimmed.len() > min_fd && frac_trimmed.ends_with('0') {
        frac_trimmed.pop();
    }

    let min_int = opts.minimum_integer_digits.unwrap_or(1).max(1);
    let padded_int = if int_raw.len() < min_int {
        format!("{}{int_raw}", "0".repeat(min_int - int_raw.len()))
    } else {
        int_raw.to_string()
    };

    let grouped_int = if opts.use_grouping {
        insert_thousands_commas(&padded_int)
    } else {
        padded_int
    };

    let core = if frac_trimmed.is_empty() {
        grouped_int
    } else {
        format!("{grouped_int}.{frac_trimmed}")
    };

    let sign = if is_neg { "-" } else { "" };
    match opts.style {
        FluentNumberStyle::Decimal => format!("{sign}{core}"),
        FluentNumberStyle::Percent => format!("{sign}{core}%"),
        FluentNumberStyle::Currency => {
            let code = opts
                .currency
                .as_deref()
                .unwrap_or("USD")
                .to_ascii_uppercase();
            match opts.currency_display {
                FluentNumberCurrencyDisplayStyle::Code | FluentNumberCurrencyDisplayStyle::Name => {
                    format!("{sign}{code} {core}")
                }
                FluentNumberCurrencyDisplayStyle::Symbol => {
                    let sym = match code.as_str() {
                        "USD" => "$",
                        "EUR" => "€",
                        "GBP" => "£",
                        "JPY" | "CNY" | "RMB" => "¥",
                        "KRW" => "₩",
                        "RUB" => "₽",
                        _ => "",
                    };
                    if sym.is_empty() {
                        format!("{sign}{code} {core}")
                    } else {
                        format!("{sign}{sym}{core}")
                    }
                }
            }
        }
    }
}

fn insert_thousands_commas(digits: &str) -> String {
    let bytes = digits.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return digits.to_string();
    }
    let mut out = String::with_capacity(len + len / 3);
    for (idx, &b) in bytes.iter().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn register_builtin_functions(bundle: &mut FluentBundle<Arc<FluentResource>>, locale: &str) {
    let _ = bundle.add_function("NUMBER", builtin_number_fn);

    let loc_owned = locale.to_ascii_lowercase();
    let _ = bundle.add_function("DATETIME", move |positional, named| {
        builtin_datetime_fn(&loc_owned, positional, named)
    });
}

fn builtin_number_fn<'a>(
    positional: &[FluentValue<'a>],
    named: &FluentArgs<'_>,
) -> FluentValue<'a> {
    let Some(first) = positional.first() else {
        return FluentValue::Error;
    };

    let mut num = match first {
        FluentValue::Number(n) => n.clone(),
        FluentValue::String(s) => match s.trim().parse::<f64>() {
            Ok(v) => {
                let mut opts = FluentNumberOptions::default();
                opts.use_grouping = false;
                FluentNumber::new(v, opts)
            }
            Err(_) => return FluentValue::Error,
        },
        _ => return FluentValue::Error,
    };

    // Merge standard FluentNumberOptions (`type`, `style`, `currency`, `currencyDisplay`,
    // `minimumIntegerDigits`, `minimumFractionDigits`, `maximumFractionDigits`, etc.)
    num.options.merge(named);

    // Mark that this number went through `NUMBER(...)` (`minimum_integer_digits >= 1`), and default
    // `use_grouping` to `false` unless `useGrouping` was explicitly enabled or `style == Currency`.
    let mut explicit_grouping: Option<bool> = None;
    if let Some(ug) = named.get("useGrouping") {
        match ug {
            FluentValue::String(s) => {
                let low = s.trim().to_ascii_lowercase();
                explicit_grouping = Some(low == "true" || low == "1" || low == "yes");
            }
            FluentValue::Number(n) => {
                explicit_grouping = Some(n.value != 0.0);
            }
            _ => {}
        }
    }
    num.options.use_grouping = explicit_grouping
        .unwrap_or_else(|| matches!(num.options.style, FluentNumberStyle::Currency));
    if num.options.minimum_integer_digits.is_none() {
        num.options.minimum_integer_digits = Some(1);
    }
    if let Some(FluentValue::String(t)) = named.get("type") {
        num.options.r#type = FluentNumberType::from(t.as_ref());
    }

    FluentValue::Number(num)
}

fn builtin_datetime_fn<'a>(
    locale_lower: &str,
    positional: &[FluentValue<'a>],
    named: &FluentArgs<'_>,
) -> FluentValue<'a> {
    let Some(first) = positional.first() else {
        return FluentValue::Error;
    };

    let (year, month, day, hour, minute, second) = match first {
        FluentValue::Number(n) => {
            let raw = n.value;
            if !raw.is_finite() {
                return FluentValue::Error;
            }
            // Auto-detect milliseconds vs seconds epoch (timestamps >= 1e11 are ms)
            let secs = if raw.abs() >= 100_000_000_000.0 {
                (raw / 1000.0).floor() as i64
            } else {
                raw.floor() as i64
            };
            civil_from_unix_secs(secs)
        }
        FluentValue::String(s) => match parse_iso8601_utc(s.trim()) {
            Some(dt) => dt,
            None => return FluentValue::String(Cow::Owned(s.to_string())),
        },
        _ => return FluentValue::Error,
    };

    fn get_named_str<'n>(named: &'n FluentArgs<'_>, k: &'n str) -> Option<&'n str> {
        match named.get(k) {
            Some(FluentValue::String(s)) => Some(s.as_ref()),
            _ => None,
        }
    }

    let date_style = get_named_str(named, "dateStyle");
    let time_style = get_named_str(named, "timeStyle");
    let year_opt = get_named_str(named, "year");
    let month_opt = get_named_str(named, "month");
    let day_opt = get_named_str(named, "day");
    let hour_opt = get_named_str(named, "hour");
    let min_opt = get_named_str(named, "minute");
    let sec_opt = get_named_str(named, "second");
    let hour12 = match named.get("hour12") {
        Some(FluentValue::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        Some(FluentValue::Number(n)) => n.value != 0.0,
        _ => false,
    };

    let has_component_opts = year_opt.is_some()
        || month_opt.is_some()
        || day_opt.is_some()
        || hour_opt.is_some()
        || min_opt.is_some()
        || sec_opt.is_some();

    let show_date = date_style.is_some()
        || year_opt.is_some()
        || month_opt.is_some()
        || day_opt.is_some()
        || (!has_component_opts && time_style.is_none());
    let show_time =
        time_style.is_some() || hour_opt.is_some() || min_opt.is_some() || sec_opt.is_some();

    let date_part = if show_date {
        let style =
            date_style.unwrap_or(if month_opt == Some("short") || month_opt == Some("long") {
                "medium"
            } else {
                "short"
            });
        let y_str = if year_opt == Some("2-digit") {
            format!("{:02}", year.rem_euclid(100))
        } else {
            format!("{year:04}")
        };
        if locale_lower.starts_with("zh") || locale_lower.starts_with("ja") {
            if style == "long" || style == "full" || style == "medium" {
                format!("{y_str}年{month}月{day}日")
            } else {
                format!("{y_str}-{month:02}-{day:02}")
            }
        } else if style == "long" || style == "full" || month_opt == Some("long") {
            format!("{} {day}, {y_str}", english_month_long(month))
        } else if style == "medium" || month_opt == Some("short") {
            format!("{} {day}, {y_str}", english_month_short(month))
        } else {
            format!("{y_str}-{month:02}-{day:02}")
        }
    } else {
        String::new()
    };

    let time_part = if show_time {
        let include_sec =
            matches!(time_style, Some("medium" | "long" | "full")) || sec_opt.is_some();
        if hour12 {
            let suffix = if hour >= 12 { "PM" } else { "AM" };
            let h12 = match hour % 12 {
                0 => 12,
                h => h,
            };
            if include_sec {
                format!("{h12:02}:{minute:02}:{second:02} {suffix}")
            } else {
                format!("{h12:02}:{minute:02} {suffix}")
            }
        } else if include_sec {
            format!("{hour:02}:{minute:02}:{second:02}")
        } else {
            format!("{hour:02}:{minute:02}")
        }
    } else {
        String::new()
    };

    let formatted = match (!date_part.is_empty(), !time_part.is_empty()) {
        (true, true) => format!("{date_part} {time_part}"),
        (true, false) => date_part,
        (false, true) => time_part,
        (false, false) => format!("{year:04}-{month:02}-{day:02}"),
    };

    FluentValue::String(Cow::Owned(formatted))
}

fn civil_from_unix_secs(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = if month <= 2 { y + 1 } else { y };

    (year, month, day, hour, minute, second)
}

fn parse_iso8601_utc(s: &str) -> Option<(i64, u32, u32, u32, u32, u32)> {
    use time::{Date, Month, UtcOffset, format_description::well_known::Iso8601};

    // DATETIME uses UTC for epochs and unzoned text alike, independent of the host or locale.
    // Retain the existing date-only and unpadded date/time spellings.
    let (date, time) = s
        .split_once(['T', 't', ' '])
        .map_or((s, None), |(d, t)| (d, Some(t)));
    let mut fields = date.split('-');
    let year = fields.next()?.parse().ok()?;
    let month = Month::try_from(fields.next()?.parse::<u8>().ok()?).ok()?;
    let day = fields.next()?.parse().ok()?;
    if fields.next().is_some() {
        return None;
    }
    let date = Date::from_calendar_date(year, month, day).ok()?;
    let (mut hour, mut minute, mut second) = (0, 0, 0);
    let mut offset = UtcOffset::UTC;
    if let Some(time) = time {
        let zone_start = time.find(['+', '-', 'Z', 'z']).unwrap_or(time.len());
        let (clock, zone) = time.split_at(zone_start);
        if !zone.is_empty() && !zone.eq_ignore_ascii_case("Z") {
            offset = UtcOffset::parse(zone, &Iso8601::PARSING).ok()?;
            if offset.whole_seconds().unsigned_abs() >= 86_400 {
                return None;
            }
        }

        let mut fields = clock.split(':');
        hour = fields.next()?.parse().ok()?;
        if let Some(m) = fields.next() {
            minute = m.parse().ok()?;
        }
        if let Some(sec) = fields.next() {
            let whole = if let Some((whole, fraction)) = sec.split_once(['.', ',']) {
                if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                whole
            } else {
                sec
            };
            second = whole.parse().ok()?;
        }
        if fields.next().is_some() {
            return None;
        }
    }
    let instant = date
        .with_hms(hour, minute, second)
        .ok()?
        .assume_offset(offset);
    Some(civil_from_unix_secs(instant.unix_timestamp()))
}

fn english_month_short(m: u32) -> &'static str {
    match m {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "Jan",
    }
}

fn english_month_long(m: u32) -> &'static str {
    match m {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "January",
    }
}

/// Parses a Project Fluent (`.ftl`) catalog string into a map of `message_id -> FtlMessage`
/// using the official `fluent-syntax` AST parser.
pub fn parse_ftl_catalog(src: &str) -> Result<BTreeMap<String, FtlMessage>, String> {
    let res = match FluentResource::try_new(src.to_string()) {
        Ok(r) => r,
        Err((_partial, errs)) => {
            let summary: Vec<String> = errs.iter().map(|e| format!("{e:?}")).collect();
            return Err(format!("Fluent parse error: {}", summary.join("; ")));
        }
    };

    let mut catalog = BTreeMap::new();
    let mut bundle = FluentLocaleCatalog::new("en-US");
    let _ = bundle.add_ftl_source(src);
    let empty_args = BTreeMap::new();

    for entry in res.entries() {
        if let ast::Entry::Message(m) = entry {
            let id = m.id.name.to_string();
            let value = if m.value.is_some() {
                bundle.format(&id, &empty_args, None)
            } else {
                None
            };
            let mut attributes = BTreeMap::new();
            for attr in &m.attributes {
                let aname = attr.id.name.to_string();
                if let Some(rendered) = bundle.format(&id, &empty_args, Some(&aname)) {
                    attributes.insert(aname, rendered);
                }
            }
            catalog.insert(id, FtlMessage { value, attributes });
        }
    }
    Ok(catalog)
}

/// Evaluates an ad-hoc Fluent pattern snippet in `locale` with `args` using `fluent-bundle`.
pub fn format_ftl_pattern(pattern: &str, locale: &str, args: &BTreeMap<String, LocArg>) -> String {
    let indented = pattern.replace('\n', "\n    ");
    let synthetic_ftl = format!("__adhoc_msg = {indented}\n");
    let mut cat = FluentLocaleCatalog::new(locale);
    if cat.add_ftl_source(&synthetic_ftl).is_ok()
        && let Some(out) = cat.format("__adhoc_msg", args, None)
    {
        return out;
    }
    pattern.to_string()
}
