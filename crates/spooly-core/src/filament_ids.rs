//! Bambu filament preset IDs and the material each one is.
//!
//! Bambu Cloud and the .3mf `slice_info.config` report the filament *type* only as the plain
//! family ("PLA" for PLA Matte, Silk, Marble…). The preset ID set on the AMS slot ("GFA01") says
//! which line it really is, so prints can be matched to a "PLA Matte" spool instead of a "PLA" one.
//!
//! The IDs come from Bambu Studio's system profiles (`system/BBL/filament/*@base.json`,
//! `filament_id`). An ID identifies the preset, not the spool: every PLA Matte spool, of any
//! color or brand loaded with that preset, reports GFA01. "Basic" lines map to the plain name, as
//! the library calls them ("PLA", "PETG"). Support presets and user presets are not listed: for
//! those the reported type is used as before.

const MATERIALS: &[(&str, &str)] = &[
    // Bambu PLA
    ("GFA00", "PLA"),
    ("GFA01", "PLA Matte"),
    ("GFA02", "PLA Metal"),
    ("GFA05", "PLA Silk"),
    ("GFA06", "PLA Silk+"),
    ("GFA07", "PLA Marble"),
    ("GFA08", "PLA Sparkle"),
    ("GFA09", "PLA Tough"),
    ("GFA10", "PLA Tough+"),
    ("GFA11", "PLA Aero"),
    ("GFA12", "PLA Glow"),
    ("GFA13", "PLA Dynamic"),
    ("GFA15", "PLA Galaxy"),
    ("GFA16", "PLA Wood"),
    ("GFA17", "PLA Translucent"),
    ("GFA18", "PLA Lite"),
    ("GFA19", "PLA Pure"),
    ("GFA20", "PLA Palette"),
    ("GFA50", "PLA-CF"),
    // ABS / ASA
    ("GFB00", "ABS"),
    ("GFB01", "ASA"),
    ("GFB02", "ASA Aero"),
    ("GFB50", "ABS-GF"),
    ("GFB51", "ASA-CF"),
    ("GFB60", "ABS"),
    ("GFB61", "ASA"),
    ("GFB98", "ASA"),
    ("GFB99", "ABS"),
    // PC
    ("GFC00", "PC"),
    ("GFC01", "PC FR"),
    ("GFC99", "PC"),
    // PETG / PCTG
    ("GFG00", "PETG"),
    ("GFG01", "PETG Translucent"),
    ("GFG02", "PETG HF"),
    ("GFG03", "PETG Matte"),
    ("GFG50", "PETG-CF"),
    ("GFG60", "PETG"),
    ("GFG96", "PETG HF"),
    ("GFG97", "PCTG"),
    ("GFG98", "PETG-CF"),
    ("GFG99", "PETG"),
    // Third-party and generic PLA
    ("GFL00", "PLA"),
    ("GFL01", "PLA"),
    ("GFL03", "PLA+"),
    ("GFL04", "PLA"),
    ("GFL05", "PLA Matte"),
    ("GFL95", "PLA"),
    ("GFL96", "PLA Silk"),
    ("GFL98", "PLA-CF"),
    ("GFL99", "PLA"),
    // PA / PPA
    ("GFN03", "PA-CF"),
    ("GFN04", "PAHT-CF"),
    ("GFN05", "PA6-CF"),
    ("GFN06", "PPA-CF"),
    ("GFN08", "PA6-GF"),
    ("GFN96", "PPA-GF"),
    ("GFN97", "PPA-CF"),
    ("GFN98", "PA-CF"),
    ("GFN99", "PA"),
    // PP / PE
    ("GFP95", "PP-GF"),
    ("GFP96", "PP-CF"),
    ("GFP97", "PP"),
    ("GFP98", "PE-CF"),
    ("GFP99", "PE"),
    // Others
    ("GFR98", "PHA"),
    ("GFR99", "EVA"),
    ("GFS04", "PVA"),
    ("GFS97", "BVOH"),
    ("GFS98", "HIPS"),
    ("GFS99", "PVA"),
    ("GFT01", "PET-CF"),
    ("GFT02", "PPS-CF"),
    ("GFT97", "PPS"),
    ("GFT98", "PPS-CF"),
    // TPU
    ("GFU00", "TPU 95A HF"),
    ("GFU01", "TPU 95A"),
    ("GFU02", "TPU for AMS"),
    ("GFU03", "TPU 90A"),
    ("GFU04", "TPU 85A"),
    ("GFU06", "TPU 75A"),
    ("GFU97", "TPU"),
    ("GFU98", "TPU for AMS"),
    ("GFU99", "TPU"),
];

/// Material of a Bambu preset ID ("GFA01" → "PLA Matte"). None for unknown, support or user presets.
pub fn material_for_id(id: &str) -> Option<&'static str> {
    let id = id.trim();
    MATERIALS.iter().find(|(k, _)| k.eq_ignore_ascii_case(id)).map(|(_, m)| *m)
}

/// Material for a reported filament: the preset ID's when known, otherwise the reported type.
pub fn resolve_material(preset_id: Option<&str>, reported_type: Option<String>) -> Option<String> {
    preset_id.and_then(material_for_id).map(str::to_string).or(reported_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_ids_to_materials() {
        assert_eq!(material_for_id("GFA01"), Some("PLA Matte"));
        assert_eq!(material_for_id("gfa50"), Some("PLA-CF"));
        assert_eq!(material_for_id("GFG02"), Some("PETG HF"));
        assert_eq!(material_for_id("GFA00"), Some("PLA"));
        assert_eq!(material_for_id("GFS00"), None);
        assert_eq!(material_for_id("PFUS1234"), None);
    }

    #[test]
    fn falls_back_to_the_reported_type() {
        assert_eq!(resolve_material(Some("GFA01"), Some("PLA".into())).as_deref(), Some("PLA Matte"));
        assert_eq!(resolve_material(Some("P123"), Some("PLA".into())).as_deref(), Some("PLA"));
        assert_eq!(resolve_material(None, Some("PETG".into())).as_deref(), Some("PETG"));
        assert_eq!(resolve_material(Some("GFA05"), None).as_deref(), Some("PLA Silk"));
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<&str> = MATERIALS.iter().map(|(k, _)| *k).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }
}
