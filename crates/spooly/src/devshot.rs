//! Developer aid: with `SPOOLY_SCREENSHOTS=<folder>` the app shows each page in turn, saves a PNG
//! of it in that folder, then quits. Used to check the layout without a screen recorder.

use crate::app::{SpoolyApp, Tab};
use std::path::PathBuf;

pub struct Shots {
    folder: PathBuf,
    step: usize,
    frames: u32,
    waiting: bool,
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

const PAGES: [(Tab, &str); 11] = [
    (Tab::Printer, "welcome"),
    (Tab::Printer, "account"),
    (Tab::Printer, "choose-printer"),
    (Tab::Printer, "tour"),
    (Tab::Printer, "printer"),
    (Tab::Library, "library"),
    (Tab::Library, "spool-form"),
    (Tab::History, "history"),
    (Tab::Money, "money"),
    (Tab::Queue, "queue"),
    (Tab::Settings, "settings"),
];

impl Shots {
    pub fn from_env() -> Option<Shots> {
        let folder = PathBuf::from(std::env::var_os("SPOOLY_SCREENSHOTS")?);
        std::fs::create_dir_all(&folder).ok()?;
        Some(Shots { folder, step: 0, frames: 0, waiting: false, done: Default::default() })
    }

    /// Called every frame, before drawing.
    pub fn tick(app: &mut SpoolyApp, ctx: &egui::Context) {
        let Some(shots) = app.shots.as_mut() else { return };
        let Some(&(tab, name)) = PAGES.get(shots.step) else {
            app.shots = None;
            app.quit();
            return;
        };
        app.tab = tab;
        let welcome = match name {
            "welcome" => Some(crate::pages::onboarding::Step::Welcome),
            "account" => Some(crate::pages::onboarding::Step::Account),
            "choose-printer" => Some(crate::pages::onboarding::Step::Printer),
            "tour" => Some(crate::pages::onboarding::Step::Tour(1)),
            _ => None,
        };
        app.store.settings.onboarding_done = welcome.is_none();
        if let Some(step) = welcome {
            app.onboarding.step = step;
        }
        app.library.route = if name == "spool-form" {
            app.store.spools.first().map(|s| crate::pages::library::Route::Edit(s.id)).unwrap_or(crate::pages::library::Route::Add)
        } else {
            crate::pages::library::Route::Grid
        };
        ctx.request_repaint();
        if shots.done.swap(false, std::sync::atomic::Ordering::SeqCst) {
            shots.step += 1;
            shots.frames = 0;
            shots.waiting = false;
            return;
        }
        shots.frames += 1;
        // Let covers load and layouts settle before taking the picture.
        if shots.frames == 40 && !shots.waiting {
            shots.waiting = true;
            let path = shots.folder.join(format!("{name}.png"));
            let done = shots.done.clone();
            let wake = ctx.clone();
            ctx.request_screenshot(move |image| {
                let [w, h] = image.resolution();
                let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
                if let Some(buffer) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                    let _ = buffer.save(path);
                }
                done.store(true, std::sync::atomic::Ordering::SeqCst);
                wake.request_repaint();
            });
        }
    }
}
