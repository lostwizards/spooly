//! Preferences, saved as settings.json next to the data. The cloud token is NOT here: the app keeps
//! it in the system credential store.

use crate::time::{self, Date};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folder watched for new .3mf projects.
    pub bambu_folder: Option<String>,
    /// Bambu account email.
    pub cloud_email: Option<String>,
    #[serde(with = "time::iso_opt")]
    pub last_cloud_sync: Option<Date>,
    /// How many prints Bambu Cloud said it had at the last sync.
    pub last_cloud_task_total: Option<i64>,
    /// Next progressive number for a new spool: a deleted spool never frees its number.
    pub next_spool_number: i64,
    /// Sync with Bambu Cloud automatically when the app opens.
    pub auto_cloud_sync: bool,
    /// Notify when a spool drops below the threshold.
    pub low_stock_alerts: bool,
    pub low_stock_threshold: f64,
    /// "en", "it", or None for the system language.
    pub language: Option<String>,
    /// Material sections of the Library folded away.
    pub collapsed_sections: Vec<String>,
    pub launch_at_login: bool,
    /// The welcome (privacy, account, printer, tour) was completed or skipped.
    pub onboarding_done: bool,
    /// The printer chosen in the welcome: its name and model ("A1", "P1S"…). Only these two
    /// are kept, never its serial number or access code.
    pub printer_name: Option<String>,
    pub printer_model: Option<String>,
    /// Which Bambu Cloud prints are imported.
    pub history_import: HistoryImport,
    /// The history was synced with offset paging: false for data synced before, when only
    /// the first page came in.
    pub cloud_paging_fixed: bool,
}

/// Which Bambu Cloud prints are imported. Prints already stored are never removed by a change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryImport {
    /// No history from the cloud (the account still lists the printers).
    Nothing,
    /// Prints started from this date on.
    Since(#[serde(with = "time::iso")] Date),
    #[default]
    Everything,
}

impl HistoryImport {
    /// Prints started before this are not downloaded. None: no limit.
    pub fn floor(self) -> Option<Date> {
        match self {
            HistoryImport::Since(d) => Some(d),
            _ => None,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            bambu_folder: None,
            cloud_email: None,
            last_cloud_sync: None,
            last_cloud_task_total: None,
            next_spool_number: 1,
            auto_cloud_sync: true,
            low_stock_alerts: true,
            low_stock_threshold: 100.0,
            language: None,
            collapsed_sections: vec![],
            launch_at_login: false,
            onboarding_done: false,
            printer_name: None,
            printer_model: None,
            history_import: HistoryImport::Everything,
            cloud_paging_fixed: false,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Settings {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::store::write_atomic(path, &serde_json::to_vec_pretty(self).unwrap_or_default())
    }
}
