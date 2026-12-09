//! Shared app state and its persistence (JSON files in the data folder).
//!
//! Remaining grams are never adjusted incrementally (+/- on every print, correction, move…): that
//! drifts. Every change to the library or the history goes through `batch`, which recomputes each
//! spool from scratch as `baseline_grams − grams charged by its prints since baseline_date`. Whatever
//! happens, the number always matches the history.

use crate::cloud::RemoteTask;
use crate::color;
use crate::grouping;
use crate::id::Id;
use crate::model::*;
use crate::msg::Msg;
use crate::settings::{HistoryImport, Settings};
use crate::time::{self, distant_past, saved_precision, Date};
use crate::undo::{self, Change, Notice, Record, UndoStep};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const QUEUE_FILE: &str = "coda.json";
pub const SPOOLS_FILE: &str = "libreria.json";
pub const HISTORY_FILE: &str = "storico.json";
pub const TRASH_FILE: &str = "eliminati.json";
pub const GRIDFINITY_FILE: &str = "gridfinity.json";
pub const PROJECTS_FILE: &str = "progetti.json";
pub const SETTINGS_FILE: &str = "settings.json";
pub const COVERS_FOLDER: &str = "Copertine";

/// Safety margin on the incremental sync cutoff (clock skew, tasks recorded late).
const SYNC_SAFETY_MARGIN: i64 = 60 * 60;
/// Prints still "in progress" after this long are no longer re-fetched by incremental syncs.
const IN_PROGRESS_REFETCH_WINDOW: i64 = 7 * 24 * 60 * 60;
/// Drop in Bambu Cloud's print count, from one sync to the next, that raises an alert.
const CLOUD_SHRINK_ALERT_THRESHOLD: i64 = 5;
const MAX_UNDO_STEPS: usize = 100;
/// Typing that stops for longer than this starts a new undo step.
const COALESCE_WINDOW: Duration = Duration::from_secs(4);
/// How long the undo notice stays.
pub const NOTICE_DURATION: Duration = Duration::from_secs(8);
/// Longest side (px) covers are resized to.
const MAX_COVER_SIDE: u32 = 240;

impl Record for FilamentSpool {
    fn record_id(&self) -> Id {
        self.id
    }
    const DERIVED: &'static [&'static str] = &["grammiDisponibili"];
}
impl Record for PrintHistoryEntry {
    fn record_id(&self) -> Id {
        self.id
    }
}
impl Record for DeletedSpool {
    fn record_id(&self) -> Id {
        self.id
    }
}
impl Record for PrintQueueItem {
    fn record_id(&self) -> Id {
        self.id
    }
}
impl Record for PrintProject {
    fn record_id(&self) -> Id {
        self.id
    }
}

/// Something the app should tell the user about (system notification).
#[derive(Clone, Debug, PartialEq)]
pub enum StoreEvent {
    /// A spool crossed the low-stock threshold.
    LowStock { spool: FilamentSpool, other_grams: f64, other_count: usize },
    /// Bambu Cloud reports clearly fewer prints than at the previous sync.
    CloudShrank { previous: i64, now: i64, stored: usize },
    /// The history has fewer prints after a sync than before it (should never happen).
    LocalPrintsLost { before: usize, after: usize },
}

#[derive(Default, Clone, Copy)]
struct Dirty {
    queue: bool,
    spools: bool,
    history: bool,
    trash: bool,
    projects: bool,
    settings: bool,
}

/// Lookups for a cloud import, which handles the whole history in one go.
struct ImportIndex {
    positions: HashMap<String, usize>,
    local_positions: Vec<usize>,
    charged: HashMap<Id, f64>,
}

/// Result of a manual .3mf import.
#[derive(Clone, Debug)]
pub struct ManualImportResult {
    pub entry_count: usize,
    /// Imported entries left out of the spool count because they look like a cloud print.
    pub cloud_matches: Vec<CloudMatch>,
}

#[derive(Clone, Debug)]
pub struct CloudMatch {
    pub local_id: Id,
    pub cloud_name: String,
    pub cloud_date: Date,
}

pub struct Store {
    dir: PathBuf,
    pub queue: Vec<PrintQueueItem>,
    pub spools: Vec<FilamentSpool>,
    pub history: Vec<PrintHistoryEntry>,
    /// Trash of deleted spools.
    pub deleted_spools: Vec<DeletedSpool>,
    pub projects: Vec<PrintProject>,
    /// Grams charged to a spool beyond what it held, by spool id (only ≥ 1 g).
    pub overflow_grams: HashMap<Id, f64>,
    /// Save files that existed but could not be read at launch (a copy is kept next to them).
    pub unreadable_files: Vec<String>,
    /// Save files read only in part.
    pub partially_read_files: Vec<String>,
    pub settings: Settings,
    /// Notifications waiting for the app.
    pub events: Vec<StoreEvent>,
    /// The undo notice and when it was shown.
    pub notice: Option<(Notice, Instant)>,

    dirty: Dirty,
    low_stock_active: bool,
    import_index: Option<ImportIndex>,
    undo_stack: Vec<UndoStep>,
    redo_stack: Vec<UndoStep>,
    recording_undo: bool,
    /// Bumped by every change to spools, history or trash (cache key).
    pub(crate) data_version: u64,
    pub(crate) projects_version: u64,
    pub(crate) caches: RefCell<crate::money::Caches>,
}

/// Writes through a temporary file: a crash mid-write leaves the previous file intact.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp-write");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// The data folder holds the print history, the library and the account email: only the user who
/// owns it may open it (other accounts on the same computer cannot). Windows folders under the
/// user profile are private already.
fn restrict_to_owner(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// file:// URL of a local path (as the original build stored cover links).
pub fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !text.starts_with('/') {
        out.push('/');
    }
    for b in text.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || "/-_.~:".contains(c) {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Local path of a file:// URL.
pub fn path_from_file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&rest[i + 1..i + 3], 16) {
                decoded.push(b);
                i += 3;
                continue;
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    let mut text = String::from_utf8_lossy(&decoded).to_string();
    // "/C:/Users/…" on Windows.
    if text.len() > 3 && text.as_bytes()[0] == b'/' && text.as_bytes()[2] == b':' {
        text.remove(0);
    }
    Some(PathBuf::from(text))
}

/// Default data folder: Application Support/Spooly (macOS), %APPDATA%\Spooly (Windows).
/// `SPOOLY_DATA_DIR` points it elsewhere (for development and tests).
pub fn default_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SPOOLY_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("Spooly")
}

fn load_lossy<T: DeserializeOwned>(path: &Path, unreadable: &mut Vec<String>, partial: &mut Vec<String>) -> Option<Vec<T>> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let bytes = std::fs::read(path).ok()?;
    let values: Vec<Value> = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => {
            keep_copy(path);
            unreadable.push(name);
            return None;
        }
    };
    let total = values.len();
    let records: Vec<T> = values.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
    if records.len() != total {
        keep_copy(path);
        partial.push(name);
    }
    Some(records)
}

/// Copy kept next to a save file that was not read completely: the next save overwrites the
/// original, and without the copy that data would be gone.
fn keep_copy(path: &Path) {
    let stamp = chrono::Utc::now().timestamp();
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let _ = std::fs::copy(path, path.with_file_name(format!("{stem}.unreadable-{stamp}.json")));
}

