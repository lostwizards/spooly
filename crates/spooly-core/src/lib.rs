//! Spooly core: the filament library, print history, grams accounting, imports (.3mf files and
//! Bambu Cloud), expenses and backups. No UI: the app crate draws it.

#[macro_use]
pub mod msg;
pub mod backup;
pub mod cloud;
pub mod color;
pub mod filament_ids;
pub mod grouping;
pub mod id;
pub mod importer;
pub mod layout;
pub mod model;
pub mod money;
pub mod settings;
pub mod store;
pub mod time;
pub mod undo;
pub mod update;

pub use id::Id;
pub use model::*;
pub use store::{Store, StoreEvent};

#[cfg(test)]
mod tests;
