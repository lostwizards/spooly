//! The saved records. They keep the ORIGINAL JSON keys of the first (macOS) build, some of them
//! Italian: files and backups written by that build must keep loading, and renaming a key would
//! make them unreadable. Everything that is not strictly required has a default, so files written
//! by older builds (without the newer fields) still load.

use crate::color;
use crate::id::Id;
use crate::time::{self, distant_past, Date};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

// MARK: - Print queue

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "QueueItemRaw")]
pub struct PrintQueueItem {
    pub id: Id,
    #[serde(rename = "nome")]
    pub name: String,
    /// Optional link (shown as "Link" in the UI).
    pub note: String,
    #[serde(rename = "dataInserimento", with = "time::iso")]
    pub date_added: Date,
    #[serde(rename = "completato")]
    pub is_completed: bool,
    /// Manual position chosen by the user.
    #[serde(rename = "ordine")]
    pub sort_order: i64,
}

#[derive(Deserialize)]
struct QueueItemRaw {
    id: Option<Id>,
    #[serde(rename = "nome")]
    name: String,
    note: Option<String>,
    #[serde(rename = "dataInserimento", default, with = "time::iso_opt")]
    date_added: Option<Date>,
    #[serde(rename = "completato")]
    is_completed: Option<bool>,
    #[serde(rename = "ordine")]
    sort_order: Option<i64>,
}

impl From<QueueItemRaw> for PrintQueueItem {
    fn from(r: QueueItemRaw) -> Self {
        PrintQueueItem {
            id: r.id.unwrap_or_default(),
            name: r.name,
            note: r.note.unwrap_or_default(),
            date_added: r.date_added.unwrap_or_else(time::now),
            is_completed: r.is_completed.unwrap_or(false),
            sort_order: r.sort_order.unwrap_or(0),
        }
    }
}

impl PrintQueueItem {
    pub fn new(name: String, note: String, sort_order: i64) -> Self {
        PrintQueueItem { id: Id::new(), name, note, date_added: time::now(), is_completed: false, sort_order }
    }
}

// MARK: - Matching keys

/// Key used to match prints to spools: material + color, trimmed and case-insensitive.
pub fn filament_match_key(material: &str, color: &str) -> String {
    format!("{}|{}", material.trim().to_lowercase(), color.trim().to_lowercase())
}

/// Base plastics, used to put the base first whatever order the words were typed in.
const BASE_PLASTICS: [&str; 20] = [
    "pla", "pla+", "petg", "pet", "pctg", "abs", "asa", "tpu", "pa", "pa6", "paht", "ppa", "pc", "pva", "pp", "pe", "pps", "hips", "bvoh",
    "pha",
];

/// Material normalized for matching: lowercase, base plastic first, the other words sorted, and
/// "Basic" dropped. "PLA Matte", "Matte PLA" and "pla  matte" are all "pla matte"; "PLA Basic"
/// is "pla". "PLA-CF" stays one word, apart from "PLA".
pub fn canonical_material(material: &str) -> String {
    let lower = material.to_lowercase();
    let mut words: Vec<&str> = lower.split_whitespace().filter(|w| *w != "basic").collect();
    let Some(base_pos) = words.iter().position(|w| BASE_PLASTICS.contains(w)).or((!words.is_empty()).then_some(0)) else {
        return String::new();
    };
    let base = words.remove(base_pos);
    words.sort_unstable();
    std::iter::once(base).chain(words).collect::<Vec<_>>().join(" ")
}

/// Base plastic of a material, lowercased: "PLA Matte", "Matte PLA", "PLA+" and "PLA" are all
/// "pla", while "PLA-CF" and "PETG" stay apart.
pub fn base_material(material: &str) -> String {
    let canonical = canonical_material(material);
    let first = canonical.split(' ').next().unwrap_or("");
    first.strip_suffix('+').filter(|b| !b.is_empty()).unwrap_or(first).to_string()
}

/// true if two materials are the same for matching ("PLA Basic" and "PLA", "Matte PLA" and "PLA Matte").
pub fn same_material(a: &str, b: &str) -> bool {
    let a = canonical_material(a);
    !a.is_empty() && a == canonical_material(b)
}

