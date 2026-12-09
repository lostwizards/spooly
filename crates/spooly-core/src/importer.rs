//! Reads the filament used by a .3mf project sliced in Bambu Studio (or OrcaSlicer), and watches a
//! folder for new or changed projects.
//!
//! A .3mf is a ZIP archive. The filament data is in "Metadata/slice_info.config" (XML), with one
//! <plate> per sliced plate, each with <filament ... used_g="..."> tags.
//!
//! The file is written at SLICING time, so it does not say whether (or how many times) the
//! project was printed: one file = one print; re-slicing the same file updates that print.

use crate::color;
use crate::model::{PrintHistoryEntry, UNKNOWN_FILAMENT};
use crate::time::{self, Date};
use quick_xml::events::Event;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug, PartialEq)]
pub struct SliceInfoItem {
    pub plate: i64,
    pub material: String,
    pub color: String,
    pub grams: f64,
}

/// Every <filament> with used_g > 0, tagged with the plate it belongs to.
pub fn parse_slice_info(xml: &str) -> Option<Vec<SliceInfoItem>> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut items = vec![];
    let mut plates_seen = 0;
    let mut current_plate = 1;
    let mut inside_plate = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let attrs: HashMap<String, String> =
                    e.attributes().flatten().map(|a| (a.key.as_ref().to_string(), a.value.to_string())).collect();
                match e.name().as_ref() {
                    "plate" => {
                        plates_seen += 1;
                        current_plate = plates_seen;
                        inside_plate = true;
                    }
                    "metadata" if inside_plate && attrs.get("key").map(String::as_str) == Some("index") => {
                        if let Some(i) = attrs.get("value").and_then(|v| v.trim().parse().ok()) {
                            current_plate = i;
                        }
                    }
                    "filament" => {
                        let grams: f64 = attrs.get("used_g").and_then(|v| v.trim().parse().ok()).unwrap_or(0.0);
                        if grams > 0.0 {
                            items.push(SliceInfoItem {
                                plate: current_plate,
                                material: crate::filament_ids::resolve_material(
                                    attrs.get("tray_info_idx").map(String::as_str),
                                    attrs.get("type").cloned(),
                                )
                                .unwrap_or_else(|| UNKNOWN_FILAMENT.into()),
                                color: color::normalized(attrs.get("color").map(String::as_str).unwrap_or(UNKNOWN_FILAMENT)),
                                grams,
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                if e.name().as_ref() == "plate" {
                    inside_plate = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    Some(items)
}

/// One file out of a ZIP archive held in memory.
pub fn extract_from_zip(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut file = archive.by_name(name).ok()?;
    // slice_info.config is a few KB: refuse absurd sizes from a corrupt header.
    if file.size() > 64 * 1024 * 1024 {
        return None;
    }
    let mut out = Vec::with_capacity(file.size() as usize);
    file.read_to_end(&mut out).ok()?;
    Some(out)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// History entries for a .3mf: one per filament per plate. None if the file cannot be read.
/// The source id is the full path, plus "#<index>" when there is more than one entry.
pub fn read_entries(path: &Path) -> Option<Vec<PrintHistoryEntry>> {
    let bytes = std::fs::read(path).ok()?;
    let xml = extract_from_zip(&bytes, "Metadata/slice_info.config")?;
    let items = parse_slice_info(&String::from_utf8_lossy(&xml))?;
    let project = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let full = full.to_string_lossy().to_string();
    let date: Date = modified(path).map(|m| time::saved_precision(m.into())).unwrap_or_else(time::now);
    let mut plates: Vec<i64> = items.iter().map(|i| i.plate).collect();
    plates.sort();
    plates.dedup();
    let multiple_plates = plates.len() > 1;
    let count = items.len();
    Some(
        items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                // A plate's name is user-visible data, kept as the original build wrote it
                // ("piatto" = plate), so the same print keeps the same title.
                let name = if multiple_plates { format!("{project} – piatto {}", item.plate) } else { project.clone() };
                let source = if count > 1 { format!("{full}#{index}") } else { full.clone() };
                let mut e = PrintHistoryEntry::new(name, item.grams, date, source);
                e.material = item.material;
                e.color = item.color;
                e
            })
            .collect(),
    )
}

/// Watches a folder by polling it: cross-platform, and a half-written .3mf (still being saved by
/// the slicer) simply fails to read and is picked up at the next pass.
pub struct FolderWatcher {
    stop: Arc<AtomicBool>,
    pub folder: PathBuf,
    pub readable: bool,
}

impl FolderWatcher {
    /// Sends the entries of every new or changed .3mf (the ones already there too).
    pub fn start(folder: PathBuf, sender: Sender<Vec<PrintHistoryEntry>>, wake: impl Fn() + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let readable = std::fs::read_dir(&folder).is_ok();
        let flag = stop.clone();
        let dir = folder.clone();
        std::thread::Builder::new()
            .name("spooly-folder-watcher".into())
            .spawn(move || {
                let mut imported: HashMap<PathBuf, SystemTime> = HashMap::new();
                while !flag.load(Ordering::Relaxed) {
                    if let Ok(read) = std::fs::read_dir(&dir) {
                        for entry in read.flatten() {
                            let path = entry.path();
                            let is_3mf = path.extension().map(|e| e.eq_ignore_ascii_case("3mf")).unwrap_or(false);
                            if !is_3mf {
                                continue;
                            }
                            let Some(m) = modified(&path) else { continue };
                            if imported.get(&path) == Some(&m) {
                                continue;
                            }
                            if let Some(entries) = read_entries(&path) {
                                imported.insert(path, m);
                                if sender.send(entries).is_err() {
                                    return;
                                }
                                wake();
                            }
                        }
                    }
                    for _ in 0..20 {
                        if flag.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
            })
            .ok();
        FolderWatcher { stop, folder, readable }
    }
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_plates_and_filaments() {
        let xml = r##"<?xml version="1.0"?><config>
            <plate><metadata key="index" value="1"/>
              <filament id="1" type="PLA" color="#00AE42FF" used_m="1" used_g="12.5"/>
              <filament id="2" type="PETG" color="#000000" used_g="0"/>
            </plate>
            <plate><metadata key="index" value="3"/>
              <filament id="1" tray_info_idx="GFA01" type="PLA" color="#ffffff" used_g="4"/>
            </plate></config>"##;
        let items = parse_slice_info(xml).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], SliceInfoItem { plate: 1, material: "PLA".into(), color: "#00AE42".into(), grams: 12.5 });
        assert_eq!(items[1].plate, 3);
        assert_eq!(items[1].color, "#FFFFFF");
        assert_eq!(items[1].material, "PLA Matte");
    }

    #[test]
    fn reads_a_3mf_file() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Bracket.3mf");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("Metadata/slice_info.config", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(br##"<config><plate><filament type="PLA" color="#FF0000" used_g="7.5"/></plate></config>"##).unwrap();
        zip.finish().unwrap();
        let entries = read_entries(&path).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].object_name, "Bracket");
        assert_eq!(entries[0].grams_used, 7.5);
        assert!(entries[0].source_id.ends_with("Bracket.3mf"));
    }
}
