//! Filament colors: the swatches of the spool form, their names, and the matching between the
//! color a print reports and the colors of the spools in the library.

/// Common filament colors. The names are English keys: the UI translates them.
pub const SWATCHES: [(&str, &str); 15] = [
    ("Black", "000000"),
    ("White", "FFFFFF"),
    ("Grey", "8E8E8E"),
    ("Red", "C12E1F"),
    ("Orange", "FF6A13"),
    ("Yellow", "F4D109"),
    ("Green", "00AE42"),
    ("Blue", "0A2989"),
    ("Light blue", "2FA5D0"),
    ("Purple", "5E43B7"),
    ("Pink", "F55A74"),
    ("Brown", "7C4B32"),
    ("Beige", "F7E6CE"),
    ("Gold", "BE9257"),
    ("Silver", "A6A9AA"),
];

/// The colors the AMS / external spool color picker offers (the slicer, the phone app and the
/// printer screen share it). A print whose filament was set from here reports one of these codes
/// instead of the spool's real color, e.g. #F72323 for any red.
pub const AMS_PRESETS: [&str; 24] = [
    "#FFFFFF", "#FFF144", "#DCF478", "#0ACC38", "#057748", "#0D6284", "#0EE2A0", "#76D9F4", "#46A8F9", "#2850E0", "#443089", "#A03CF7",
    "#F330F9", "#D4B1DD", "#F95D73", "#F72323", "#7C4B00", "#F98C36", "#FCECD6", "#D3C5A3", "#AF7933", "#898989", "#BCBCBC", "#161616",
];

/// Thresholds of `best_match`, in CIEDE2000 units.
pub const SAME_SHADE: f64 = 8.0;
pub const SAME_COLOR: f64 = 30.0;
pub const CLEAR_MARGIN: f64 = 10.0;
pub const SAME_PRESET: f64 = 40.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// "#RRGGBB" or "RRGGBB" (exactly six hex digits).
pub fn rgb(hex: &str) -> Option<Rgb> {
    let cleaned = hex.strip_prefix('#').unwrap_or(hex);
    if cleaned.len() != 6 || !cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(cleaned, 16).ok()?;
    Some(Rgb { r: ((value >> 16) & 0xFF) as u8, g: ((value >> 8) & 0xFF) as u8, b: (value & 0xFF) as u8 })
}

/// true for "#RRGGBB".
pub fn is_hex_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && rgb(text).is_some()
}

/// Colors written as "#RRGGBB" or "#RRGGBBAA" (slicer, cloud) normalized to "#RRGGBB" upper case.
/// Anything else is returned as it is.
pub fn normalized(raw: &str) -> String {
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    if hex.len() < 6 || !hex.chars().take(6).all(|c| c.is_ascii_hexdigit()) {
        return raw.to_string();
    }
    format!("#{}", hex[..6].to_uppercase())
}

#[derive(Clone, Copy, Debug)]
struct Lab {
    l: f64,
    a: f64,
    b: f64,
}