/// Looser pairing, used when no spool has exactly the print's material and hex: the spools whose
/// color the print's color most likely is, looked for first among spools of the same material
/// (a PLA Matte print goes to a PLA Matte spool of a close color), then among the same base
/// material (a plain PLA spool, or PLA Matte for a PLA print).
pub fn similar_spools<'a>(material: &str, color: &str, spools: &[&'a FilamentSpool]) -> Vec<&'a FilamentSpool> {
    let closest = |pool: Vec<&'a FilamentSpool>| -> Vec<&'a FilamentSpool> {
        let colors: Vec<String> = pool.iter().map(|s| s.color.clone()).collect();
        let Some(matched) = color::best_match(color, &colors) else { return vec![] };
        pool.into_iter().filter(|s| s.color.to_uppercase() == matched).collect()
    };
    let same = closest(spools.iter().copied().filter(|s| same_material(&s.material, material)).collect());
    if !same.is_empty() {
        return same;
    }
    let base = base_material(material);
    if base.is_empty() {
        return vec![];
    }
    closest(spools.iter().copied().filter(|s| base_material(&s.material) == base).collect())
}

// MARK: - Filament library

/// Excess grams of one spool moved to the spool that really supplied them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverflowTransfer {
    pub id: Id,
    /// The spool whose prints weighed more than it held: credited with `grams`.
    #[serde(rename = "fromSpoolID")]
    pub from_spool_id: Id,
    pub grams: f64,
    /// When the filament was used: the latest print charged to the other spool.
    #[serde(with = "time::iso")]
    pub date: Date,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "SpoolRaw")]
