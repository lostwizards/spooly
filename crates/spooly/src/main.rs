// No console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod devshot;
mod i18n;
mod pages;
mod platform;
mod theme;
mod widgets;

fn main() -> eframe::Result<()> {
    let icon = image::load_from_memory(include_bytes!("../../../assets/icon-256.png"))
        .map(|img| {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            egui::IconData { rgba: rgba.into_raw(), width: w, height: h }
        })
        .ok();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Spooly")
        .with_app_id("spooly")
        .with_inner_size([1000.0, 668.0])
        .with_min_inner_size([760.0, 540.0])
        // Sidebar window: the title bar blends into the sidebar and the page, like Finder or Music.
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, persist_window: true, ..Default::default() };
    eframe::run_native("Spooly", options, Box::new(|cc| Ok(Box::new(app::SpoolyApp::new(cc)))))
}
