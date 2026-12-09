//! Store-level checks: grams accounting, matching, undo, persistence and backups.

use crate::cloud::{RemoteFilament, RemoteTask};
use crate::money::MoneyPeriod;
use crate::store::Store;
use crate::time;
use crate::*;

fn task(id: &str, title: &str, material: &str, color: &str, grams: f64, minutes_ago: i64, outcome: PrintOutcome) -> RemoteTask {
    let start = time::now() - chrono::Duration::minutes(minutes_ago + 30);
    RemoteTask {
        id: id.into(),
        design_title: title.into(),
        device_name: "A1".into(),
        start,
        end: Some(start + chrono::Duration::minutes(30)),
        filaments: vec![RemoteFilament { material: Some(material.into()), color: Some(color.into()), grams }],
        cover_url: None,
        outcome,
    }
}

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path().join("Spooly"));
    (dir, s)
}

fn backdate(s: &mut Store, days: i64) {
    // Spools must exist before the prints they are matched with.
    for sp in &mut s.spools {
        sp.date_added -= chrono::Duration::days(days);
        sp.baseline_date = sp.date_added;
    }
}

#[test]
fn grams_follow_the_history() {
    let (_d, mut s) = store();
    let a = s.add_spool("PLA".into(), "#FFFFFF".into(), "Bambu Lab".into(), 1000.0, 1000.0, Some(20.0), time::now());
    backdate(&mut s, 2);
    s.import_cloud_history(vec![
        task("1", "Benchy", "PLA", "#FFFFFF", 15.0, 60, PrintOutcome::Completed),
        task("2", "Vase", "PLA", "#FFFFFF", 100.0, 30, PrintOutcome::Failed),
        task("3", "Lamp", "PLA", "#FFFFFF", 50.0, 5, PrintOutcome::InProgress),
    ]);
    let sp = s.spools.iter().find(|x| x.id == a.id).unwrap();
    assert_eq!(sp.remaining_grams, 985.0, "failed (no wasted grams) and running prints are not charged");

    let vase = s.history.iter().find(|e| e.object_name == "Vase").unwrap().id;
    s.set_wasted_grams(vase, Some(40.0));
    assert_eq!(s.spools[0].remaining_grams, 945.0);

    // The running print finishes at the next sync.
    s.import_cloud_history(vec![task("3", "Lamp", "PLA", "#FFFFFF", 52.0, 5, PrintOutcome::Completed)]);
    assert_eq!(s.spools[0].remaining_grams, 893.0);

    // A weigh-in becomes the baseline: earlier prints are no longer subtracted.
    s.weigh_spool(a.id, 700.0);
    assert_eq!(s.spools[0].remaining_grams, 700.0);
    assert_eq!(s.calculated_remaining_grams(a.id), Some(893.0));

    // Money: 15 + 40 + 52 g at 0.02 €/g.
    let stats = s.money_stats(MoneyPeriod::All);
    assert!((stats.total - 2.14).abs() < 1e-9, "{}", stats.total);
    assert_eq!(stats.print_count, 3);
    assert_eq!(stats.failed_count, 1);
}

#[test]
fn matching_prefers_and_falls_back_to_similar_colors() {
    let (_d, mut s) = store();
    let red = s.add_spool("PLA Matte".into(), "#C12E1F".into(), "".into(), 1000.0, 1000.0, None, time::now());
    let blue = s.add_spool("PLA".into(), "#0A2989".into(), "".into(), 1000.0, 1000.0, None, time::now());
    backdate(&mut s, 1);
    // The AMS reports its red preset for the matte red spool.
    s.import_cloud_history(vec![task("9", "Clip", "PLA", "#F72323", 10.0, 10, PrintOutcome::Completed)]);
    let e = &s.history[0];
    assert_eq!(e.assigned_spool_id, Some(red.id));
    assert_ne!(e.assigned_spool_id, Some(blue.id));
}