pub struct FilamentSpool {
    pub id: Id,
    #[serde(rename = "materiale")]
    pub material: String,
    /// "#RRGGBB"
    #[serde(rename = "colore")]
    pub color: String,
    #[serde(rename = "marca")]
    pub brand: String,
    /// Derived from `baseline_grams` minus the prints assigned to this spool: never edit it, the
    /// store recomputes it.
    #[serde(rename = "grammiDisponibili")]
    pub remaining_grams: f64,
    /// Nominal size of a full spool. Fixed after creation.
    #[serde(rename = "grammiIniziali")]
    pub capacity_grams: f64,
    /// Archived spools stay in the history but are not offered for matching/assignment.
    #[serde(rename = "archiviato")]
    pub is_archived: bool,
    /// The app archived it itself when it reached 0 g, so it is restored if grams come back.
    #[serde(rename = "archivedAutomatically")]
    pub archived_automatically: bool,
    /// Forces automatic matching to use this spool among the identical ones.
    #[serde(rename = "preferito")]
    pub is_preferred: bool,
    /// Human-readable progressive number ("#7").
    #[serde(rename = "numero")]
    pub number: i64,
    /// Automatic matching never assigns prints older than this.
    #[serde(rename = "dateAdded", with = "time::iso")]
    pub date_added: Date,
    /// Calibration point: the spool held `baseline_grams` at `baseline_date` (creation or the last
    /// weigh-in). remaining = baseline − charged grams of the prints dated after it.
    #[serde(rename = "baselineGrams")]
    pub baseline_grams: f64,
    #[serde(rename = "baselineDate", with = "time::iso")]
    pub baseline_date: Date,
    /// Grams held when added to the library. Never changed by weigh-ins.
    #[serde(rename = "initialGrams")]
    pub initial_grams: f64,
    /// Saved by builds that had no baseline yet: filled in right after loading.
    #[serde(rename = "needsBaselineMigration")]
    pub needs_baseline_migration: bool,
    /// What the spool cost, in euros.
    #[serde(rename = "price", skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    /// When the spool was ordered: the purchase counts in this period.
    #[serde(rename = "orderDate", with = "time::iso")]
    pub order_date: Date,
    /// Position among the cards of the Library.
    #[serde(rename = "libraryOrder", skip_serializing_if = "Option::is_none")]
    pub library_order: Option<i64>,
    /// Taken out of its stack by hand.
    #[serde(rename = "isUnstacked")]
    pub is_unstacked: bool,
    /// Grams this spool gave to prints charged to another spool (the AMS switched spools).
    #[serde(rename = "receivedOverflow")]
    pub received_overflow: Vec<OverflowTransfer>,
    /// Excess already dismissed by the user: the warning stays hidden until it grows past it.
    #[serde(rename = "dismissedOverflowGrams", skip_serializing_if = "Option::is_none")]
    pub dismissed_overflow_grams: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpoolRaw {
    id: Option<Id>,
    #[serde(rename = "materiale")]
    material: String,
    #[serde(rename = "colore")]
    color: String,
    #[serde(rename = "marca")]
    brand: Option<String>,
    #[serde(rename = "grammiDisponibili")]
    remaining_grams: f64,
    #[serde(rename = "grammiIniziali")]
    capacity_grams: f64,
    #[serde(rename = "archiviato")]
    is_archived: Option<bool>,
    archived_automatically: Option<bool>,
    #[serde(rename = "preferito")]
    is_preferred: Option<bool>,
    #[serde(rename = "numero")]
    number: Option<i64>,
    #[serde(default, with = "time::iso_opt")]
    date_added: Option<Date>,
    baseline_grams: Option<f64>,
    #[serde(default, with = "time::iso_opt")]
    baseline_date: Option<Date>,
    initial_grams: Option<f64>,
    needs_baseline_migration: Option<bool>,
    price: Option<f64>,
    #[serde(default, with = "time::iso_opt")]
    order_date: Option<Date>,
    library_order: Option<i64>,
    is_unstacked: Option<bool>,
    received_overflow: Option<Vec<OverflowTransfer>>,
    dismissed_overflow_grams: Option<f64>,
}

impl From<SpoolRaw> for FilamentSpool {
    fn from(r: SpoolRaw) -> Self {
        let baseline_grams = r.baseline_grams.unwrap_or(r.remaining_grams);
        let baseline_date = r.baseline_date.unwrap_or_else(distant_past);
        let date_added = r.date_added.unwrap_or_else(distant_past);
        let initial_grams = match (r.initial_grams, r.baseline_date, r.date_added) {
            (Some(initial), _, _) => initial,
            // Weighed by hand since creation: the value at creation is lost, assume it was full.
            (None, Some(since), Some(added)) if since > added => r.capacity_grams,
            _ => baseline_grams.min(r.capacity_grams),
        };
        FilamentSpool {
            id: r.id.unwrap_or_default(),
            material: r.material,
            color: r.color,
            brand: r.brand.unwrap_or_default(),
            remaining_grams: r.remaining_grams,
            capacity_grams: r.capacity_grams,
            is_archived: r.is_archived.unwrap_or(false),
            archived_automatically: r.archived_automatically.unwrap_or(false),
            is_preferred: r.is_preferred.unwrap_or(false),
            number: r.number.unwrap_or(0),
            date_added,
            baseline_grams,
            baseline_date,
            initial_grams,
            needs_baseline_migration: r.needs_baseline_migration.unwrap_or(false)
                || r.baseline_grams.is_none()
                || r.baseline_date.is_none()
                || r.date_added.is_none(),
            price: r.price,
            order_date: r.order_date.unwrap_or(date_added),
            library_order: r.library_order,
            is_unstacked: r.is_unstacked.unwrap_or(false),
            received_overflow: r.received_overflow.unwrap_or_default(),
            dismissed_overflow_grams: r.dismissed_overflow_grams,
        }
    }
}

impl FilamentSpool {
    pub fn new(material: String, color: String, brand: String, remaining: f64, capacity: f64, number: i64) -> Self {
        let now = time::now();
        FilamentSpool {
            id: Id::new(),
            material,
            color,
            brand,
            remaining_grams: remaining,
            capacity_grams: capacity,
            is_archived: false,
            archived_automatically: false,
            is_preferred: false,
            number,
            date_added: now,
            baseline_grams: remaining,
            baseline_date: now,
            initial_grams: remaining,
            needs_baseline_migration: false,
            price: None,
            order_date: now,
            library_order: None,
            is_unstacked: false,
            received_overflow: vec![],
            dismissed_overflow_grams: None,
        }
    }

