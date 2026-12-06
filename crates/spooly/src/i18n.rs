//! Translations and number/date formatting. The source strings are English; `it.rs` holds the
//! Italian ones. A test checks that every string passed to `tr`/`trf!` (and every message of the
//! core) has an Italian translation.

use chrono::{DateTime, Datelike, Local, Timelike, Utc};
use spooly_core::msg::{fill, Msg};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

mod it;

static ITALIAN: AtomicBool = AtomicBool::new(false);

static IT: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| it::PAIRS.iter().copied().collect());

/// "en", "it", or None for the system language.
pub fn set_language(code: Option<&str>) {
    let code = code.map(str::to_string).or_else(sys_locale::get_locale).unwrap_or_default();
    ITALIAN.store(code.to_lowercase().starts_with("it"), Ordering::Relaxed);
}

pub fn is_italian() -> bool {
    ITALIAN.load(Ordering::Relaxed)
}

pub fn tr(s: &str) -> String {
    if is_italian() {
        if let Some(t) = IT.get(s) {
            return (*t).to_string();
        }
    }
    s.to_string()
}

pub fn trf_args(s: &str, args: &[String]) -> String {
    fill(&tr(s), args)
}

/// `trf!("{} prints", n)`: translated template, placeholders filled in order.
#[macro_export]
macro_rules! trf {
    ($key:literal, $($arg:expr),+ $(,)?) => { $crate::i18n::trf_args($key, &[$(($arg).to_string()),+]) };
}

pub fn tr_msg(m: &Msg) -> String {
    trf_args(m.key, &m.args)
}

/// Display name of a stored filament color: the closest swatch, translated.
pub fn color_name(color: &str) -> String {
    if color == spooly_core::UNKNOWN_FILAMENT {
        return tr("Unknown");
    }
    match spooly_core::color::swatch_name(color) {
        Some(name) => tr(name),
        None => color.to_string(),
    }
}

pub fn material_name(material: &str) -> String {
    if material == spooly_core::UNKNOWN_FILAMENT {
        tr("Unknown")
    } else {
        material.to_string()
    }
}

// MARK: - Numbers

