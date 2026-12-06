//! Backups: the whole data folder as a ZIP (same layout as the original build's exports, so either
//! build restores the other's), restoring one, and the print history as CSV.

use crate::model::*;
use crate::store::{self, Store};
use crate::time::Date;
use chrono::Local;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum RestoreError {
    /// Not a Spooly backup (no library or history file in it).
    NotABackup,
    /// A file of the backup cannot be read.
    Damaged(String),
    SyncInProgress,
    Io(String),
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestoreError::NotABackup => write!(f, "not a Spooly backup"),
            RestoreError::Damaged(n) => write!(f, "damaged backup ({n})"),
            RestoreError::SyncInProgress => write!(f, "sync in progress"),
            RestoreError::Io(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for RestoreError {}

pub(crate) struct BackupContents {
    pub queue: Vec<PrintQueueItem>,
    pub spools: Vec<FilamentSpool>,
    pub history: Vec<PrintHistoryEntry>,
    pub trash: Vec<DeletedSpool>,
    pub projects: Vec<PrintProject>,
    pub covers: Vec<(String, Vec<u8>)>,
}

/// Reads and checks a whole backup before anything is touched.
pub(crate) fn read_backup(zip_path: &Path, sync_in_progress: bool) -> Result<BackupContents, RestoreError> {
    if sync_in_progress {
        return Err(RestoreError::SyncInProgress);
    }
    let file = std::fs::File::open(zip_path).map_err(|e| RestoreError::Io(e.to_string()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| RestoreError::NotABackup)?;
    let names: Vec<String> = (0..archive.len())
        .filter_map(|i| archive.by_index(i).ok().and_then(|f| f.name().ok().map(|n| n.to_string())))
        .filter(|n| !n.ends_with('/') && !n.starts_with("__MACOSX/"))
        .collect();
    let last = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
    // The ZIP holds the data folder itself ("Spooly/libreria.json"…), whatever its name.
    let anchor =
        names.iter().find(|n| [store::SPOOLS_FILE, store::HISTORY_FILE].contains(&last(n).as_str())).ok_or(RestoreError::NotABackup)?;
    let prefix = anchor[..anchor.len() - last(anchor).len()].to_string();

    let mut read = |name: &str| -> Result<Option<Vec<u8>>, RestoreError> {
        let full = format!("{prefix}{name}");
        if !names.contains(&full) {
            return Ok(None);
        }
        let mut f = archive.by_name(&full).map_err(|_| RestoreError::Damaged(name.to_string()))?;
        let mut out = vec![];
        f.read_to_end(&mut out).map_err(|_| RestoreError::Damaged(name.to_string()))?;
        Ok(Some(out))
    };
    fn decode<T: serde::de::DeserializeOwned>(bytes: Option<Vec<u8>>, name: &str) -> Result<Option<T>, RestoreError> {
        match bytes {
            None => Ok(None),
            Some(b) => serde_json::from_slice(&b).map(Some).map_err(|_| RestoreError::Damaged(name.to_string())),
        }
    }
    let queue = decode(read(store::QUEUE_FILE)?, store::QUEUE_FILE)?.unwrap_or_default();
    let spools = decode(read(store::SPOOLS_FILE)?, store::SPOOLS_FILE)?.unwrap_or_default();
    let history = decode(read(store::HISTORY_FILE)?, store::HISTORY_FILE)?.unwrap_or_default();
    let trash = decode(read(store::TRASH_FILE)?, store::TRASH_FILE)?.unwrap_or_default();
    // A backup made before projects existed has the Gridfinity selection instead.
    let projects = match decode::<Vec<PrintProject>>(read(store::PROJECTS_FILE)?, store::PROJECTS_FILE)? {
        Some(p) => p,
        None => decode::<GridfinitySelection>(read(store::GRIDFINITY_FILE)?, store::GRIDFINITY_FILE)?
            .map(Store::projects_from_gridfinity)
            .unwrap_or_default(),
    };
    let covers_prefix = format!("{prefix}{}/", store::COVERS_FOLDER);
    let mut covers = vec![];
    for n in names.iter().filter(|n| n.starts_with(&covers_prefix)) {
        // Only plain file names: nothing in the archive can write outside the covers folder.
        let name = &n[covers_prefix.len()..];
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.starts_with('.') || name.contains("..") {
            continue;
        }
        let data = read(&format!("{}/{name}", store::COVERS_FOLDER))?.ok_or_else(|| RestoreError::Damaged(n.clone()))?;
        covers.push((name.to_string(), data));
    }
    Ok(BackupContents { queue, spools, history, trash, projects, covers })
}

/// Zips the data folder (JSON files + covers) to `destination`, under a "Spooly/" folder.
pub fn export_zip(store: &Store, destination: &Path) -> std::io::Result<()> {
    let tmp = destination.with_extension("zip-partial");
    {
        let file = std::fs::File::create(&tmp)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let to_io = |e: zip::result::ZipError| std::io::Error::other(e.to_string());
        zip.add_directory("Spooly/", options).map_err(to_io)?;
        for (name, bytes) in store.all_lists_json() {
            zip.start_file(format!("Spooly/{name}"), options).map_err(to_io)?;
            zip.write_all(&bytes)?;
        }
        zip.add_directory(format!("Spooly/{}/", store::COVERS_FOLDER), options).map_err(to_io)?;
        if let Ok(read) = std::fs::read_dir(store.covers_dir()) {
            for f in read.flatten() {
                let path = f.path();
                if !path.is_file() {
                    continue;
                }
                let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
                if name.starts_with('.') {
                    continue;
                }
                zip.start_file(format!("Spooly/{}/{name}", store::COVERS_FOLDER), options).map_err(to_io)?;
                zip.write_all(&std::fs::read(&path)?)?;
            }
        }
        zip.finish().map_err(to_io)?;
    }
    std::fs::rename(tmp, destination)
}

/// Saves the current data before a restore and returns where.
pub(crate) fn safety_copy(store: &Store) -> Result<PathBuf, RestoreError> {
    let dir = store.safety_backups_dir();
    std::fs::create_dir_all(&dir).map_err(|e| RestoreError::Io(e.to_string()))?;
    let stamp = Local::now().format("%Y-%m-%d-%H%M%S");
    let path = dir.join(format!("before-restore-{stamp}.zip"));
    export_zip(store, &path).map_err(|e| RestoreError::Io(e.to_string()))?;
    Ok(path)
}

fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// One row per history entry, newest first. Comma-separated with "." decimals (RFC 4180).
/// `color_name` turns a stored color into its display name.
pub fn history_csv(store: &Store, color_name: impl Fn(&str) -> String) -> String {
    let spools: HashMap<_, _> = store.spools_by_id();
    let header = [
        "date",
        "title",
        "material",
        "color",
        "planned_g",
        "charged_g",
        "outcome",
        "source",
        "printer",
        "spool",
        "spool_brand",
        "cost_eur",
        "excluded",
    ];
    let mut lines = vec![header.join(",")];
    let mut entries: Vec<&PrintHistoryEntry> = store.history.iter().collect();
    entries.sort_by(|a, b| b.date.cmp(&a.date));
    for e in entries {
        let spool = e.costing_spool_id().and_then(|id| spools.get(&id).copied());
        let cost = spool.and_then(|s| e.cost_with(s));
        let local: chrono::DateTime<Local> = Date::from(e.date).with_timezone(&Local);
        let outcome = match e.outcome {
            PrintOutcome::Completed => "completed",
            PrintOutcome::Failed => "failed",
            PrintOutcome::Unknown => "unknown",
            PrintOutcome::InProgress => "in_progress",
        };
        let source = match e.source {
            HistorySource::Local3mf => "local_3mf",
            HistorySource::BambuCloud => "bambu_cloud",
        };
        let fields = [
            local.format("%Y-%m-%d %H:%M:%S").to_string(),
            e.object_name.clone(),
            if e.material == UNKNOWN_FILAMENT { "unknown".into() } else { e.material.clone() },
            if e.color == UNKNOWN_FILAMENT { "unknown".into() } else { color_name(&e.color) },
            format!("{:.2}", e.grams_used),
            format!("{:.2}", e.charged_grams()),
            outcome.into(),
            source.into(),
            e.device.clone(),
            spool.map(|s| format!("#{}", s.number)).unwrap_or_default(),
            spool.map(|s| s.brand.clone()).unwrap_or_default(),
            cost.map(|c| format!("{c:.2}")).unwrap_or_default(),
            if e.excluded_from_stock { "yes".into() } else { "no".into() },
        ];
        lines.push(fields.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(","));
    }
    lines.join("\n") + "\n"
}