    pub fn match_key(&self) -> String {
        filament_match_key(&self.material, &self.color)
    }

    /// Spools with the same key are stacked in the Library: same material, color and brand.
    pub fn stack_key(&self) -> String {
        format!("{}|{}", self.match_key(), self.brand.trim().to_lowercase())
    }

    /// Section of the Library: "PLA" also for "PLA-CF", "PLA Silk+" or "Silk PLA", "PETG" also for
    /// "PETG HF", and for anything else its first word ("TPU 95A" → "TPU").
    pub fn material_family(&self) -> String {
        let upper = self.material.to_uppercase();
        let words: Vec<&str> = upper.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        for known in ["PLA", "PETG"] {
            if words.contains(&known) {
                return known.to_string();
            }
        }
        words.first().map(|w| w.to_string()).unwrap_or(upper)
    }

    /// Share of the spool already used, 0…1.
    pub fn consumed_fraction(&self) -> f64 {
        if self.capacity_grams > 0.0 {
            (self.capacity_grams - self.remaining_grams) / self.capacity_grams
        } else {
            0.0
        }
    }

    /// Euros per gram (price spread over the nominal size).
    pub fn cost_per_gram(&self) -> Option<f64> {
        let price = self.price?;
        (self.capacity_grams > 0.0).then(|| price / self.capacity_grams)
    }

    pub fn is_empty(&self) -> bool {
        Self::is_empty_grams(self.remaining_grams)
    }

    /// Below 1 g a spool counts as finished.
    pub fn is_empty_grams(grams: f64) -> bool {
        grams < 1.0
    }
}

/// Filament brands with a recognizable name. Spools store the brand as free text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilamentBrand {
    BambuLab,
    Esun,
    Sunlu,
    Polymaker,
    Prusament,
    Elegoo,
    Creality,
    Overture,
    Hatchbox,
    Anycubic,
}

impl FilamentBrand {
    pub const ALL: [FilamentBrand; 10] = [
        FilamentBrand::BambuLab,
        FilamentBrand::Esun,
        FilamentBrand::Sunlu,
        FilamentBrand::Polymaker,
        FilamentBrand::Prusament,
        FilamentBrand::Elegoo,
        FilamentBrand::Creality,
        FilamentBrand::Overture,
        FilamentBrand::Hatchbox,
        FilamentBrand::Anycubic,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            FilamentBrand::BambuLab => "Bambu Lab",
            FilamentBrand::Esun => "eSUN",
            FilamentBrand::Sunlu => "SUNLU",
            FilamentBrand::Polymaker => "Polymaker",
            FilamentBrand::Prusament => "Prusament",
            FilamentBrand::Elegoo => "Elegoo",
            FilamentBrand::Creality => "Creality",
            FilamentBrand::Overture => "Overture",
            FilamentBrand::Hatchbox => "Hatchbox",
            FilamentBrand::Anycubic => "Anycubic",
        }
    }

    fn aliases(self) -> &'static [&'static str] {
        match self {
            FilamentBrand::BambuLab => &["bambulab", "bambu"],
            FilamentBrand::Esun => &["esun"],
            FilamentBrand::Sunlu => &["sunlu"],
            FilamentBrand::Polymaker => &["polymaker"],
            FilamentBrand::Prusament => &["prusament", "prusa"],
            FilamentBrand::Elegoo => &["elegoo"],
            FilamentBrand::Creality => &["creality"],
            FilamentBrand::Overture => &["overture"],
            FilamentBrand::Hatchbox => &["hatchbox"],
            FilamentBrand::Anycubic => &["anycubic"],
        }
    }

    fn normalize(text: &str) -> String {
        text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
    }

    /// Known brand matching a spool's brand text, e.g. "Bambu Lab", "bambu", "eSun PLA+".
    pub fn matching(text: &str) -> Option<Self> {
        let n = Self::normalize(text);
        if n.is_empty() {
            return None;
        }
        Self::ALL.into_iter().find(|b| b.aliases().iter().any(|a| n.starts_with(a)))
    }

    /// Known brand whose name is exactly this text (case, spaces and symbols aside).
    pub fn exact(text: &str) -> Option<Self> {
        let n = Self::normalize(text);
        Self::ALL.into_iter().find(|b| Self::normalize(b.display_name()) == n)
    }

    /// Badge color for the brand's initials (no third-party logos are shipped).
    pub fn badge_rgb(self) -> (u8, u8, u8) {
        match self {
            FilamentBrand::BambuLab => (0x00, 0xAE, 0x42),
            FilamentBrand::Esun => (0x1E, 0x88, 0xE5),
            FilamentBrand::Sunlu => (0x26, 0xA6, 0x9A),
            FilamentBrand::Polymaker => (0xF5, 0x7C, 0x00),
            FilamentBrand::Prusament => (0xFA, 0x68, 0x31),
            FilamentBrand::Elegoo => (0x5C, 0x6B, 0xC0),
            FilamentBrand::Creality => (0x43, 0x43, 0x43),
            FilamentBrand::Overture => (0xE5, 0x39, 0x35),
            FilamentBrand::Hatchbox => (0x8D, 0x6E, 0x63),
            FilamentBrand::Anycubic => (0x29, 0x79, 0xFF),
        }
    }
}