/// CIELAB (D65) of an sRGB color: distances here follow what the eye sees, unlike raw RGB.
fn lab(c: Rgb) -> Lab {
    fn linear(v: u8) -> f64 {
        let s = v as f64 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    let (r, g, b) = (linear(c.r), linear(c.g), linear(c.b));
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
    fn f(t: f64) -> f64 {
        if t > 0.008856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    }
    Lab { l: 116.0 * f(y) - 16.0, a: 500.0 * (f(x) - f(y)), b: 200.0 * (f(y) - f(z)) }
}

/// true when the color has a clearly visible hue (perceived chroma ≥ 15).
fn has_hue(c: Rgb) -> bool {
    let l = lab(c);
    l.a.hypot(l.b) >= 15.0
}

/// Perceived difference between two hex colors (CIEDE2000: about 1 is barely visible, 10 is
/// another shade of the same color, 30+ another color). None if either is not a hex color.
pub fn difference(first: &str, second: &str) -> Option<f64> {
    Some(ciede2000(lab(rgb(first)?), lab(rgb(second)?)))
}

/// CIEDE2000 color difference (Sharma, Wu & Dalal 2005), with kL = kC = kH = 1.
fn ciede2000(p: Lab, q: Lab) -> f64 {
    let rad = std::f64::consts::PI / 180.0;
    let c1 = p.a.hypot(p.b);
    let c2 = q.a.hypot(q.b);
    let c_mean7 = ((c1 + c2) / 2.0).powi(7);
    let g = 0.5 * (1.0 - (c_mean7 / (c_mean7 + 25f64.powi(7))).sqrt());
    let a1 = (1.0 + g) * p.a;
    let a2 = (1.0 + g) * q.a;
    let cp1 = a1.hypot(p.b);
    let cp2 = a2.hypot(q.b);
    let hue = |b: f64, a: f64| -> f64 {
        if a == 0.0 && b == 0.0 {
            return 0.0;
        }
        let h = b.atan2(a) / rad;
        if h < 0.0 {
            h + 360.0
        } else {
            h
        }
    };
    let h1 = hue(p.b, a1);
    let h2 = hue(q.b, a2);
    let d_l = q.l - p.l;
    let d_c = cp2 - cp1;
    let mut dh = 0.0;
    if cp1 * cp2 != 0.0 {
        dh = h2 - h1;
        if dh > 180.0 {
            dh -= 360.0;
        } else if dh < -180.0 {
            dh += 360.0;
        }
    }
    let d_h = 2.0 * (cp1 * cp2).sqrt() * (dh / 2.0 * rad).sin();
    let l_mean = (p.l + q.l) / 2.0;
    let cp_mean = (cp1 + cp2) / 2.0;
    let mut h_mean = h1 + h2;
    if cp1 * cp2 != 0.0 {
        if (h1 - h2).abs() > 180.0 {
            h_mean += if h1 + h2 < 360.0 { 360.0 } else { -360.0 };
        }
        h_mean /= 2.0;
    }
    let t = 1.0 - 0.17 * ((h_mean - 30.0) * rad).cos() + 0.24 * (2.0 * h_mean * rad).cos() + 0.32 * ((3.0 * h_mean + 6.0) * rad).cos()
        - 0.20 * ((4.0 * h_mean - 63.0) * rad).cos();
    let d_theta = 30.0 * (-((h_mean - 275.0) / 25.0).powi(2)).exp();
    let cp_mean7 = cp_mean.powi(7);
    let r_c = 2.0 * (cp_mean7 / (cp_mean7 + 25f64.powi(7))).sqrt();
    let s_l = 1.0 + 0.015 * (l_mean - 50.0).powi(2) / (20.0 + (l_mean - 50.0).powi(2)).sqrt();
    let s_c = 1.0 + 0.045 * cp_mean;
    let s_h = 1.0 + 0.015 * cp_mean * t;
    let r_t = -(2.0 * d_theta * rad).sin() * r_c;
    let (l, c, h) = (d_l / s_l, d_c / s_c, d_h / s_h);
    (l * l + c * c + h * h + r_t * c * h).sqrt()
}

/// The AMS preset a color would be set as: the closest one.
pub fn nearest_preset(color: &str) -> Option<&'static str> {
    let mut best: Option<(&'static str, f64)> = None;
    for preset in AMS_PRESETS {
        let d = difference(color, preset).unwrap_or(f64::INFINITY);
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((preset, d));
        }
    }
    best.map(|(p, _)| p)
}

/// Which of `candidates` (spool colors of the right material) a print's reported color most
/// likely is, or None if none convincingly. Returned upper case.
/// - a candidate within a small shade of the reported color wins outright;
/// - otherwise the closest candidate wins if it is clearly closer than every other candidate
///   and still the same color;
/// - an AMS preset also stands for every color it is the closest preset of, so a candidate that
///   would be set as exactly that preset wins when it is the only one.
pub fn best_match(reported: &str, candidates: &[String]) -> Option<String> {
    let mut unique: Vec<String> = candidates.iter().map(|c| c.to_uppercase()).collect();
    unique.sort();
    unique.dedup();
    let mut ranked: Vec<(String, f64)> = unique.into_iter().filter_map(|c| difference(reported, &c).map(|d| (c, d))).collect();
    ranked.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
    let best = ranked.first()?.clone();
    if best.1 <= SAME_SHADE {
        return Some(best.0);
    }
    let runner_up = ranked.get(1).map(|r| r.1).unwrap_or(f64::INFINITY);
    if best.1 <= SAME_COLOR && runner_up - best.1 >= CLEAR_MARGIN {
        return Some(best.0);
    }
    if let Some(preset) = nearest_preset(reported) {
        let sharing: Vec<&(String, f64)> = ranked.iter().filter(|(c, d)| *d <= SAME_PRESET && nearest_preset(c) == Some(preset)).collect();
        if sharing.len() == 1 {
            return Some(sharing[0].0.clone());
        }
    }
    None
}

