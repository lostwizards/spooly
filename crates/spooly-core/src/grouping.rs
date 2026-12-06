//! Groups the plates and versions of the same model under one name in the money stats:
//! "Bin 2x3 - Plate 2", "Bin 2x3_plate_1" and "Bin 2x3 v2" are all "Bin 2x3".

use fancy_regex::Regex;
use std::sync::OnceLock;

fn suffix_patterns() -> &'static [Regex] {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            // "plate 2", "_plate_1", "- Part 3", "v2", "(ver.3)"
            r"(?i)[\s_\-–:,.(\[]*(?<![a-z0-9])(plate|piatto|part|parte|pezzo|v|ver|version)[\s_\-#.]*\d+[)\]]?$",
            // bare number after a space or underscore: "Bin 2", "Bin - 2", "Holder #3", "bin_2"
            r"(?i)(\s+[\-#]?\s*|_)\d{1,2}$",
            // "(1)"
            r"(?i)\s*\(\d+\)$",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("valid pattern"))
        .collect()
    })
}

fn extension() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)\.(gcode|3mf)$").unwrap())
}

fn baseplate() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)baseplate|(?<![a-z])base(?![a-z])").unwrap())
}

fn gridfinity() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)gridfinity|(?<![a-z])(bins?|baseplates?)(?![a-z])").unwrap())
}

/// Display name of the group a print belongs to.
pub fn base_name(name: &str) -> String {
    let mut result = extension().replace(name.trim(), "").to_string();
    let mut changed = true;
    while changed {
        changed = false;
        for pattern in suffix_patterns() {
            let stripped = pattern.replace(&result, "").trim().to_string();
            // A name that is only "Plate 1" stays as it is.
            if stripped != result && !stripped.is_empty() {
                result = stripped;
                changed = true;
            }
        }
    }
    result
}

/// Identity of the group: case, spaces and symbols are ignored.
pub fn key(name: &str) -> String {
    base_name(name).to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Gridfinity baseplates, as opposed to bins and other accessories.
pub fn looks_like_baseplate(name: &str) -> bool {
    baseplate().is_match(name).unwrap_or(false)
}

/// Automatic Gridfinity detection: the name mentions gridfinity, a bin or a baseplate.
pub fn looks_like_gridfinity(name: &str) -> bool {
    gridfinity().is_match(name).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_plates_and_versions() {
        assert_eq!(base_name("Bin 2x3 - Plate 2"), "Bin 2x3");
        assert_eq!(base_name("Bin 2x3_plate_1"), "Bin 2x3");
        assert_eq!(base_name("Bin 2x3 v2"), "Bin 2x3");
        assert_eq!(base_name("Holder #3"), "Holder");
        assert_eq!(base_name("Lamp (1).3mf"), "Lamp");
        assert_eq!(base_name("Plate 1"), "Plate"); // never emptied: the bare number goes, the word stays
        assert_eq!(base_name("Lens f1.4"), "Lens f1.4");
        assert_eq!(key("gridtest 1"), key("grid test 2"));
    }

    #[test]
    fn detects_gridfinity() {
        assert!(looks_like_gridfinity("Gridfinity bin 2x2"));
        assert!(looks_like_gridfinity("baseplate 4x4"));
        assert!(!looks_like_gridfinity("Cabinet handle"));
        assert!(looks_like_baseplate("Baseplate 3x3"));
        assert!(!looks_like_baseplate("Database holder"));
    }
}