/// Entry of the deleted-spools trash.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "DeletedSpoolRaw")]
pub struct DeletedSpool {
    pub id: Id,
    pub spool: FilamentSpool,
    #[serde(rename = "dataEliminazione", with = "time::iso")]
    pub deletion_date: Date,
}

#[derive(Deserialize)]
struct DeletedSpoolRaw {
    id: Option<Id>,
    spool: FilamentSpool,
    #[serde(rename = "dataEliminazione", with = "time::iso")]
    deletion_date: Date,
}

impl From<DeletedSpoolRaw> for DeletedSpool {
    fn from(r: DeletedSpoolRaw) -> Self {
        DeletedSpool { id: r.id.unwrap_or_default(), spool: r.spool, deletion_date: r.deletion_date }
    }
}

// MARK: - Print history

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HistorySource {
    /// Read from a sliced .3mf project on this computer.
    #[serde(rename = "fileLocale3mf")]
    Local3mf,
    /// Downloaded from the Bambu Cloud task history.
    #[serde(rename = "cloudBambu")]
    BambuCloud,
}

/// Real outcome of a print.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PrintOutcome {
    #[serde(rename = "completata")]
    Completed,
    #[serde(rename = "fallita")]
    Failed,
    /// Local .3mf imports: written at slicing time, says nothing about the print itself.
    #[serde(rename = "sconosciuto")]
    Unknown,
    /// Cloud task still running at sync time: not charged until it finishes.
    #[serde(rename = "inProgress")]
    InProgress,
}