fn group_thousands(int: &str, sep: char) -> String {
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// A number with `decimals` decimals in the current language ("1.234,5" / "1,234.5").
pub fn number(value: f64, decimals: usize) -> String {
    let text = format!("{:.*}", decimals, value.abs());
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let (group, dec) = if is_italian() { ('.', ',') } else { (',', '.') };
    let mut out = String::new();
    if value < 0.0 && text.chars().any(|c| c != '0' && c != '.') {
        out.push('-');
    }
    out.push_str(&group_thousands(int, group));
    if !frac.is_empty() {
        out.push(dec);
        out.push_str(frac);
    }
    out
}

/// Number for an editable field: no grouping, up to 2 decimals, trailing zeros dropped.
pub fn editable(value: f64) -> String {
    let mut s = format!("{:.2}", value);
    while s.contains('.') && (s.ends_with('0') || s.ends_with('.')) {
        s.pop();
    }
    if is_italian() {
        s = s.replace('.', ",");
    }
    s
}

pub fn euros(value: f64) -> String {
    if is_italian() {
        format!("{} €", number(value, 2))
    } else if value < 0.0 {
        format!("-€{}", number(-value, 2))
    } else {
        format!("€{}", number(value, 2))
    }
}

pub fn grams(value: f64) -> String {
    format!("{} g", number(value.round(), 0))
}

pub fn grams_1(value: f64) -> String {
    format!("{} g", number(value, 1))
}

pub fn percent(fraction: f64) -> String {
    format!("{}%", number((fraction * 100.0).round(), 0))
}

// MARK: - Dates

const MONTHS_EN: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTHS_IT: [&str; 12] =
    ["gennaio", "febbraio", "marzo", "aprile", "maggio", "giugno", "luglio", "agosto", "settembre", "ottobre", "novembre", "dicembre"];

fn month(m: u32, short: bool) -> String {
    let name = if is_italian() { MONTHS_IT[(m - 1) as usize] } else { MONTHS_EN[(m - 1) as usize] };
    if short {
        name.chars().take(3).collect()
    } else {
        name.to_string()
    }
}

/// Full month name: "December" / "dicembre".
pub fn month_name(m: u32) -> String {
    month(m, false)
}

/// First letter of a month, for chart axes: "D".
pub fn month_letter(m: u32) -> String {
    month(m, false).chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()
}

/// A day relative to today: "today", "yesterday", "3 days ago", or the date.
pub fn relative_day(date: DateTime<Utc>) -> String {
    let days = (Local::now().date_naive() - local(date).date_naive()).num_days();
    match days {
        0 => tr("today"),
        1 => tr("yesterday"),
        2..=6 => trf!("{} days ago", days),
        _ => date_short(date),
    }
}

pub fn local(date: DateTime<Utc>) -> DateTime<Local> {
    date.with_timezone(&Local)
}

/// "21 Nov 2026" / "21 nov 2026".
pub fn date_short(date: DateTime<Utc>) -> String {
    let d = local(date);
    format!("{} {} {}", d.day(), month(d.month(), true), d.year())
}

/// "21 November 2026" / "21 novembre 2026".
pub fn date_long(date: DateTime<Utc>) -> String {
    let d = local(date);
    format!("{} {} {}", d.day(), month(d.month(), false), d.year())
}

fn time_of_day(d: &DateTime<Local>) -> String {
    format!("{:02}:{:02}", d.hour(), d.minute())
}

/// When a sync happened: "Today, 14:32", "Yesterday, 09:10", "12 Nov, 18:05".
pub fn sync_description(date: DateTime<Utc>) -> String {
    let d = local(date);
    let today = Local::now().date_naive();
    if d.date_naive() == today {
        trf!("Today, {}", time_of_day(&d))
    } else if Some(d.date_naive()) == today.pred_opt() {
        trf!("Yesterday, {}", time_of_day(&d))
    } else {
        format!("{} {}, {}", d.day(), month(d.month(), true), time_of_day(&d))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// String literals passed to the given calls (`tr(`, `trf!(`…), also when the literal
    /// starts on the next line.
    fn literals(source: &str, calls: &[&str]) -> Vec<String> {
        let mut found = vec![];
        for call in calls {
            let mut from = 0;
            while let Some(pos) = source[from..].find(call).map(|p| p + from) {
                from = pos + call.len();
                let before = source[..pos].chars().next_back();
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let rest = source[from..].trim_start();
                let Some(rest) = rest.strip_prefix('"') else { continue };
                let mut s = String::new();
                let mut escaped = false;
                for c in rest.chars() {
                    if escaped {
                        s.push(if c == 'n' { '\n' } else { c });
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        break;
                    } else {
                        s.push(c);
                    }
                }
                found.push(s);
            }
        }
        found
    }

    fn sources(dir: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("it.rs") {
                out.push(std::fs::read_to_string(&p).unwrap());
            }
        }
    }

    #[test]
    fn every_string_has_an_italian_translation() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![];
        sources(&root.join("src"), &mut files);
        let mut keys = vec![];
        for f in &files {
            // Spelled in pieces so this line is not read as a call itself.
            keys.extend(literals(f, &[concat!("tr", "("), concat!("trf!", "("), concat!("tr_key", "(")]));
        }
        let mut core = vec![];
        sources(&root.join("../spooly-core/src"), &mut core);
        for f in &core {
            keys.extend(literals(f, &[concat!("msg!", "(")]));
        }
        for (name, _) in spooly_core::color::SWATCHES {
            keys.push(name.to_string());
        }
        let mut missing: Vec<String> = keys.into_iter().filter(|k| !IT.contains_key(k.as_str())).collect();
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "missing Italian translations:\n{}", missing.join("\n"));
    }

    #[test]
    fn formats_numbers() {
        ITALIAN.store(true, Ordering::Relaxed);
        assert_eq!(euros(1234.5), "1.234,50 €");
        assert_eq!(editable(12.50), "12,5");
        ITALIAN.store(false, Ordering::Relaxed);
        assert_eq!(euros(1234.5), "€1,234.50");
        assert_eq!(grams(911.6), "912 g");
    }
}