/// English name of the closest swatch, e.g. "#01AF40" → "Green". Colors with a hue are only
/// compared with the colored swatches, mostly by hue angle, so dark shades keep their hue's name;
/// near-neutral colors are compared with the neutral ones. None for anything that is not hex.
pub fn swatch_name(color: &str) -> Option<&'static str> {
    let target = rgb(color)?;
    let target_has_hue = has_hue(target);
    let t = lab(target);
    let mut best: Option<(&'static str, f64)> = None;
    for (name, hex) in SWATCHES {
        let c = rgb(hex)?;
        if has_hue(c) != target_has_hue {
            continue;
        }
        let s = lab(c);
        let distance = if target_has_hue {
            let mut hue_delta = (s.b.atan2(s.a) - t.b.atan2(t.a)).abs() * 180.0 / std::f64::consts::PI;
            if hue_delta > 180.0 {
                hue_delta = 360.0 - hue_delta;
            }
            let chroma_delta = s.a.hypot(s.b) - t.a.hypot(t.b);
            hue_delta * hue_delta + (0.5 * (s.l - t.l)).powi(2) + (0.3 * chroma_delta).powi(2)
        } else {
            (s.l - t.l).powi(2) + (s.a - t.a).powi(2) + (s.b - t.b).powi(2)
        };
        if best.is_none_or(|(_, bd)| distance < bd) {
            best = Some((name, distance));
        }
    }
    best.map(|(n, _)| n)
}

/// Number typed by hand, whatever the convention: "12,5", "12.5", "1.234,56", "1,234.56", "€ 20".
/// None if it is not a number. With a single kind of separator it is always the decimal one.
pub fn parse_decimal(text: &str) -> Option<f64> {
    let mut cleaned: String = text.chars().filter(|c| !c.is_whitespace() && *c != '€').collect();
    if cleaned.is_empty() {
        return None;
    }
    match (cleaned.rfind(','), cleaned.rfind('.')) {
        (Some(comma), Some(dot)) => {
            cleaned = if comma > dot { cleaned.replace('.', "").replace(',', ".") } else { cleaned.replace(',', "") };
        }
        _ => cleaned = cleaned.replace(',', "."),
    }
    let value: f64 = cleaned.parse().ok()?;
    value.is_finite().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_in_any_convention() {
        assert_eq!(parse_decimal("12,5"), Some(12.5));
        assert_eq!(parse_decimal("12.5"), Some(12.5));
        assert_eq!(parse_decimal("1.234,56"), Some(1234.56));
        assert_eq!(parse_decimal("1,234.56"), Some(1234.56));
        assert_eq!(parse_decimal("€ 20"), Some(20.0));
        assert_eq!(parse_decimal("abc"), None);
        assert_eq!(parse_decimal(""), None);
    }

    #[test]
    fn swatch_names_follow_hue() {
        assert_eq!(swatch_name("#01AF40"), Some("Green"));
        assert_eq!(swatch_name("#0F4A2E"), Some("Green"));
        assert_eq!(swatch_name("#000000"), Some("Black"));
        assert_eq!(swatch_name("#FFFFFF"), Some("White"));
        assert_eq!(swatch_name("#F72323"), Some("Red"));
        assert_eq!(swatch_name("Sconosciuto"), None);
    }

    #[test]
    fn matching_handles_presets() {
        // A red spool reported as the AMS red preset.
        let spools = vec!["#C12E1F".to_string(), "#0A2989".to_string()];
        assert_eq!(best_match("#F72323", &spools), Some("#C12E1F".into()));
        // Exact color wins.
        assert_eq!(best_match("#0a2989", &spools), Some("#0A2989".into()));
        // Nothing similar.
        assert_eq!(best_match("#FFF144", &["#0A2989".to_string()]), None);
    }

    #[test]
    fn colors_normalize() {
        assert_eq!(normalized("#00ae42ff"), "#00AE42");
        assert_eq!(normalized("000000FF"), "#000000");
        assert_eq!(normalized("Sconosciuto"), "Sconosciuto");
    }
}