#[test]
fn preset_materials_go_to_spools_of_that_material() {
    let (_d, mut s) = store();
    let plain = s.add_spool("PLA".into(), "#FFFFFF".into(), "Bambu Lab".into(), 100.0, 1000.0, None, time::now());
    let matte = s.add_spool("Matte PLA".into(), "#FFFFFF".into(), "eSUN".into(), 1000.0, 1000.0, None, time::now());
    let cf = s.add_spool("PLA-CF".into(), "#000000".into(), "".into(), 1000.0, 1000.0, None, time::now());
    let black = s.add_spool("PLA".into(), "#000000".into(), "".into(), 1000.0, 1000.0, None, time::now());
    backdate(&mut s, 1);
    s.import_cloud_history(vec![
        // The plain PLA spool is the more consumed one, but the preset says Matte.
        task("1", "Tray", "PLA Matte", "#FFFFFF", 10.0, 40, PrintOutcome::Completed),
        task("2", "Clip", "PLA Basic", "#FFFFFF", 5.0, 30, PrintOutcome::Completed),
        task("3", "Arm", "PLA-CF", "#000000", 5.0, 20, PrintOutcome::Completed),
        task("4", "Knob", "PLA", "#000000", 5.0, 10, PrintOutcome::Completed),
    ]);
    let spool_of = |s: &Store, title: &str| s.history.iter().find(|e| e.object_name == title).unwrap().assigned_spool_id;
    assert_eq!(spool_of(&s, "Tray"), Some(matte.id));
    assert_eq!(spool_of(&s, "Clip"), Some(plain.id));
    assert_eq!(spool_of(&s, "Arm"), Some(cf.id));
    assert_eq!(spool_of(&s, "Knob"), Some(black.id));
}

#[test]
fn a_matte_print_without_a_matte_spool_falls_back_to_plain_pla() {
    let (_d, mut s) = store();
    let plain = s.add_spool("PLA".into(), "#FFFFFF".into(), "".into(), 1000.0, 1000.0, None, time::now());
    let _black_matte = s.add_spool("PLA Matte".into(), "#000000".into(), "".into(), 1000.0, 1000.0, None, time::now());
    backdate(&mut s, 1);
    s.import_cloud_history(vec![task("1", "Tray", "PLA Matte", "#FFFFFF", 10.0, 10, PrintOutcome::Completed)]);
    assert_eq!(s.history[0].assigned_spool_id, Some(plain.id));
}

#[test]
fn editing_the_filament_moves_only_automatic_matches() {
    let (_d, mut s) = store();
    let plain = s.add_spool("PLA".into(), "#FFFFFF".into(), "".into(), 1000.0, 1000.0, None, time::now());
    let matte = s.add_spool("PLA Matte".into(), "#FFFFFF".into(), "".into(), 1000.0, 1000.0, None, time::now());
    backdate(&mut s, 1);
    s.import_cloud_history(vec![
        task("1", "Auto", "PLA", "#FFFFFF", 10.0, 20, PrintOutcome::Completed),
        task("2", "Picked", "PLA", "#FFFFFF", 10.0, 10, PrintOutcome::Completed),
    ]);
    let id_of = |s: &Store, title: &str| s.history.iter().find(|e| e.object_name == title).unwrap().id;
    let spool_of = |s: &Store, title: &str| s.history.iter().find(|e| e.object_name == title).unwrap().assigned_spool_id;
    assert_eq!(spool_of(&s, "Auto"), Some(plain.id));
    // The user moves "Picked" to the matte spool by hand: an edit must not move it back.
    s.assign_spool(matte.id, id_of(&s, "Picked"));
    s.set_filament(id_of(&s, "Auto"), Some("PLA Matte"), None);
    s.set_filament(id_of(&s, "Picked"), Some("PLA Silk"), None);
    assert_eq!(spool_of(&s, "Auto"), Some(matte.id));
    assert_eq!(spool_of(&s, "Picked"), Some(matte.id));
}

#[test]
fn materials_compare_by_meaning() {
    assert!(same_material("PLA Matte", "matte pla"));
    assert!(same_material("PLA Basic", "PLA"));
    assert!(!same_material("PLA", "PLA Matte"));
    assert!(!same_material("PLA", "PLA-CF"));
    assert_eq!(base_material("Matte PLA"), "pla");
    assert_eq!(base_material("PLA+"), "pla");
    assert_eq!(base_material("PLA-CF"), "pla-cf");
    assert_eq!(base_material("TPU 95A"), "tpu");
}

#[test]
fn undo_reverts_only_the_fields_it_changed() {
    let (_d, mut s) = store();
    let sp = s.add_spool("PLA".into(), "#000000".into(), "".into(), 500.0, 1000.0, None, time::now());
    s.set_spool_brand(sp.id, "eSUN");
    s.set_spool_material(sp.id, "PETG");
    assert_eq!(s.spools[0].material, "PETG");
    s.undo();
    assert_eq!(s.spools[0].material, "PLA");
    assert_eq!(s.spools[0].brand, "eSUN");
    s.redo();
    assert_eq!(s.spools[0].material, "PETG");
    // Undoing the creation removes the spool and frees its number.
    s.undo();
    s.undo();
    s.undo();
    assert!(s.spools.is_empty());
    assert_eq!(s.settings.next_spool_number, 1);
}