/// Placeholder stored in `material`/`color` when the filament is not known. It is persisted data,
/// so it keeps the original Italian value: the UI shows it translated.
pub const UNKNOWN_FILAMENT: &str = "Sconosciuto";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "EntryRaw")]
pub struct PrintHistoryEntry {
    pub id: Id,
    #[serde(rename = "nomeOggetto")]
    pub object_name: String,
    #[serde(rename = "materiale")]
    pub material: String,
    #[serde(rename = "colore")]
    pub color: String,
    /// Planned weight from slicing (for a failed print: the weight of the whole model).
    #[serde(rename = "grammiUsati")]
    pub grams_used: f64,
    #[serde(rename = "data", with = "time::iso")]
    pub date: Date,
    /// Full path of the .3mf, or "cloud-task-<id>": used to deduplicate imports. Multi-filament
    /// prints get one entry per filament, with "#<index>" appended.
    #[serde(rename = "fileOrigine")]
    pub source_id: String,
    #[serde(rename = "origine")]
    pub source: HistorySource,
    #[serde(rename = "dispositivo")]
    pub device: String,
    /// Local file URL of the cover image (cloud entries only).
    #[serde(rename = "copertinaURL", skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(rename = "esito")]
    pub outcome: PrintOutcome,
    /// true once the user corrected the outcome by hand: syncs never overwrite it again.
    #[serde(rename = "esitoModificatoManualmente")]
    pub outcome_edited_manually: bool,
    /// While corrected by hand: the outcome reported by the imports.
    #[serde(rename = "syncedOutcome", skip_serializing_if = "Option::is_none")]
    pub synced_outcome: Option<PrintOutcome>,
    #[serde(rename = "gramsEditedManually")]
    pub grams_edited_manually: bool,
    #[serde(rename = "filamentEditedManually")]
    pub filament_edited_manually: bool,
    /// Spool this print is charged to.
    #[serde(rename = "rocchettoAssegnatoId", skip_serializing_if = "Option::is_none")]
    pub assigned_spool_id: Option<Id>,
    #[serde(rename = "manuallyAssignedAt", skip_serializing_if = "Option::is_none", with = "time::iso_opt", default)]
    pub manually_assigned_at: Option<Date>,
    /// Spool this print was charged to when that spool was deleted, until reassigned.
    #[serde(rename = "unassignedFromDeletedSpoolID", skip_serializing_if = "Option::is_none")]
    pub unassigned_from_deleted_spool_id: Option<Id>,
    /// Grams really used by a FAILED print, entered by the user.
    #[serde(rename = "wastedGrams", skip_serializing_if = "Option::is_none")]
    pub wasted_grams: Option<f64>,
    /// true = never charged to a spool.
    #[serde(rename = "excludedFromStock")]
    pub excluded_from_stock: bool,
    /// Cloud task start time.
    #[serde(rename = "startDate", skip_serializing_if = "Option::is_none", with = "time::iso_opt", default)]
    pub start_date: Option<Date>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryRaw {
    id: Option<Id>,
    #[serde(rename = "nomeOggetto")]
    object_name: String,
    #[serde(rename = "materiale")]
    material: Option<String>,
    #[serde(rename = "colore")]
    color: Option<String>,
    #[serde(rename = "grammiUsati")]
    grams_used: f64,
    #[serde(rename = "data", with = "time::iso")]
    date: Date,
    #[serde(rename = "fileOrigine")]
    source_id: String,
    #[serde(rename = "origine")]
    source: Option<HistorySource>,
    #[serde(rename = "dispositivo")]
    device: Option<String>,
    #[serde(rename = "copertinaURL")]
    cover_url: Option<String>,
    #[serde(rename = "esito")]
    outcome: Option<PrintOutcome>,
    #[serde(rename = "esitoModificatoManualmente")]
    outcome_edited_manually: Option<bool>,
    synced_outcome: Option<PrintOutcome>,
    grams_edited_manually: Option<bool>,
    filament_edited_manually: Option<bool>,
    #[serde(rename = "rocchettoAssegnatoId")]
    assigned_spool_id: Option<Id>,
    #[serde(default, with = "time::iso_opt")]
    manually_assigned_at: Option<Date>,
    #[serde(rename = "unassignedFromDeletedSpoolID")]
    unassigned_from_deleted_spool_id: Option<Id>,
    wasted_grams: Option<f64>,
    excluded_from_stock: Option<bool>,
    #[serde(default, with = "time::iso_opt")]
    start_date: Option<Date>,
}

impl From<EntryRaw> for PrintHistoryEntry {
    fn from(r: EntryRaw) -> Self {
        PrintHistoryEntry {
            id: r.id.unwrap_or_default(),
            object_name: r.object_name,
            material: r.material.unwrap_or_else(|| UNKNOWN_FILAMENT.into()),
            color: r.color.unwrap_or_else(|| UNKNOWN_FILAMENT.into()),
            grams_used: r.grams_used,
            date: r.date,
            source_id: r.source_id,
            source: r.source.unwrap_or(HistorySource::Local3mf),
            device: r.device.unwrap_or_default(),
            cover_url: r.cover_url,
            // Entries saved before outcomes existed were all treated as successful.
            outcome: r.outcome.unwrap_or(PrintOutcome::Completed),
            outcome_edited_manually: r.outcome_edited_manually.unwrap_or(false),
            synced_outcome: r.synced_outcome,
            grams_edited_manually: r.grams_edited_manually.unwrap_or(false),
            filament_edited_manually: r.filament_edited_manually.unwrap_or(false),
            assigned_spool_id: r.assigned_spool_id,
            manually_assigned_at: r.manually_assigned_at,
            unassigned_from_deleted_spool_id: r.unassigned_from_deleted_spool_id,
            wasted_grams: r.wasted_grams,
            excluded_from_stock: r.excluded_from_stock.unwrap_or(false),
            start_date: r.start_date,
        }
    }
}

impl PrintHistoryEntry {
    pub fn new(object_name: String, grams_used: f64, date: Date, source_id: String) -> Self {
        PrintHistoryEntry {
            id: Id::new(),
            object_name,
            material: UNKNOWN_FILAMENT.into(),
            color: UNKNOWN_FILAMENT.into(),
            grams_used,
            date,
            source_id,
            source: HistorySource::Local3mf,
            device: String::new(),
            cover_url: None,
            outcome: PrintOutcome::Unknown,
            outcome_edited_manually: false,
            synced_outcome: None,
            grams_edited_manually: false,
            filament_edited_manually: false,
            assigned_spool_id: None,
            manually_assigned_at: None,
            unassigned_from_deleted_spool_id: None,
            wasted_grams: None,
            excluded_from_stock: false,
            start_date: None,
        }
    }