impl Store {
    /// Opens (or creates) the data folder.
    pub fn open(dir: PathBuf) -> Store {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::create_dir_all(dir.join(COVERS_FOLDER));
        restrict_to_owner(&dir);
        let mut unreadable = vec![];
        let mut partial = vec![];
        let queue = load_lossy(&dir.join(QUEUE_FILE), &mut unreadable, &mut partial).unwrap_or_default();
        let spools = load_lossy(&dir.join(SPOOLS_FILE), &mut unreadable, &mut partial).unwrap_or_default();
        let history = load_lossy(&dir.join(HISTORY_FILE), &mut unreadable, &mut partial).unwrap_or_default();
        let deleted_spools = load_lossy(&dir.join(TRASH_FILE), &mut unreadable, &mut partial).unwrap_or_default();
        let mut dirty = Dirty::default();
        let projects = if dir.join(PROJECTS_FILE).exists() {
            load_lossy(&dir.join(PROJECTS_FILE), &mut unreadable, &mut partial).unwrap_or_default()
        } else {
            // A new install starts without projects; only data from before projects existed gets
            // its Gridfinity selection back as a project.
            let selection: Option<GridfinitySelection> =
                std::fs::read(dir.join(GRIDFINITY_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok());
            dirty.projects = selection.is_some();
            selection.map(Self::projects_from_gridfinity).unwrap_or_default()
        };
        let settings = Settings::load(&dir.join(SETTINGS_FILE));
        let mut store = Store {
            dir,
            queue,
            spools,
            history,
            deleted_spools,
            projects,
            overflow_grams: HashMap::new(),
            unreadable_files: unreadable,
            partially_read_files: partial,
            settings,
            events: vec![],
            notice: None,
            dirty,
            low_stock_active: false,
            import_index: None,
            undo_stack: vec![],
            redo_stack: vec![],
            recording_undo: false,
            data_version: 0,
            projects_version: 0,
            caches: RefCell::new(Default::default()),
        };
        if store.unreadable_files.iter().any(|f| f == HISTORY_FILE) {
            // The history starts over empty: an incremental sync would only bring back the latest
            // prints, leaving every spool charged for a fraction of what it printed.
            store.settings.last_cloud_sync = None;
            store.dirty.settings = true;
        }
        store.repoint_cover_links();
        store.run_migrations();
        store.low_stock_active = true;
        store.flush();
        store
    }

    fn run_migrations(&mut self) {
        self.redo_sync_after_paging_fix();
        self.migrate_spool_baselines();
        self.fill_missing_order_dates();
        self.number_unnumbered_spools();
        self.order_unordered_spools();
        self.batch(|_| {}); // make sure every spool matches its history
    }

    pub fn data_dir(&self) -> &Path {
        &self.dir
    }

    pub fn covers_dir(&self) -> PathBuf {
        self.dir.join(COVERS_FOLDER)
    }

    /// Where the data is saved automatically before a restore: next to the data folder, not in
    /// it, so these copies do not end up inside every later backup.
    pub fn safety_backups_dir(&self) -> PathBuf {
        self.dir.parent().map(Path::to_path_buf).unwrap_or_else(|| self.dir.clone()).join("Spooly Backups")
    }

    // MARK: - Persistence

    fn save_list<T: Serialize>(&self, file: &str, list: &[T]) {
        if let Ok(bytes) = serde_json::to_vec_pretty(list) {
            let _ = write_atomic(&self.dir.join(file), &bytes);
        }
    }

    /// Writes every file that changed since the last call.
    pub fn flush(&mut self) {
        let d = std::mem::take(&mut self.dirty);
        if d.queue {
            self.save_list(QUEUE_FILE, &self.queue);
        }
        if d.spools {
            self.save_list(SPOOLS_FILE, &self.spools);
        }
        if d.history {
            self.save_list(HISTORY_FILE, &self.history);
        }
        if d.trash {
            self.save_list(TRASH_FILE, &self.deleted_spools);
        }
        if d.projects {
            self.save_list(PROJECTS_FILE, &self.projects);
        }
        if d.settings {
            let _ = self.settings.save(&self.dir.join(SETTINGS_FILE));
        }
    }

    pub fn settings_changed(&mut self) {
        self.dirty.settings = true;
        self.flush();
    }

    fn touch_data(&mut self) {
        self.data_version = self.data_version.wrapping_add(1);
    }

    fn touch_projects(&mut self) {
        self.projects_version = self.projects_version.wrapping_add(1);
        self.dirty.projects = true;
    }

    // MARK: - Migrations

    /// Cover links are absolute: when the data folder moves they point at the old folder. Point
    /// them at this folder's covers when the file is there.
    fn repoint_cover_links(&mut self) {
        let covers = self.covers_dir();
        let mut changed = false;
        for e in &mut self.history {
            let Some(link) = &e.cover_url else { continue };
            let Some(path) = path_from_file_url(link) else { continue };
            let Some(name) = path.file_name() else { continue };
            let local = covers.join(name);
            if path != local && local.exists() {
                e.cover_url = Some(file_url(&local));
                changed = true;
            }
        }
        if changed {
            self.dirty.history = true;
        }
    }

    /// One-off: spools saved before baselines existed get one that preserves EXACTLY the grams
    /// shown (baseline = current remaining + everything already charged to the spool).
    fn migrate_spool_baselines(&mut self) {
        if !self.spools.iter().any(|s| s.needs_baseline_migration) {
            return;
        }
        // Without the history the prints would be counted a second time once it is recovered.
        if self.unreadable_files.iter().any(|f| f == HISTORY_FILE) {
            return;
        }
        self.batch(|s| {
            for i in 0..s.spools.len() {
                if !s.spools[i].needs_baseline_migration {
                    continue;
                }
                let id = s.spools[i].id;
                let assigned: Vec<&PrintHistoryEntry> = s.history.iter().filter(|e| e.assigned_spool_id == Some(id)).collect();
                let charged: f64 = assigned.iter().map(|e| e.charged_grams()).sum();
                let first = assigned.iter().map(|e| e.date).min();
                let sp = &mut s.spools[i];
                sp.baseline_grams = sp.remaining_grams + charged;
                sp.baseline_date = distant_past();
                sp.initial_grams = sp.baseline_grams.min(sp.capacity_grams);
                sp.date_added = first.unwrap_or_else(time::now);
                sp.archived_automatically = sp.is_archived && FilamentSpool::is_empty_grams(sp.remaining_grams);
                sp.needs_baseline_migration = false;
            }
        });
    }

    /// One-off: spools saved before order dates existed get the date they were added.
    fn fill_missing_order_dates(&mut self) {
        let epoch = chrono::DateTime::<chrono::Utc>::UNIX_EPOCH;
        if !self.spools.iter().any(|s| s.order_date <= epoch && s.date_added > epoch) {
            return;
        }
        self.batch(|s| {
            for sp in &mut s.spools {
                if sp.order_date <= epoch && sp.date_added > epoch {
                    sp.order_date = sp.date_added;
                }
            }
        });
    }

    /// One-off: gives a progressive number to spools created before numbers existed.
    fn number_unnumbered_spools(&mut self) {
        if !self.spools.iter().any(|s| s.number == 0) {
            return;
        }
        self.batch(|s| {
            for i in 0..s.spools.len() {
                if s.spools[i].number == 0 {
                    s.spools[i].number = s.next_spool_number();
                    s.settings.next_spool_number = s.spools[i].number + 1;
                    s.dirty.settings = true;
                }
            }
        });
    }

    /// One-off: spools saved before cards could be dragged keep the order they had, fullest first.
    fn order_unordered_spools(&mut self) {
        if !self.spools.iter().any(|s| s.library_order.is_none()) {
            return;
        }
        self.batch(|s| {
            let mut next = s.next_library_order();
            let mut unordered: Vec<usize> = (0..s.spools.len()).filter(|&i| s.spools[i].library_order.is_none()).collect();
            unordered.sort_by(|&a, &b| s.spools[b].remaining_grams.total_cmp(&s.spools[a].remaining_grams));
            for i in unordered {
                s.spools[i].library_order = Some(next);
                next += 1;
            }
        });
    }

    fn next_library_order(&self) -> i64 {
        self.spools.iter().filter_map(|s| s.library_order).max().unwrap_or(-1) + 1
    }

    fn next_spool_number(&self) -> i64 {
        self.settings.next_spool_number.max(1)
    }

    // MARK: - Remaining grams

    /// Runs `changes` on spools/history with one recomputation of the remaining grams at the end.
    /// Every mutation of spools/history goes through here.
    fn batch(&mut self, changes: impl FnOnce(&mut Self)) {
        changes(self);
        self.refresh_remaining_grams();
        self.dirty.spools = true;
        self.dirty.history = true;
        self.touch_data();
    }

    pub fn low_stock_threshold(&self) -> f64 {
        self.settings.low_stock_threshold
    }

    /// Recomputes every spool's remaining grams from its baseline and its prints. A spool reaching
    /// 0 g is archived automatically; if grams come back and the app archived it, it is restored.
    fn refresh_remaining_grams(&mut self) {
        let charged = match &self.import_index {
            Some(index) => index.charged.clone(),
            None => self.charged_grams_by_spool(),
        };
        let threshold = self.low_stock_threshold();
        let mut overflow = HashMap::new();
        let mut running_low = vec![];
        for sp in &mut self.spools {
            let before = sp.remaining_grams;
            let unclamped = sp.baseline_grams - charged.get(&sp.id).copied().unwrap_or(0.0);
            if unclamped <= -1.0 {
                overflow.insert(sp.id, -unclamped);
            }
            let after = unclamped.max(0.0).min(sp.capacity_grams);
            sp.remaining_grams = after;
            if before >= threshold && after < threshold && !sp.is_archived {
                running_low.push(sp.clone());
            }
            if !FilamentSpool::is_empty_grams(before) && FilamentSpool::is_empty_grams(after) && !sp.is_archived {
                sp.is_archived = true;
                sp.archived_automatically = true;
            } else if FilamentSpool::is_empty_grams(before)
                && !FilamentSpool::is_empty_grams(after)
                && sp.is_archived
                && sp.archived_automatically
            {
                sp.is_archived = false;
                sp.archived_automatically = false;
            }
        }
        self.overflow_grams = overflow;
        // Only real changes notify: not the recomputation at launch.
        if self.low_stock_active && self.settings.low_stock_alerts {
            for spool in running_low {
                let same: Vec<&FilamentSpool> =
                    self.spools.iter().filter(|s| s.id != spool.id && !s.is_archived && s.match_key() == spool.match_key()).collect();
                let other_grams = same.iter().map(|s| s.remaining_grams).sum();
                let other_count = same.len();
                self.events.push(StoreEvent::LowStock { spool, other_grams, other_count });
            }
        }
    }

    /// Grams each spool has been charged by its prints since its baseline.
    fn charged_grams_by_spool(&self) -> HashMap<Id, f64> {
        let by_id: HashMap<Id, &FilamentSpool> = self.spools.iter().map(|s| (s.id, s)).collect();
        let mut charged: HashMap<Id, f64> = HashMap::new();
        for e in &self.history {
            let Some(id) = e.assigned_spool_id else { continue };
            let Some(spool) = by_id.get(&id) else { continue };
            if self.predates_baseline(e.date, spool) {
                continue;
            }
            *charged.entry(id).or_default() += e.charged_grams();
        }
        // Overflow moved to the spool that supplied it: charged there, credited to the other one.
        let mut credits: HashMap<Id, f64> = HashMap::new();
        for spool in &self.spools {
            for t in &spool.received_overflow {
                if !self.predates_baseline(t.date, spool) {
                    *charged.entry(spool.id).or_default() += t.grams;
                }
                if let Some(source) = by_id.get(&t.from_spool_id) {
                    if !self.predates_baseline(t.date, source) {
                        *credits.entry(source.id).or_default() += t.grams;
                    }
                }
            }
        }
        // A credit only cancels an excess: it never gives a spool grams it did not hold.
        for (id, credit) in credits {
            let Some(source) = by_id.get(&id) else { continue };
            let current = charged.get(&id).copied().unwrap_or(0.0);
            let excess = (current - source.baseline_grams).max(0.0);
            charged.insert(id, current - credit.min(excess));
        }
        charged
    }

    /// Overflow grams received from other spools and given to them, ignoring weigh-ins.
    fn overflow_transfers(&self, spool_id: Id) -> (f64, f64) {
        let received =
            self.spools.iter().find(|s| s.id == spool_id).map(|s| s.received_overflow.iter().map(|t| t.grams).sum()).unwrap_or(0.0);
        let given = self.spools.iter().flat_map(|s| &s.received_overflow).filter(|t| t.from_spool_id == spool_id).map(|t| t.grams).sum();
        (received, given)
    }

    /// true if the print is charged to a spool that still exists (archived ones included).
    pub fn is_assignment_valid(&self, e: &PrintHistoryEntry) -> bool {
        e.assigned_spool_id.is_some_and(|id| self.spools.iter().any(|s| s.id == id))
    }

    /// true if a print (or transfer) dated `date` is already included in the spool's last weigh-in.
    /// A new spool added full (e.g. 1000 of 1000 g) was not weighed: prints assigned to it by hand
    /// are charged even if dated earlier. Dates compare at whole seconds; a print in the very
    /// second of the weigh-in counts as included in it.
    pub fn predates_baseline(&self, date: Date, spool: &FilamentSpool) -> bool {
        let baseline = saved_precision(spool.baseline_date);
        let unweighed_full = baseline <= saved_precision(spool.date_added) && spool.baseline_grams >= spool.capacity_grams;
        !unweighed_full && saved_precision(date) <= baseline
    }

    /// Remaining grams worked out from the history alone, ignoring any weigh-in.
    pub fn calculated_remaining_grams(&self, spool_id: Id) -> Option<f64> {
        let spool = self.spools.iter().find(|s| s.id == spool_id)?;
        let (received, given) = self.overflow_transfers(spool_id);
        let charged: f64 = self.history.iter().filter(|e| e.assigned_spool_id == Some(spool_id)).map(|e| e.charged_grams()).sum::<f64>()
            + received
            - given;
        Some((spool.initial_grams - charged).max(0.0).min(spool.capacity_grams))
    }

    /// For an empty spool: grams not accounted for by its successful prints (lost to failed prints,
    /// purges, tests…). None while the spool still has filament.
    pub fn grams_lost_to_failures(&self, spool: &FilamentSpool) -> Option<f64> {
        if !spool.is_empty() {
            return None;
        }
        let successful: f64 = self
            .history
            .iter()
            .filter(|e| {
                e.assigned_spool_id == Some(spool.id)
                    && !e.excluded_from_stock
                    && matches!(e.outcome, PrintOutcome::Completed | PrintOutcome::Unknown)
            })
            .map(|e| e.grams_used)
            .sum();
        let (received, given) = self.overflow_transfers(spool.id);
        Some((spool.initial_grams - (successful - given + received)).max(0.0))
    }

    // MARK: - Automatic matching

    /// Spool to charge a print to: among the active spools with the same material (see
    /// `same_material`) and color that were already in the library when the print happened, the
    /// preferred one if any, otherwise the most consumed in proportion to its size. Falls back to
    /// similar colors of the same material, then of the same base material.
    fn best_spool_index(&self, e: &PrintHistoryEntry) -> Option<usize> {
        if !e.has_known_filament() {
            return None;
        }
        let entry_date = saved_precision(e.date);
        let available: Vec<usize> = (0..self.spools.len())
            .filter(|&i| !self.spools[i].is_archived && saved_precision(self.spools[i].date_added) < entry_date)
            .collect();
        let color = e.color.trim().to_uppercase();
        let exact: Vec<usize> = available
            .iter()
            .copied()
            .filter(|&i| same_material(&self.spools[i].material, &e.material) && self.spools[i].color.trim().to_uppercase() == color)
            .collect();
        if !exact.is_empty() {
            return self.preferred_or_most_consumed(&exact);
        }
        let refs: Vec<&FilamentSpool> = available.iter().map(|&i| &self.spools[i]).collect();
        let similar_ids: HashSet<Id> = similar_spools(&e.material, &e.color, &refs).into_iter().map(|s| s.id).collect();
        let similar: Vec<usize> = available.iter().copied().filter(|&i| similar_ids.contains(&self.spools[i].id)).collect();
        if similar.is_empty() {
            return None;
        }
        let same: Vec<usize> = similar.iter().copied().filter(|&i| same_material(&self.spools[i].material, &e.material)).collect();
        self.preferred_or_most_consumed(if same.is_empty() { &similar } else { &same })
    }

    fn preferred_or_most_consumed(&self, candidates: &[usize]) -> Option<usize> {
        if let Some(&p) = candidates.iter().find(|&&i| self.spools[i].is_preferred) {
            return Some(p);
        }
        let mut best: Option<usize> = None;
        for &i in candidates {
            // Ties keep the first candidate.
            if best.is_none_or(|b| self.spools[i].consumed_fraction() > self.spools[b].consumed_fraction()) {
                best = Some(i);
            }
        }
        best
    }

    fn make_import_index(&self) -> ImportIndex {
        let mut positions = HashMap::new();
        let mut local_positions = vec![];
        for (p, e) in self.history.iter().enumerate() {
            positions.insert(e.source_id.clone(), p);
            if e.source == HistorySource::Local3mf {
                local_positions.push(p);
            }
        }
        ImportIndex { positions, local_positions, charged: self.charged_grams_by_spool() }
    }

    fn update_import_charge(&mut self, old: Option<&PrintHistoryEntry>, new: &PrintHistoryEntry) {
        if self.import_index.is_none() {
            return;
        }
        let charge = |s: &Store, e: &PrintHistoryEntry| -> Option<(Id, f64)> {
            let id = e.assigned_spool_id?;
            let spool = s.spools.iter().find(|x| x.id == id)?;
            (!s.predates_baseline(e.date, spool)).then(|| (id, e.charged_grams()))
        };
        let minus = old.and_then(|o| charge(self, o));
        let plus = charge(self, new);
        if let Some(index) = &mut self.import_index {
            if let Some((id, g)) = minus {
                *index.charged.entry(id).or_default() -= g;
            }
            if let Some((id, g)) = plus {
                *index.charged.entry(id).or_default() += g;
            }
        }
    }

    /// Adds a print to the history (or updates it if already imported) and matches it to a spool.
    fn register(&mut self, entry: PrintHistoryEntry) {
        // Deduplication uses only the source id: the title can be renamed by the user.
        let existing = match &self.import_index {
            Some(index) => index.positions.get(&entry.source_id).copied(),
            None => self.history.iter().position(|e| e.source_id == entry.source_id),
        };
        if let Some(existing) = existing {
            self.update_existing_entry(existing, entry);
            return;
        }
        let mut new_entry = entry;
        new_entry.assigned_spool_id = self.best_spool_index(&new_entry).map(|i| self.spools[i].id);
        if new_entry.source == HistorySource::Local3mf && self.history.iter().any(|c| is_same_print(&new_entry, c)) {
            new_entry.excluded_from_stock = true;
        }
        self.history.push(new_entry.clone());
        let pos = self.history.len() - 1;
        if let Some(index) = &mut self.import_index {
            index.positions.insert(new_entry.source_id.clone(), pos);
            if new_entry.source == HistorySource::Local3mf {
                index.local_positions.push(pos);
            }
        }
        self.update_import_charge(None, &new_entry);
        if new_entry.source == HistorySource::BambuCloud {
            let candidates: Vec<usize> = match &self.import_index {
                Some(index) => index.local_positions.clone(),
                None => (0..self.history.len()).collect(),
            };
            for i in candidates {
                if !self.history[i].excluded_from_stock && is_same_print(&self.history[i], &new_entry) {
                    let before = self.history[i].clone();
                    self.history[i].excluded_from_stock = true;
                    let after = self.history[i].clone();
                    self.update_import_charge(Some(&before), &after);
                }
            }
        }
        // Refresh right away so the next print of the same import sees the updated grams.
        self.refresh_remaining_grams();
    }

    /// Updates an already imported print when an import brings different data. What the user
    /// typed by hand is never overwritten.
    fn update_existing_entry(&mut self, idx: usize, fresh: PrintHistoryEntry) {
        let existing = self.history[idx].clone();
        let mut updated = existing.clone();
        if fresh.has_known_filament() && !existing.filament_edited_manually {
            updated.material = fresh.material.clone();
            updated.color = fresh.color.clone();
        }
        if !existing.grams_edited_manually {
            updated.grams_used = fresh.grams_used;
        }
        // Opening and saving a local project again without re-slicing must not move the print
        // after a later weigh-in: only a new slice moves the date.
        let same_slice = fresh.source == HistorySource::Local3mf
            && (existing.grams_edited_manually || fresh.grams_used == existing.grams_used)
            && (existing.filament_edited_manually || (fresh.material == existing.material && fresh.color == existing.color));
        if !same_slice {
            updated.date = fresh.date;
        }
        updated.start_date = fresh.start_date.or(existing.start_date);
        if !fresh.device.is_empty() {
            updated.device = fresh.device.clone();
        }
        if existing.outcome_edited_manually {
            updated.synced_outcome = Some(fresh.outcome);
        } else {
            updated.outcome = fresh.outcome;
        }
        updated.cover_url = fresh.cover_url.clone().or(existing.cover_url.clone());
        // Once a print has a spool only the user moves it. The one automatic match after import is
        // for a print that arrived without filament info and is now described.
        if existing.assigned_spool_id.is_none() && !existing.has_known_filament() && updated.has_known_filament() {
            updated.assigned_spool_id = self.best_spool_index(&updated).map(|i| self.spools[i].id);
        }
        if updated == existing {
            return;
        }
        self.history[idx] = updated.clone();
        self.update_import_charge(Some(&existing), &updated);
        self.refresh_remaining_grams();
    }

    /// Retries automatic matching for every print without a valid spool. Returns how many were assigned.
    pub fn reassign_automatically(&mut self) -> usize {
        let mut assigned = 0;
        self.undoable(msg!("automatic assignment"), None, true, |s| {
            s.batch(|s| {
                for idx in 0..s.history.len() {
                    if s.is_assignment_valid(&s.history[idx]) {
                        continue;
                    }
                    s.history[idx].assigned_spool_id = None;
                    let Some(si) = s.best_spool_index(&s.history[idx]) else { continue };
                    s.history[idx].assigned_spool_id = Some(s.spools[si].id);
                    s.history[idx].unassigned_from_deleted_spool_id = None;
                    assigned += 1;
                    s.refresh_remaining_grams();
                }
            });
        });
        self.flush();
        assigned
    }

    // MARK: - Imports

    /// Prints read from ONE local .3mf project (folder watcher or manual import).
    pub fn register_local_prints(&mut self, entries: Vec<PrintHistoryEntry>) {
        self.batch(|s| {
            if let Some(first) = entries.first() {
                let base = PrintHistoryEntry::base_source_id(&first.source_id).to_string();
                s.adopt_existing_local_entries(&base, &entries);
                s.rename_entry_if_filament_count_changed(&base, entries.len());
                // One file is ONE print: entries of filaments it no longer uses would stay charged.
                let current: HashSet<&str> = entries.iter().map(|e| e.source_id.as_str()).collect();
                s.history.retain(|e| {
                    !(e.source == HistorySource::Local3mf
                        && PrintHistoryEntry::base_source_id(&e.source_id) == base
                        && !current.contains(e.source_id.as_str()))
                });
            }
            for e in entries {
                s.register(e);
            }
        });
        self.flush();
    }

    /// An entry saved under another identity is the same print when it has the bare file name
    /// (older builds), or its path no longer exists and the weight is the same (project moved).
    fn adopt_existing_local_entries(&mut self, base: &str, entries: &[PrintHistoryEntry]) {
        let has_separator = base.contains('/') || base.contains('\\');
        if !has_separator || self.history.iter().any(|e| PrintHistoryEntry::base_source_id(&e.source_id) == base) {
            return;
        }
        let file_name = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string();
        let name = file_name(base);
        let total: f64 = entries.iter().map(|e| e.grams_used).sum();
        let mut candidates: Vec<(String, Vec<usize>)> = vec![];
        for (i, e) in self.history.iter().enumerate() {
            if e.source != HistorySource::Local3mf {
                continue;
            }
            let candidate = PrintHistoryEntry::base_source_id(&e.source_id).to_string();
            if file_name(&candidate) == name {
                match candidates.iter_mut().find(|(c, _)| *c == candidate) {
                    Some((_, v)) => v.push(i),
                    None => candidates.push((candidate, vec![i])),
                }
            }
        }
        let adopted = candidates.into_iter().find(|(candidate, indices)| {
            if !candidate.contains('/') && !candidate.contains('\\') {
                return true;
            }
            if Path::new(candidate).exists() {
                return false;
            }
            (indices.iter().map(|&i| self.history[i].grams_used).sum::<f64>() - total).abs() < 0.01
        });
        if let Some((key, indices)) = adopted {
            for i in indices {
                let suffix = self.history[i].source_id[key.len()..].to_string();
                self.history[i].source_id = format!("{base}{suffix}");
            }
        }
    }

    fn source_ids(base: &str, count: usize) -> Vec<String> {
        if count > 1 {
            (0..count).map(|i| format!("{base}#{i}")).collect()
        } else {
            vec![base.to_string()]
        }
    }

    /// When a print goes from one filament to several (or back), its first entry changes name
    /// ("<base>" ↔ "<base>#0"): rename it instead of creating a second one.
    fn rename_entry_if_filament_count_changed(&mut self, base: &str, count: usize) {
        if count == 0 {
            return;
        }
        let first_id = if count > 1 { format!("{base}#0") } else { base.to_string() };
        let previous_id = if count > 1 { base.to_string() } else { format!("{base}#0") };
        if let Some(index) = &mut self.import_index {
            if index.positions.contains_key(&first_id) {
                return;
            }
            let Some(idx) = index.positions.remove(&previous_id) else { return };
            index.positions.insert(first_id.clone(), idx);
            self.history[idx].source_id = first_id;
            return;
        }
        if self.history.iter().any(|e| e.source_id == first_id) {
            return;
        }
        if let Some(idx) = self.history.iter().position(|e| e.source_id == previous_id) {
            self.history[idx].source_id = first_id;
        }
    }

    /// A single .3mf chosen by the user (entries read by importer::read_entries).
    pub fn import_manual(&mut self, entries: Vec<PrintHistoryEntry>, file_name: &str) -> ManualImportResult {
        let ids: HashSet<String> = entries.iter().map(|e| e.source_id.clone()).collect();
        let count = entries.len();
        self.undoable(msg!("import of {}", file_name), None, true, |s| s.register_local_prints(entries));
        let matches = self
            .history
            .iter()
            .filter(|l| ids.contains(&l.source_id) && l.excluded_from_stock)
            .filter_map(|l| {
                let cloud = self.history.iter().find(|c| is_same_print(l, c))?;
                Some(CloudMatch { local_id: l.id, cloud_name: cloud.object_name.clone(), cloud_date: cloud.date })
            })
            .collect();
        self.flush();
        ManualImportResult { entry_count: count, cloud_matches: matches }
    }

    /// Imports a whole cloud history in one go and marks the sync as done.
    pub fn import_cloud_history(&mut self, tasks: Vec<RemoteTask>) {
        self.import_cloud_tasks(tasks);
        self.finish_cloud_sync(None);
    }

    /// A cloud sync went through to the end: from now on syncs are incremental. Must not be
    /// called after a partial sync, or the cutoff would skip the pages never downloaded.
    pub fn finish_cloud_sync(&mut self, total: Option<i64>) {
        self.settings.last_cloud_sync = Some(time::now());
        self.dirty.settings = true;
        self.check_cloud_total(total);
        self.flush();
    }

    /// Imports tasks downloaded from Bambu Cloud (one page of a sync, or all of it) for good:
    /// they stay here after the cloud drops them. Only adds: a stored task is left as it is
    /// unless it was still printing. Does not mark the sync as done: see `finish_cloud_sync`.
    pub fn import_cloud_tasks(&mut self, tasks: Vec<RemoteTask>) {
        let prints_before = self.print_count();
        let cover_files = self.saved_cover_files();
        self.batch(|s| {
            s.import_index = Some(s.make_import_index());
            let mut cloud_ids_by_base: HashMap<String, Vec<String>> = HashMap::new();
            for e in &s.history {
                if e.source == HistorySource::BambuCloud {
                    cloud_ids_by_base
                        .entry(PrintHistoryEntry::base_source_id(&e.source_id).to_string())
                        .or_default()
                        .push(e.source_id.clone());
                }
            }
            for task in tasks {
                if task.filaments.is_empty() {
                    continue;
                }
                let base = format!("cloud-task-{}", task.id);
                if cloud_ids_by_base.get(&base).is_some_and(|v| !v.is_empty()) && !s.is_still_running(&base) {
                    continue;
                }
                let cover_url = cover_files.get(&task.id).map(|p| file_url(p));
                let source_ids = Self::source_ids(&base, task.filaments.len());
                s.rename_entry_if_filament_count_changed(&base, task.filaments.len());
                let current: HashSet<&String> = source_ids.iter().collect();
                let stale: HashSet<String> =
                    cloud_ids_by_base.get(&base).map(|v| v.iter().filter(|x| !current.contains(x)).cloned().collect()).unwrap_or_default();
                if !stale.is_empty() {
                    let before = s.history.len();
                    s.history.retain(|e| !stale.contains(&e.source_id));
                    if s.history.len() != before {
                        s.import_index = Some(s.make_import_index());
                    }
                }
                for (f, sid) in task.filaments.iter().zip(source_ids) {
                    let mut e = PrintHistoryEntry::new(task.design_title.clone(), f.grams, task.end.unwrap_or(task.start), sid);
                    e.material = f.material.clone().unwrap_or_else(|| UNKNOWN_FILAMENT.into());
                    e.color = f.color.clone().unwrap_or_else(|| UNKNOWN_FILAMENT.into());
                    e.source = HistorySource::BambuCloud;
                    e.device = task.device_name.clone();
                    e.cover_url = cover_url.clone();
                    e.outcome = task.outcome;
                    e.start_date = Some(task.start);
                    s.register(e);
                }
            }
            s.import_index = None; // batch now recomputes the grams from scratch
        });
        let prints_after = self.print_count();
        if prints_after < prints_before {
            self.events.push(StoreEvent::LocalPrintsLost { before: prints_before, after: prints_after });
        }
        self.flush();
    }

    /// Number of prints (not entries).
    pub fn print_count(&self) -> usize {
        self.history.iter().map(|e| e.print_id()).collect::<HashSet<_>>().len()
    }

    fn is_still_running(&self, base: &str) -> bool {
        self.history.iter().any(|e| {
            e.source == HistorySource::BambuCloud && PrintHistoryEntry::base_source_id(&e.source_id) == base && e.is_running_in_cloud()
        })
    }

    /// Compares how many prints Bambu Cloud has with the previous sync.
    pub fn check_cloud_total(&mut self, total: Option<i64>) {
        let Some(total) = total else { return };
        if let Some(previous) = self.settings.last_cloud_task_total {
            if previous - total >= CLOUD_SHRINK_ALERT_THRESHOLD {
                self.events.push(StoreEvent::CloudShrank { previous, now: total, stored: self.print_count() });
            }
        }
        self.settings.last_cloud_task_total = Some(total);
        self.settings_changed();
    }

    /// Syncs before the paging fix stopped after the first 50 prints (Bambu ignores the `after`
    /// cursor) yet counted as complete: the next sync goes through the whole history once more.
    fn redo_sync_after_paging_fix(&mut self) {
        if self.settings.cloud_paging_fixed {
            return;
        }
        self.settings.cloud_paging_fixed = true;
        self.settings.last_cloud_sync = None;
        self.dirty.settings = true;
    }

    /// Changes which cloud prints are imported. When it reaches further back than before, the
    /// next sync is a full one so the older prints come in too.
    pub fn set_history_import(&mut self, choice: HistoryImport) {
        let old = self.settings.history_import;
        let wider = match (old, choice) {
            (_, HistoryImport::Nothing) => false,
            (HistoryImport::Nothing, _) => true,
            (HistoryImport::Since(a), HistoryImport::Since(b)) => b < a,
            (HistoryImport::Since(_), HistoryImport::Everything) => true,
            (HistoryImport::Everything, _) => false,
        };
        self.settings.history_import = choice;
        if wider {
            self.settings.last_cloud_sync = None;
        }
        self.settings_changed();
    }

    /// Where the next sync stops going back: the incremental cutoff or the import floor,
    /// whichever is later. None = the whole history.
    pub fn sync_since(&self) -> Option<Date> {
        match (self.incremental_sync_cutoff(), self.settings.history_import.floor()) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    /// Forgets the sync progress (e.g. the account was disconnected).
    pub fn reset_cloud_sync_state(&mut self) {
        self.settings.last_cloud_sync = None;
        self.settings.last_cloud_task_total = None;
        self.settings_changed();
    }

    /// Start of the newest cloud print stored, minus a safety margin: only prints after it are
    /// downloaded. Never later than the start of a print that was still running. None = everything.
    pub fn incremental_sync_cutoff(&self) -> Option<Date> {
        self.settings.last_cloud_sync?;
        let cloud = || self.history.iter().filter(|e| e.source == HistorySource::BambuCloud);
        let newest = cloud().map(|e| e.start_date.unwrap_or(e.date)).max()?;
        let mut cutoff = newest - chrono::Duration::seconds(SYNC_SAFETY_MARGIN);
        let limit = time::now() - chrono::Duration::seconds(IN_PROGRESS_REFETCH_WINDOW);
        if let Some(oldest) =
            cloud().filter(|e| e.is_running_in_cloud()).map(|e| e.start_date.unwrap_or(e.date)).filter(|d| *d > limit).min()
        {
            cutoff = cutoff.min(oldest - chrono::Duration::seconds(60));
        }
        Some(cutoff)
    }

    /// Covers on disk by task id (.png, or .jpg from older builds).
    pub fn saved_cover_files(&self) -> HashMap<String, PathBuf> {
        let mut files: Vec<PathBuf> =
            std::fs::read_dir(self.covers_dir()).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        // .png after .jpg, so it wins.
        files.sort_by_key(|p| std::cmp::Reverse(p.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default()));
        let mut result = HashMap::new();
        for f in files {
            let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if ext == "png" || ext == "jpg" {
                if let Some(stem) = f.file_stem() {
                    result.insert(stem.to_string_lossy().to_string(), f.clone());
                }
            }
        }
        result
    }

    /// Ids of the tasks whose cover is already on disk: the sync skips downloading them.
    pub fn cached_cover_task_ids(&self) -> HashSet<String> {
        self.saved_cover_files().into_keys().collect()
    }

    /// Resizes and saves a downloaded cover (safe off the main thread). False if it failed.
    pub fn save_cover(task_id: &str, data: &[u8], folder: &Path) -> bool {
        let bytes = resized_cover(data);
        write_atomic(&folder.join(format!("{task_id}.png")), &bytes).is_ok()
    }

    /// Points the cloud prints of these tasks at their cover, saved since they were imported.
    pub fn attach_covers(&mut self, task_ids: &[String]) {
        let files = self.saved_cover_files();
        let urls: HashMap<String, String> =
            task_ids.iter().filter_map(|id| files.get(id).map(|p| (format!("cloud-task-{id}"), file_url(p)))).collect();
        let mut changed = false;
        for e in self.history.iter_mut().filter(|e| e.source == HistorySource::BambuCloud && e.cover_url.is_none()) {
            if let Some(url) = urls.get(PrintHistoryEntry::base_source_id(&e.source_id)) {
                e.cover_url = Some(url.clone());
                changed = true;
            }
        }
        if changed {
            self.dirty.history = true;
            self.touch_data();
        }
    }

    // MARK: - Spools

    pub fn add_spool(
        &mut self,
        material: String,
        color: String,
        brand: String,
        remaining: f64,
        capacity: f64,
        price: Option<f64>,
        order_date: Date,
    ) -> FilamentSpool {
        let capacity = capacity.max(0.0);
        let remaining = remaining.max(0.0).min(capacity);
        let number = self.next_spool_number();
        let mut spool = FilamentSpool::new(material, color, brand, remaining, capacity, number);
        spool.price = price.map(|p| p.max(0.0));
        spool.order_date = order_date;
        spool.library_order = Some(self.next_library_order());
        // Added already finished: archived, and back among the active ones if weighed with grams.
        if FilamentSpool::is_empty_grams(remaining) {
            spool.is_archived = true;
            spool.archived_automatically = true;
        }
        self.settings.next_spool_number = number + 1;
        self.dirty.settings = true;
        let added = spool.clone();
        self.undoable(msg!("new spool #{}", number), None, true, |s| s.batch(|s| s.spools.push(added)));
        self.flush();
        spool
    }

    /// Edits a spool. `weighed_grams` is a weigh-in: the new value becomes the baseline and only
    /// later prints are subtracted. `restore_calculated` drops every weigh-in instead.
    #[allow(clippy::too_many_arguments)]
    pub fn update_spool(
        &mut self,
        id: Id,
        material: String,
        color: String,
        brand: String,
        price: Option<f64>,
        order_date: Date,
        weighed_grams: Option<f64>,
        restore_calculated: bool,
    ) {
        let Some(i) = self.spools.iter().position(|s| s.id == id) else { return };
        let number = self.spools[i].number;
        self.undoable(msg!("edit of spool #{}", number), None, true, |s| {
            s.batch(|s| {
                let sp = &mut s.spools[i];
                sp.material = material;
                sp.color = color;
                sp.brand = brand;
                sp.price = price.map(|p| p.max(0.0));
                sp.order_date = order_date;
                let key = s.spools[i].match_key();
                if s.spools[i].is_preferred && s.spools.iter().any(|o| o.id != id && o.is_preferred && o.match_key() == key) {
                    s.spools[i].is_preferred = false;
                }
                let sp = &mut s.spools[i];
                if restore_calculated {
                    sp.baseline_grams = sp.initial_grams;
                    sp.baseline_date = distant_past();
                } else if let Some(w) = weighed_grams {
                    sp.baseline_grams = w.max(0.0).min(sp.capacity_grams);
                    sp.baseline_date = time::now();
                }
            });
        });
        self.flush();
    }

    fn spool(&self, id: Id) -> Option<&FilamentSpool> {
        self.spools.iter().find(|s| s.id == id)
    }

    pub fn set_spool_material(&mut self, id: Id, material: &str) {
        let clean = material.trim().to_string();
        let Some(sp) = self.spool(id).cloned() else { return };
        if clean.is_empty() || sp.material == clean {
            return;
        }
        self.update_spool(id, clean, sp.color, sp.brand, sp.price, sp.order_date, None, false);
    }

    pub fn set_spool_brand(&mut self, id: Id, brand: &str) {
        let clean = brand.trim().to_string();
        let Some(sp) = self.spool(id).cloned() else { return };
        if sp.brand == clean {
            return;
        }
        self.update_spool(id, sp.material, sp.color, clean, sp.price, sp.order_date, None, false);
    }

    /// Weigh-in typed directly on a spool card. A value that matches what is shown changes nothing.
    pub fn weigh_spool(&mut self, id: Id, grams: f64) {
        let Some(sp) = self.spool(id).cloned() else { return };
        if (grams - sp.remaining_grams).abs() < 0.5 {
            return;
        }
        self.update_spool(id, sp.material, sp.color, sp.brand, sp.price, sp.order_date, Some(grams), false);
    }

    /// Marks the spool as preferred for its material/color (clearing the others), or clears it.
    pub fn toggle_preferred(&mut self, id: Id) {
        let Some(idx) = self.spools.iter().position(|s| s.id == id) else { return };
        let key = self.spools[idx].match_key();
        let was = self.spools[idx].is_preferred;
        let number = self.spools[idx].number;
        self.undoable(msg!("favorite #{}", number), None, true, |s| {
            s.batch(|s| {
                for sp in &mut s.spools {
                    if sp.match_key() == key {
                        sp.is_preferred = false;
                    }
                }
                s.spools[idx].is_preferred = !was;
            })
        });
        self.flush();
    }

    pub fn archive_spool(&mut self, id: Id) {
        self.set_archived(id, true);
    }

    pub fn unarchive_spool(&mut self, id: Id) {
        self.set_archived(id, false);
    }

    fn set_archived(&mut self, id: Id, archived: bool) {
        let Some(idx) = self.spools.iter().position(|s| s.id == id) else { return };
        let n = self.spools[idx].number;
        let label = if archived { msg!("archiving #{}", n) } else { msg!("restore from archive #{}", n) };
        self.undoable(label, None, true, |s| {
            s.batch(|s| {
                s.spools[idx].is_archived = archived;
                s.spools[idx].archived_automatically = false;
            })
        });
        self.flush();
    }

    /// Excess still to be looked at. None = nothing to show.
    pub fn visible_overflow(&self, spool: &FilamentSpool) -> Option<f64> {
        let excess = *self.overflow_grams.get(&spool.id)?;
        if let Some(d) = spool.dismissed_overflow_grams {
            if excess < d + 1.0 {
                return None;
            }
        }
        Some(excess)
    }

    pub fn dismiss_overflow(&mut self, spool_id: Id) {
        let Some(idx) = self.spools.iter().position(|s| s.id == spool_id) else { return };
        let Some(&excess) = self.overflow_grams.get(&spool_id) else { return };
        let n = self.spools[idx].number;
        self.undoable(msg!("warning dismissed #{}", n), None, true, |s| s.batch(|s| s.spools[idx].dismissed_overflow_grams = Some(excess)));
        self.flush();
    }

    /// Spools that can take another spool's excess: active ones, same filament first.
    pub fn overflow_targets(&self, spool_id: Id) -> Vec<FilamentSpool> {
        let Some(source) = self.spool(spool_id) else { return vec![] };
        let key = source.match_key();
        let mut targets: Vec<FilamentSpool> = self.spools.iter().filter(|s| s.id != spool_id && !s.is_archived).cloned().collect();
        targets.sort_by(|a, b| {
            let (x, y) = (a.match_key() == key, b.match_key() == key);
            y.cmp(&x).then(a.number.cmp(&b.number))
        });
        targets
    }

    /// The print was finished with `target`, so the excess of `source` is charged to it instead.
    pub fn assign_overflow(&mut self, source_id: Id, target_id: Id) {
        if source_id == target_id {
            return;
        }
        let Some(&excess) = self.overflow_grams.get(&source_id) else { return };
        let Some(source) = self.spool(source_id).cloned() else { return };
        let Some(target) = self.spools.iter().position(|s| s.id == target_id) else { return };
        let last_print = self
            .history
            .iter()
            .filter(|e| e.assigned_spool_id == Some(source_id) && e.charged_grams() > 0.0 && !self.predates_baseline(e.date, &source))
            .map(|e| e.date)
            .max()
            .unwrap_or_else(time::now);
        let label = msg!("{} g from #{} to #{}", excess.round() as i64, source.number, self.spools[target].number);
        self.undoable(label, None, true, |s| {
            s.batch(|s| {
                s.spools[target].received_overflow.push(OverflowTransfer {
                    id: Id::new(),
                    from_spool_id: source_id,
                    grams: excess,
                    date: last_print,
                });
                if let Some(si) = s.spools.iter().position(|x| x.id == source_id) {
                    s.spools[si].dismissed_overflow_grams = None;
                }
            })
        });
        self.flush();
    }

    pub fn remove_overflow_transfer(&mut self, transfer_id: Id, spool_id: Id) {
        let Some(idx) = self.spools.iter().position(|s| s.id == spool_id) else { return };
        if !self.spools[idx].received_overflow.iter().any(|t| t.id == transfer_id) {
            return;
        }
        let n = self.spools[idx].number;
        self.undoable(msg!("received grams removed from #{}", n), None, true, |s| {
            s.batch(|s| s.spools[idx].received_overflow.retain(|t| t.id != transfer_id))
        });
        self.flush();
    }

    /// Takes a spool out of its stack, or puts it back.
    pub fn set_spool_stacked(&mut self, id: Id, stacked: bool) {
        let Some(idx) = self.spools.iter().position(|s| s.id == id) else { return };
        if self.spools[idx].is_unstacked != stacked {
            return;
        }
        let n = self.spools[idx].number;
        let label = if stacked { msg!("put back in stack #{}", n) } else { msg!("taken out of stack #{}", n) };
        self.undoable(label, None, true, |s| s.batch(|s| s.spools[idx].is_unstacked = !stacked));
        self.flush();
    }

    /// New order of some spools (the cards of one Library section, first to last). They take the
    /// positions they already hold, so the other sections are not affected.
    pub fn reorder_library(&mut self, ordered: &[Id]) {
        let mut positions: Vec<i64> = self.spools.iter().filter(|s| ordered.contains(&s.id)).filter_map(|s| s.library_order).collect();
        positions.sort();
        if positions.len() != ordered.len() {
            return;
        }
        let ordered = ordered.to_vec();
        self.undoable(msg!("spool order"), None, true, |s| {
            s.batch(|s| {
                for (id, pos) in ordered.iter().zip(positions) {
                    if let Some(sp) = s.spools.iter_mut().find(|x| x.id == *id) {
                        sp.library_order = Some(pos);
                    }
                }
            })
        });
        self.flush();
    }

    /// Deletes a spool and un-assigns its prints: they wait in "Unassigned prints".
    pub fn delete_spool(&mut self, id: Id) {
        let Some(spool) = self.spool(id).cloned() else { return };
        self.undoable(msg!("deletion of #{}", spool.number), None, true, |s| {
            s.batch(|s| {
                s.deleted_spools.insert(0, DeletedSpool { id: Id::new(), spool: spool.clone(), deletion_date: time::now() });
                s.spools.retain(|x| x.id != id);
                for e in &mut s.history {
                    if e.assigned_spool_id == Some(id) {
                        e.assigned_spool_id = None;
                        e.unassigned_from_deleted_spool_id = Some(id);
                    }
                }
            })
        });
        self.flush();
    }

    /// Puts a deleted spool back, with the prints still waiting to be reassigned.
    pub fn restore_deleted_spool(&mut self, trash_id: Id) {
        let Some(ti) = self.deleted_spools.iter().position(|d| d.id == trash_id) else { return };
        let spool = self.deleted_spools[ti].spool.clone();
        self.undoable(msg!("restore #{}", spool.number), None, true, |s| {
            s.deleted_spools.remove(ti);
            s.batch(|s| {
                if !s.spools.iter().any(|x| x.id == spool.id) {
                    s.spools.push(spool.clone());
                }
                for e in &mut s.history {
                    if e.assigned_spool_id.is_none() && e.unassigned_from_deleted_spool_id == Some(spool.id) {
                        e.assigned_spool_id = Some(spool.id);
                        e.unassigned_from_deleted_spool_id = None;
                    }
                }
            })
        });
        self.flush();
    }

    /// Prints left without a spool by delete_spool and not reassigned yet, newest first.
    pub fn prints_from_deleted_spools(&self) -> Vec<&PrintHistoryEntry> {
        let mut v: Vec<&PrintHistoryEntry> =
            self.history.iter().filter(|e| e.unassigned_from_deleted_spool_id.is_some() && e.assigned_spool_id.is_none()).collect();
        v.sort_by(|a, b| b.date.cmp(&a.date));
        v
    }

    pub fn deleted_spool(&self, id: Id) -> Option<&FilamentSpool> {
        self.deleted_spools.iter().find(|d| d.spool.id == id).map(|d| &d.spool)
    }

    pub fn empty_trash(&mut self) {
        self.undoable(msg!("emptying the trash"), None, true, |s| s.deleted_spools.clear());
        self.flush();
    }

    // MARK: - History entries

    pub fn rename_entry(&mut self, entry_id: Id, title: &str) {
        let clean = title.trim().to_string();
        let Some(entry) = self.history.iter().find(|e| e.id == entry_id) else { return };
        if clean.is_empty() || entry.object_name == clean {
            return;
        }
        // Every entry of the print (one per filament), or it would be split in two.
        let pid = entry.print_id();
        self.undoable(msg!("print title"), None, true, |s| {
            s.batch(|s| {
                for e in &mut s.history {
                    if e.print_id() == pid {
                        e.object_name = clean.clone();
                    }
                }
            })
        });
        self.flush();
    }

    /// Charges a print to a specific spool.
    pub fn assign_spool(&mut self, spool_id: Id, entry_id: Id) {
        let Some(e) = self.history.iter().position(|x| x.id == entry_id) else { return };
        let Some(si) = self.spools.iter().position(|x| x.id == spool_id) else { return };
        if self.history[e].assigned_spool_id == Some(spool_id) {
            return;
        }
        let n = self.spools[si].number;
        self.undoable(msg!("assigned to #{}", n), None, true, |s| {
            s.batch(|s| {
                let (mat, col) = (s.spools[si].material.clone(), s.spools[si].color.clone());
                let h = &mut s.history[e];
                h.assigned_spool_id = Some(spool_id);
                h.manually_assigned_at = Some(time::now());
                h.unassigned_from_deleted_spool_id = None;
                // Fill in the filament only when it was unknown.
                if h.material == UNKNOWN_FILAMENT {
                    h.material = mat;
                }
                if h.color == UNKNOWN_FILAMENT {
                    h.color = col;
                }
            })
        });
        self.flush();
    }

    /// Moves several prints to one spool as a single undoable step.
    pub fn assign_spool_to_entries(&mut self, spool_id: Id, entry_ids: &[Id]) {
        let Some(n) = self.spool(spool_id).map(|s| s.number) else { return };
        let ids = entry_ids.to_vec();
        self.undoable(msg!("{} prints moved to #{}", ids.len(), n), None, true, |s| {
            s.batch(|s| {
                for id in ids {
                    s.assign_spool(spool_id, id);
                }
            })
        });
        self.flush();
    }

    /// Planned grams typed by hand. Syncs never overwrite them again.
    pub fn set_planned_grams(&mut self, entry_id: Id, grams: f64) {
        let Some(idx) = self.history.iter().position(|e| e.id == entry_id) else { return };
        if grams < 0.0 || (self.history[idx].grams_used - grams).abs() < 0.05 {
            return;
        }
        self.undoable(msg!("print grams"), None, true, |s| {
            s.batch(|s| {
                s.history[idx].grams_used = grams;
                s.history[idx].grams_edited_manually = true;
            })
        });
        self.flush();
    }

    /// Material and/or color typed by hand. Empty values and non-hex colors are ignored.
    pub fn set_filament(&mut self, entry_id: Id, material: Option<&str>, color: Option<&str>) {
        let Some(idx) = self.history.iter().position(|e| e.id == entry_id) else { return };
        let new_material = material.map(|m| m.trim().to_string()).unwrap_or_else(|| self.history[idx].material.clone());
        let mut new_color = self.history[idx].color.clone();
        if let Some(c) = color {
            let n = color::normalized(c.trim());
            if color::is_hex_color(&n) {
                new_color = n;
            }
        }
        if new_material.is_empty() || (new_material == self.history[idx].material && new_color == self.history[idx].color) {
            return;
        }
        self.undoable(msg!("print filament"), None, true, |s| {
            s.batch(|s| {
                s.history[idx].material = new_material;
                s.history[idx].color = new_color;
                s.history[idx].filament_edited_manually = true;
                // A spool the user picked stays. One matched automatically is picked again if it is
                // no longer the print's material and color (PLA → PLA Matte leaves the PLA spool).
                let e = &s.history[idx];
                let fits = e
                    .assigned_spool_id
                    .and_then(|id| s.spools.iter().find(|sp| sp.id == id))
                    .is_some_and(|sp| same_material(&sp.material, &e.material) && sp.color.trim().eq_ignore_ascii_case(e.color.trim()));
                let picked_by_user = e.manually_assigned_at.is_some() && s.is_assignment_valid(e);
                if !picked_by_user && !fits {
                    if let Some(si) = s.best_spool_index(&s.history[idx]) {
                        s.history[idx].assigned_spool_id = Some(s.spools[si].id);
                        s.history[idx].unassigned_from_deleted_spool_id = None;
                    }
                }
            })
        });
        self.flush();
    }

    fn indices_of_same_print(&self, entry_id: Id) -> Vec<usize> {
        let Some(e) = self.history.iter().find(|x| x.id == entry_id) else { return vec![] };
        let pid = e.print_id();
        (0..self.history.len()).filter(|&i| self.history[i].print_id() == pid).collect()
    }

    /// Manual outcome correction (every filament of the print).
    pub fn correct_outcome(&mut self, entry_id: Id, outcome: PrintOutcome) {
        let indices = self.indices_of_same_print(entry_id);
        if indices.is_empty() {
            return;
        }
        self.undoable(msg!("print outcome"), None, true, |s| {
            s.batch(|s| {
                for i in indices {
                    let h = &mut s.history[i];
                    if !h.outcome_edited_manually {
                        h.synced_outcome = Some(h.outcome);
                    }
                    h.outcome = outcome;
                    h.outcome_edited_manually = true;
                }
            })
        });
        self.flush();
    }

    /// Drops a manual correction: the outcome goes back to the one reported by the imports.
    pub fn reset_outcome(&mut self, entry_id: Id) {
        let indices: Vec<usize> =
            self.indices_of_same_print(entry_id).into_iter().filter(|&i| self.history[i].outcome_edited_manually).collect();
        if indices.is_empty() {
            return;
        }
        self.undoable(msg!("print outcome"), None, true, |s| {
            s.batch(|s| {
                for i in indices {
                    let h = &mut s.history[i];
                    if let Some(synced) = h.synced_outcome {
                        h.outcome = synced;
                    }
                    h.synced_outcome = None;
                    h.outcome_edited_manually = false;
                }
            })
        });
        self.flush();
    }

    /// Grams actually used by a failed print (None = unknown, charged as 0). Called as the user
    /// types: one edit of the field is one undo step.
    pub fn set_wasted_grams(&mut self, entry_id: Id, grams: Option<f64>) {
        let Some(idx) = self.history.iter().position(|e| e.id == entry_id) else { return };
        self.undoable(msg!("wasted grams"), Some(format!("wasted-{entry_id}")), false, |s| {
            s.batch(|s| s.history[idx].wasted_grams = grams.map(|g| g.max(0.0)))
        });
        self.flush();
    }

    pub fn set_excluded_from_stock(&mut self, entry_ids: &[Id], excluded: bool) {
        let ids: HashSet<Id> = entry_ids.iter().copied().collect();
        let label = if excluded { msg!("excluded from the count") } else { msg!("included in the count") };
        self.undoable(label, None, true, |s| {
            s.batch(|s| {
                for e in &mut s.history {
                    if ids.contains(&e.id) {
                        e.excluded_from_stock = excluded;
                    }
                }
            })
        });
        self.flush();
    }

    // MARK: - Undo

    /// Runs a manual change and records how to revert it. Nested calls are recorded as the single
    /// outer step. `announce: false` is for changes made keystroke by keystroke.
    fn undoable(&mut self, label: Msg, coalesce: Option<String>, announce: bool, change: impl FnOnce(&mut Self)) {
        if self.recording_undo {
            change(self);
            return;
        }
        self.recording_undo = true;
        let (sb, hb, tb, qb, pb) =
            (self.spools.clone(), self.history.clone(), self.deleted_spools.clone(), self.queue.clone(), self.projects.clone());
        change(self);
        self.recording_undo = false;
        let mut step = UndoStep {
            label: label.clone(),
            coalesce_key: coalesce.clone(),
            date: Instant::now(),
            spools: undo::changes(&sb, &self.spools),
            history: undo::changes(&hb, &self.history),
            deleted_spools: undo::changes(&tb, &self.deleted_spools),
            queue: undo::changes(&qb, &self.queue),
            projects: undo::changes(&pb, &self.projects),
        };
        self.mark_step_dirty(&step);
        if step.is_empty() {
            return;
        }
        self.redo_stack.clear();
        if let (Some(key), Some(last)) = (&coalesce, self.undo_stack.last()) {
            if last.coalesce_key.as_ref() == Some(key) && step.date.duration_since(last.date) <= COALESCE_WINDOW {
                let last = self.undo_stack.pop().unwrap();
                step.spools = undo::merged(&last.spools, &step.spools);
                step.history = undo::merged(&last.history, &step.history);
                step.deleted_spools = undo::merged(&last.deleted_spools, &step.deleted_spools);
                step.queue = undo::merged(&last.queue, &step.queue);
                step.projects = undo::merged(&last.projects, &step.projects);
                if step.is_empty() {
                    return;
                }
            }
        }
        self.undo_stack.push(step);
        if self.undo_stack.len() > MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        if announce {
            self.notice = Some((Notice::Done(label), Instant::now()));
        }
    }

    fn mark_step_dirty(&mut self, step: &UndoStep) {
        if !step.spools.is_empty() || !step.history.is_empty() {
            self.dirty.spools = true;
            self.dirty.history = true;
            self.touch_data();
        }
        if !step.deleted_spools.is_empty() {
            self.dirty.trash = true;
            self.touch_data();
        }
        if !step.queue.is_empty() {
            self.dirty.queue = true;
        }
        if !step.projects.is_empty() {
            self.touch_projects();
        }
    }

    pub fn undo_label(&self) -> Option<&Msg> {
        self.undo_stack.last().map(|s| &s.label)
    }

    pub fn redo_label(&self) -> Option<&Msg> {
        self.redo_stack.last().map(|s| &s.label)
    }

    pub fn undo(&mut self) {
        let Some(step) = self.undo_stack.pop() else { return };
        self.apply(&step, true);
        self.notice = Some((Notice::Undone(step.label.clone()), Instant::now()));
        self.redo_stack.push(step);
        self.flush();
    }

    pub fn redo(&mut self) {
        let Some(step) = self.redo_stack.pop() else { return };
        self.apply(&step, false);
        self.notice = Some((Notice::Done(step.label.clone()), Instant::now()));
        self.undo_stack.push(step);
        self.flush();
    }

    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    fn clear_undo_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.notice = None;
    }

    fn apply(&mut self, step: &UndoStep, reverting: bool) {
        self.batch(|s| {
            undo::applying(&step.spools, &mut s.spools, reverting);
            undo::applying(&step.history, &mut s.history, reverting);
            // A spool that goes away cannot leave prints pointing at it.
            let removed: HashSet<Id> =
                step.spools.iter().filter(|c| if reverting { c.before.is_none() } else { c.after.is_none() }).map(|c| c.id).collect();
            for e in &mut s.history {
                if e.assigned_spool_id.is_some_and(|id| removed.contains(&id)) {
                    e.assigned_spool_id = None;
                }
            }
        });
        undo::applying(&step.deleted_spools, &mut self.deleted_spools, reverting);
        undo::applying(&step.queue, &mut self.queue, reverting);
        undo::applying(&step.projects, &mut self.projects, reverting);
        self.mark_step_dirty(step);
        self.update_spool_numbering(&step.spools, reverting);
    }

    /// Undoing the creation of the latest spool frees its number; redoing it takes it again.
    fn update_spool_numbering(&mut self, changes: &[Change], reverting: bool) {
        for c in changes.iter().filter(|c| c.before.is_none()) {
            let Some(number) = c.after.as_ref().and_then(|v| v.get("numero")).and_then(Value::as_i64) else { continue };
            if !reverting {
                self.settings.next_spool_number = self.next_spool_number().max(number + 1);
            } else if number == self.next_spool_number() - 1
                && !self.spools.iter().chain(self.deleted_spools.iter().map(|d| &d.spool)).any(|s| s.number == number)
            {
                self.settings.next_spool_number = number;
            }
            self.dirty.settings = true;
        }
    }

    // MARK: - Queue

    pub fn add_queue_item(&mut self, name: &str, note: &str) {
        let order = self.queue.iter().map(|q| q.sort_order).max().unwrap_or(0) + 1;
        let item = PrintQueueItem::new(name.to_string(), note.to_string(), order);
        self.undoable(msg!("added to the queue"), None, true, |s| s.queue.push(item));
        self.flush();
    }

    pub fn delete_queue_item(&mut self, id: Id) {
        self.undoable(msg!("removed from the queue"), None, true, |s| s.queue.retain(|q| q.id != id));
        self.flush();
    }

    pub fn delete_completed_queue_items(&mut self) {
        self.undoable(msg!("completed items cleared"), None, true, |s| s.queue.retain(|q| !q.is_completed));
        self.flush();
    }

    /// Marks an item as printed, or puts it back in the queue (at the end).
    pub fn set_queue_item_completed(&mut self, id: Id, completed: bool) {
        let Some(idx) = self.queue.iter().position(|q| q.id == id) else { return };
        let max = self.queue.iter().map(|q| q.sort_order).max().unwrap_or(0);
        let label = if completed { msg!("print completed") } else { msg!("back in the queue") };
        self.undoable(label, None, true, |s| {
            s.queue[idx].is_completed = completed;
            if !completed {
                s.queue[idx].sort_order = max + 1;
            }
        });
        self.flush();
    }

    /// New order of the pending items (ids from first to last).
    pub fn reorder_queue(&mut self, ordered: &[Id]) {
        let ordered = ordered.to_vec();
        self.undoable(msg!("queue order"), None, true, |s| {
            for (pos, id) in ordered.iter().enumerate() {
                if let Some(q) = s.queue.iter_mut().find(|q| q.id == *id) {
                    q.sort_order = pos as i64;
                }
            }
        });
        self.flush();
    }

    /// Text edits as the user types: one edit of a field is one undo step.
    pub fn set_queue_item_text(&mut self, id: Id, name: Option<&str>, note: Option<&str>) {
        let Some(idx) = self.queue.iter().position(|q| q.id == id) else { return };
        let field = if name.is_some() { "name" } else { "note" };
        self.undoable(msg!("queue text"), Some(format!("queue-{id}-{field}")), false, |s| {
            if let Some(n) = name {
                s.queue[idx].name = n.to_string();
            }
            if let Some(n) = note {
                s.queue[idx].note = n.to_string();
            }
        });
        self.flush();
    }

    // MARK: - Backup restore

    /// Replaces all the data with a backup ZIP and returns the safety copy of the previous data.
    /// The whole backup is read and checked before anything is touched.
    pub fn restore_backup(&mut self, zip_path: &Path, sync_in_progress: bool) -> Result<PathBuf, crate::backup::RestoreError> {
        let contents = crate::backup::read_backup(zip_path, sync_in_progress)?;
        let safety = crate::backup::safety_copy(self)?;
        let covers = self.covers_dir();
        if let Ok(read) = std::fs::read_dir(&covers) {
            for f in read.flatten() {
                let _ = std::fs::remove_file(f.path());
            }
        }
        for (name, data) in &contents.covers {
            write_atomic(&covers.join(name), data).map_err(|e| crate::backup::RestoreError::Io(e.to_string()))?;
        }
        let mut history = contents.history;
        // Cover links are absolute paths: point them at this computer's covers folder.
        for e in &mut history {
            let Some(link) = &e.cover_url else { continue };
            let name = path_from_file_url(link).and_then(|p| p.file_name().map(|n| n.to_os_string()));
            e.cover_url = name.map(|n| covers.join(n)).filter(|p| p.exists()).map(|p| file_url(&p));
        }
        self.low_stock_active = false;
        self.clear_undo_history();
        self.unreadable_files.clear();
        self.partially_read_files.clear();
        let highest = contents.spools.iter().map(|s| s.number).chain(contents.trash.iter().map(|d| d.spool.number)).max().unwrap_or(0);
        if self.next_spool_number() <= highest {
            self.settings.next_spool_number = highest + 1;
        }
        self.batch(|s| {
            s.spools = contents.spools;
            s.history = history;
        });
        self.deleted_spools = contents.trash;
        self.queue = contents.queue;
        self.projects = contents.projects;
        self.dirty.trash = true;
        self.dirty.queue = true;
        self.touch_projects();
        self.run_migrations();
        self.low_stock_active = true;
        // Prints made after the backup was taken: the next sync downloads the whole history.
        self.settings.last_cloud_sync = None;
        self.settings.last_cloud_task_total = None;
        self.dirty.settings = true;
        self.flush();
        Ok(safety)
    }

    // MARK: - Money

    /// What a print cost (None without a spool or a price).
    pub fn cost_of(&self, e: &PrintHistoryEntry) -> Option<f64> {
        self.costing_spool(e).and_then(|s| e.cost_with(s))
    }

    /// Spool whose price costs the print: its spool or, once deleted, the one it came from.
    pub fn costing_spool(&self, e: &PrintHistoryEntry) -> Option<&FilamentSpool> {
        let id = e.costing_spool_id()?;
        self.spool(id).or_else(|| self.deleted_spool(id))
    }

    // MARK: - Projects

    pub(crate) fn projects_from_gridfinity(sel: GridfinitySelection) -> Vec<PrintProject> {
        let mut p = PrintProject::new("Gridfinity".into());
        p.detects_gridfinity = true;
        p.included_groups = sel.included;
        p.excluded_groups = sel.excluded;
        p.extras = sel.extras;
        vec![p]
    }

    fn rules_include(&self, e: &PrintHistoryEntry, p: &PrintProject) -> bool {
        if !p.detects_gridfinity && p.included_groups.is_empty() && p.excluded_groups.is_empty() {
            return false;
        }
        let (key, gridfinity) = self.title_info(&e.object_name);
        if p.excluded_groups.contains(&key) {
            return false;
        }
        if p.included_groups.contains(&key) {
            return true;
        }
        p.detects_gridfinity && gridfinity
    }

    pub(crate) fn title_info(&self, title: &str) -> (String, bool) {
        let mut caches = self.caches.borrow_mut();
        if let Some(v) = caches.titles.get(title) {
            return v.clone();
        }
        let v = (grouping::key(title), grouping::looks_like_gridfinity(&grouping::base_name(title)));
        caches.titles.insert(title.to_string(), v.clone());
        v
    }

    /// The prints of a project, by print id.
    pub fn member_prints(&self, p: &PrintProject) -> HashSet<String> {
        {
            let mut caches = self.caches.borrow_mut();
            if caches.members_version != (self.data_version, self.projects_version) {
                caches.members_version = (self.data_version, self.projects_version);
                caches.members.clear();
            }
            if let Some(m) = caches.members.get(&p.id) {
                return m.clone();
            }
        }
        let mut removed = HashSet::new();
        let mut members = HashSet::new();
        for e in &self.history {
            if p.removed_prints.contains(&e.id) {
                removed.insert(e.print_id());
            } else if p.added_prints.contains(&e.id) || self.rules_include(e, p) {
                members.insert(e.print_id());
            }
        }
        let result: HashSet<String> = members.difference(&removed).cloned().collect();
        self.caches.borrow_mut().members.insert(p.id, result.clone());
        result
    }

    pub fn create_project(&mut self, name: &str) -> Id {
        let p = PrintProject::new(name.to_string());
        let id = p.id;
        self.undoable(msg!("new project"), None, true, |s| s.projects.push(p));
        self.flush();
        id
    }

    pub fn rename_project(&mut self, id: Id, name: &str) {
        let Some(i) = self.projects.iter().position(|p| p.id == id) else { return };
        if self.projects[i].name == name {
            return;
        }
        let name = name.to_string();
        self.undoable(msg!("project name"), Some(format!("project-name-{id}")), false, |s| s.projects[i].name = name);
        self.flush();
    }

    pub fn delete_project(&mut self, id: Id) {
        let Some(p) = self.projects.iter().find(|p| p.id == id) else { return };
        let name = p.name.clone();
        self.undoable(msg!("deletion of {}", name), None, true, |s| s.projects.retain(|p| p.id != id));
        self.flush();
    }

    /// Puts prints in a project or takes them out, as one undo step.
    pub fn set_prints(&mut self, print_ids: &HashSet<String>, included: bool, project_id: Id) {
        let Some(i) = self.projects.iter().position(|p| p.id == project_id) else { return };
        let mut project = self.projects[i].clone();
        for e in self.history.iter().filter(|e| print_ids.contains(&e.print_id())) {
            project.added_prints.remove(&e.id);
            project.removed_prints.remove(&e.id);
            // Only what differs from the rules is saved.
            if included != self.rules_include(e, &project) {
                if included {
                    project.added_prints.insert(e.id);
                } else {
                    project.removed_prints.insert(e.id);
                }
            }
        }
        if project == self.projects[i] {
            return;
        }
        let label = if included { msg!("added to {}", project.name) } else { msg!("removed from {}", project.name) };
        self.undoable(label, None, true, |s| s.projects[i] = project);
        self.flush();
    }

    pub fn add_project_extra(&mut self, id: Id, name: &str, cost: f64) {
        let name = name.trim().to_string();
        let Some(i) = self.projects.iter().position(|p| p.id == id) else { return };
        if name.is_empty() || cost <= 0.0 {
            return;
        }
        self.undoable(msg!("cost added to the project"), None, true, |s| s.projects[i].extras.push(ProjectExtra::new(name, cost)));
        self.flush();
    }

    pub fn update_project_extra(&mut self, id: Id, extra_id: Id, name: Option<&str>, cost: Option<f64>) {
        let Some(i) = self.projects.iter().position(|p| p.id == id) else { return };
        let Some(x) = self.projects[i].extras.iter().position(|e| e.id == extra_id) else { return };
        let name = name.map(|n| n.trim().to_string());
        if name.as_deref() == Some("") || cost.unwrap_or(1.0) <= 0.0 {
            return;
        }
        let mut extra = self.projects[i].extras[x].clone();
        if let Some(n) = name {
            extra.name = n;
        }
        if let Some(c) = cost {
            extra.cost = c;
        }
        if extra == self.projects[i].extras[x] {
            return;
        }
        self.undoable(msg!("cost added to the project"), None, true, |s| s.projects[i].extras[x] = extra);
        self.flush();
    }

    pub fn delete_project_extra(&mut self, id: Id, extra_id: Id) {
        let Some(i) = self.projects.iter().position(|p| p.id == id) else { return };
        self.undoable(msg!("project cost deleted"), None, true, |s| s.projects[i].extras.retain(|e| e.id != extra_id));
        self.flush();
    }

    /// Used by tests and the backup module.
    pub(crate) fn all_lists_json(&self) -> Vec<(&'static str, Vec<u8>)> {
        vec![
            (QUEUE_FILE, serde_json::to_vec_pretty(&self.queue).unwrap_or_default()),
            (SPOOLS_FILE, serde_json::to_vec_pretty(&self.spools).unwrap_or_default()),
            (HISTORY_FILE, serde_json::to_vec_pretty(&self.history).unwrap_or_default()),
            (TRASH_FILE, serde_json::to_vec_pretty(&self.deleted_spools).unwrap_or_default()),
            (PROJECTS_FILE, serde_json::to_vec_pretty(&self.projects).unwrap_or_default()),
        ]
    }

    /// The groups a print title belongs to and the members map, exposed for the UI.
    pub fn group_key(&self, title: &str) -> String {
        self.title_info(title).0
    }

    /// Ids of every spool (active and deleted), for lookups.
    pub fn spools_by_id(&self) -> HashMap<Id, &FilamentSpool> {
        let mut m: HashMap<Id, &FilamentSpool> = HashMap::new();
        for d in &self.deleted_spools {
            m.insert(d.spool.id, &d.spool);
        }
        for s in &self.spools {
            m.insert(s.id, s);
        }
        m
    }
}

/// A print sliced on this computer and sent through the cloud shows up twice (local .3mf + cloud
/// task). Same filament, dates within 48 h, and a matching name or (almost) the same weight.
fn is_same_print(local: &PrintHistoryEntry, cloud: &PrintHistoryEntry) -> bool {
    if local.source != HistorySource::Local3mf
        || cloud.source != HistorySource::BambuCloud
        || !local.has_known_filament()
        || local.match_key() != cloud.match_key()
        || (local.date - cloud.date).num_seconds().abs() > 48 * 60 * 60
    {
        return false;
    }
    let l = local.object_name.trim().to_lowercase();
    let c = cloud.object_name.trim().to_lowercase();
    let same_name = !l.is_empty() && !c.is_empty() && (l.contains(&c) || c.contains(&l));
    let similar_weight = (local.grams_used - cloud.grams_used).abs() <= (cloud.grams_used * 0.03).max(1.0);
    same_name || similar_weight
}

/// Resizes keeping the aspect ratio and re-encodes as PNG. Returns the original data if decoding fails.
fn resized_cover(data: &[u8]) -> Vec<u8> {
    let Ok(img) = image::load_from_memory(data) else { return data.to_vec() };
    let img = if img.width().max(img.height()) > MAX_COVER_SIDE { img.thumbnail(MAX_COVER_SIDE, MAX_COVER_SIDE) } else { img };
    let mut out = std::io::Cursor::new(Vec::new());
    match img.write_to(&mut out, image::ImageFormat::Png) {
        Ok(()) => out.into_inner(),
        Err(_) => data.to_vec(),
    }
}