#[test]
fn deleted_spools_keep_their_prints_waiting() {
    let (_d, mut s) = store();
    let sp = s.add_spool("PLA".into(), "#FFFFFF".into(), "".into(), 1000.0, 1000.0, Some(25.0), time::now());
    backdate(&mut s, 1);
    s.import_cloud_history(vec![task("1", "Box", "PLA", "#FFFFFF", 30.0, 10, PrintOutcome::Completed)]);
    s.delete_spool(sp.id);
    assert_eq!(s.prints_from_deleted_spools().len(), 1);
    // Still costed with the deleted spool's price.
    assert!((s.cost_of(&s.history[0]).unwrap() - 0.75).abs() < 1e-9);
    let trash = s.deleted_spools[0].id;
    s.restore_deleted_spool(trash);
    assert_eq!(s.spools[0].remaining_grams, 970.0);
    assert!(s.prints_from_deleted_spools().is_empty());
}

#[test]
fn data_survives_a_relaunch_and_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("Spooly");
    {
        let mut s = Store::open(data.clone());
        s.add_spool("PETG".into(), "#C12E1F".into(), "Sunlu".into(), 320.0, 1000.0, Some(18.0), time::now());
        s.add_queue_item("Big vase", "https://example.com");
        s.create_project("Home");
    }
    let mut s = Store::open(data.clone());
    assert_eq!(s.spools.len(), 1);
    assert_eq!(s.spools[0].remaining_grams, 320.0);
    assert_eq!(s.queue[0].name, "Big vase");
    assert_eq!(s.projects.len(), 1, "a new install has no projects, only the one created");
    assert_eq!(s.projects[0].name, "Home");

    let zip = dir.path().join("backup.zip");
    backup::export_zip(&s, &zip).unwrap();
    s.add_spool("ABS".into(), "#000000".into(), "".into(), 1000.0, 1000.0, None, time::now());
    let safety = s.restore_backup(&zip, false).unwrap();
    assert!(safety.exists());
    assert_eq!(s.spools.len(), 1);
    assert_eq!(s.spools[0].material, "PETG");
    assert_eq!(s.settings.next_spool_number, 3, "numbers are never reused");
}

#[test]
fn local_duplicate_of_a_cloud_print_is_excluded() {
    let (_d, mut s) = store();
    s.add_spool("PLA".into(), "#FFFFFF".into(), "".into(), 1000.0, 1000.0, None, time::now());
    backdate(&mut s, 3);
    s.import_cloud_history(vec![task("5", "Phone stand", "PLA", "#FFFFFF", 40.0, 120, PrintOutcome::Completed)]);
    let mut local =
        PrintHistoryEntry::new("Phone stand".into(), 40.2, time::now() - chrono::Duration::hours(3), "/p/Phone stand.3mf".into());
    local.material = "PLA".into();
    local.color = "#FFFFFF".into();
    let r = s.import_manual(vec![local], "Phone stand.3mf");
    assert_eq!(r.cloud_matches.len(), 1);
    assert_eq!(s.spools[0].remaining_grams, 960.0);
}

#[test]
fn partial_sync_keeps_the_next_sync_full() {
    let (_d, mut s) = store();
    // First page of a sync that then fails: the prints stay, but the next sync must not stop at them.
    s.import_cloud_tasks(vec![task("8", "Hook", "PLA", "#FFFFFF", 5.0, 10, PrintOutcome::Completed)]);
    assert_eq!(s.print_count(), 1);
    assert!(s.incremental_sync_cutoff().is_none());
    s.finish_cloud_sync(Some(1));
    assert!(s.incremental_sync_cutoff().is_some());
}

#[test]
fn covers_saved_after_the_import_are_attached() {
    let (_d, mut s) = store();
    s.import_cloud_tasks(vec![task("7", "Gear", "PLA", "#FFFFFF", 5.0, 10, PrintOutcome::Completed)]);
    assert!(s.history[0].cover_url.is_none());
    let dir = s.covers_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(4, 4).write_to(&mut png, image::ImageFormat::Png).unwrap();
    assert!(Store::save_cover("7", png.get_ref(), &dir));
    s.attach_covers(&["7".to_string()]);
    assert!(s.history[0].cover_url.as_deref().is_some_and(|u| u.ends_with("7.png")));
}

#[test]
fn gridfinity_project_only_from_old_data() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Store::open(dir.path().join("New")).projects.is_empty(), "a new install has no projects");
    let old = dir.path().join("Old");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join(crate::store::GRIDFINITY_FILE), r#"{"included":[],"excluded":[]}"#).unwrap();
    let s = Store::open(old);
    assert_eq!(s.projects.len(), 1);
    assert_eq!(s.projects[0].name, "Gridfinity");
}