    pub fn has_known_filament(&self) -> bool {
        self.material != UNKNOWN_FILAMENT && self.color != UNKNOWN_FILAMENT
    }

    pub fn match_key(&self) -> String {
        filament_match_key(&self.material, &self.color)
    }

    /// A cloud print still running at the last sync, by what the cloud reported.
    pub fn is_running_in_cloud(&self) -> bool {
        let reported = if self.outcome_edited_manually { self.synced_outcome } else { Some(self.outcome) };
        self.source == HistorySource::BambuCloud && reported == Some(PrintOutcome::InProgress)
    }

    /// Identifies the print, not the entry: a multi-filament print has one entry per filament.
    pub fn print_id(&self) -> String {
        format!("{}\n{}", Self::base_source_id(&self.source_id), self.object_name)
    }

    /// `source_id` without the "#<index>" of a multi-filament print.
    pub fn base_source_id(source_id: &str) -> &str {
        let Some(hash) = source_id.rfind('#') else { return source_id };
        let suffix = &source_id[hash + 1..];
        if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_digit()) {
            return source_id;
        }
        &source_id[..hash]
    }

    /// Spool whose price this print is costed with: its spool or, once deleted, the one it came from.
    pub fn costing_spool_id(&self) -> Option<Id> {
        self.assigned_spool_id.or(self.unassigned_from_deleted_spool_id)
    }

    /// What the print cost with `spool`'s filament.
    pub fn cost_with(&self, spool: &FilamentSpool) -> Option<f64> {
        spool.cost_per_gram().map(|g| g * self.charged_grams())
    }

    /// Grams this print subtracts from its spool.
    pub fn charged_grams(&self) -> f64 {
        if self.excluded_from_stock {
            return 0.0;
        }
        match self.outcome {
            PrintOutcome::Failed => self.wasted_grams.unwrap_or(0.0).max(0.0),
            PrintOutcome::InProgress => 0.0,
            PrintOutcome::Completed | PrintOutcome::Unknown => self.grams_used,
        }
    }
}

// MARK: - Projects

/// A cost added by hand to a project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectExtra {
    pub id: Id,
    pub name: String,
    /// Euros.
    pub cost: f64,
    #[serde(with = "time::iso")]
    pub date: Date,
}

impl ProjectExtra {
    pub fn new(name: String, cost: f64) -> Self {
        ProjectExtra { id: Id::new(), name, cost, date: time::now() }
    }
}

/// A set of prints followed together in the Expenses tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "ProjectRaw", rename_all = "camelCase")]
pub struct PrintProject {
    pub id: Id,
    pub name: String,
    /// Prints added by hand, by the id of any of their entries.
    pub added_prints: BTreeSet<Id>,
    /// Prints taken out by hand, although a rule would include them. Wins over everything.
    pub removed_prints: BTreeSet<Id>,
    /// Also includes by itself the prints whose name looks like Gridfinity.
    pub detects_gridfinity: bool,
    /// Corrections to that detection, by grouping key.
    pub included_groups: BTreeSet<String>,
    pub excluded_groups: BTreeSet<String>,
    /// Costs that are not prints in the history.
    pub extras: Vec<ProjectExtra>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectRaw {
    id: Option<Id>,
    name: String,
    added_prints: Option<BTreeSet<Id>>,
    removed_prints: Option<BTreeSet<Id>>,
    detects_gridfinity: Option<bool>,
    included_groups: Option<BTreeSet<String>>,
    excluded_groups: Option<BTreeSet<String>>,
    extras: Option<Vec<ProjectExtra>>,
}

impl From<ProjectRaw> for PrintProject {
    fn from(r: ProjectRaw) -> Self {
        PrintProject {
            id: r.id.unwrap_or_default(),
            name: r.name,
            added_prints: r.added_prints.unwrap_or_default(),
            removed_prints: r.removed_prints.unwrap_or_default(),
            detects_gridfinity: r.detects_gridfinity.unwrap_or(false),
            included_groups: r.included_groups.unwrap_or_default(),
            excluded_groups: r.excluded_groups.unwrap_or_default(),
            extras: r.extras.unwrap_or_default(),
        }
    }
}

impl PrintProject {
    pub fn new(name: String) -> Self {
        PrintProject {
            id: Id::new(),
            name,
            added_prints: BTreeSet::new(),
            removed_prints: BTreeSet::new(),
            detects_gridfinity: false,
            included_groups: BTreeSet::new(),
            excluded_groups: BTreeSet::new(),
            extras: vec![],
        }
    }
}

/// Contents of gridfinity.json, written before projects existed: only read.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct GridfinitySelection {
    #[serde(default)]
    pub included: BTreeSet<String>,
    #[serde(default)]
    pub excluded: BTreeSet<String>,
    #[serde(default)]
    pub extras: Vec<ProjectExtra>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_files_of_the_original_build() {
        let spool = r##"{"id":"E621E1F8-C36C-495A-93FC-0C247A3E6E5F","materiale":"PLA","colore":"#FFFFFF",
            "marca":"Bambu Lab","grammiDisponibili":912,"grammiIniziali":1000,"archiviato":false,"preferito":true,
            "numero":1}"##;
        let s: FilamentSpool = serde_json::from_str(spool).unwrap();
        assert!(s.needs_baseline_migration);
        assert_eq!(s.baseline_grams, 912.0);
        assert_eq!(s.initial_grams, 912.0);
        let out = serde_json::to_string(&s).unwrap();
        assert!(out.contains("\"E621E1F8-C36C-495A-93FC-0C247A3E6E5F\""));
        assert!(out.contains("\"grammiDisponibili\""));
        assert!(out.contains("\"0001-01-01T00:00:00Z\""));
        let back: FilamentSpool = serde_json::from_str(&out).unwrap();
        assert_eq!(back.number, 1);

        let entry = r#"{"nomeOggetto":"Benchy","grammiUsati":12.5,"data":"2026-11-21T10:00:00Z","fileOrigine":"cloud-task-1#0"}"#;
        let e: PrintHistoryEntry = serde_json::from_str(entry).unwrap();
        assert_eq!(e.outcome, PrintOutcome::Completed);
        assert_eq!(e.material, UNKNOWN_FILAMENT);
        assert_eq!(PrintHistoryEntry::base_source_id(&e.source_id), "cloud-task-1");
        assert_eq!(PrintHistoryEntry::base_source_id("/a/b#c.3mf"), "/a/b#c.3mf");
    }

    #[test]
    fn families_and_brands() {
        let mut s = FilamentSpool::new("Silk PLA+".into(), "#FFFFFF".into(), "".into(), 1000.0, 1000.0, 1);
        assert_eq!(s.material_family(), "PLA");
        s.material = "PETG HF".into();
        assert_eq!(s.material_family(), "PETG");
        s.material = "TPU 95A".into();
        assert_eq!(s.material_family(), "TPU");
        assert_eq!(FilamentBrand::matching("bambu"), Some(FilamentBrand::BambuLab));
        assert_eq!(FilamentBrand::exact("Prusa Research"), None);
        assert_eq!(FilamentBrand::exact("ESUN"), Some(FilamentBrand::Esun));
    }
}
