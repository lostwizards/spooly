//! Controls shared by several pages.

use crate::i18n::{self, tr};
use crate::theme::*;
use egui::{Color32, CornerRadius, RichText, Sense, Ui, Vec2};
use egui_phosphor::regular as icon;
use spooly_core::{FilamentSpool, Id, PrintHistoryEntry, PrintOutcome, Store};

/// The print's cover (downloaded from Bambu Cloud) on a light plate, so every print stands out on
/// the dark theme; a larger copy pops up when the pointer rests on it. Without a cover: where
/// the print came from.
pub fn cover(ui: &mut Ui, entry: &PrintHistoryEntry, size: f32) {
    let path = entry.cover_url.as_deref().and_then(spooly_core::store::path_from_file_url).filter(|p| p.exists());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    match path {
        Some(p) => {
            let uri = format!("file://{}", p.display());
            let radius = CornerRadius::same((size * 0.18) as u8);
            paint_plate(ui.painter(), rect, radius);
            egui::Image::new(uri.clone()).fit_to_exact_size(Vec2::splat(size)).paint_at(ui, rect.shrink(size * 0.06));
            // A short rest first, so sweeping across a list does not flash previews.
            let since = ui.ctx().input(|i| i.pointer.time_since_last_movement());
            if response.hovered() {
                if since < 0.3 {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(320));
                } else {
                    egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), response.id.with("preview"), egui::PopupAnchor::Pointer)
                        .gap(12.0)
                        .show(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(150.0), Sense::hover());
                            paint_plate(ui.painter(), r, CornerRadius::same(27));
                            egui::Image::new(uri).fit_to_exact_size(Vec2::splat(130.0)).paint_at(ui, r.shrink(10.0));
                        });
                }
            }
        }
        None => {
            let cloud = entry.source == spooly_core::HistorySource::BambuCloud;
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                if cloud { icon::CLOUD } else { icon::DESKTOP },
                egui::FontId::proportional(size * 0.32),
                TEXT_DIM,
            );
            response.on_hover_text(if cloud {
                tr("From Bambu Cloud (incl. Handy)")
            } else {
                tr("From Bambu Studio on this computer: based on the slicing, it does not confirm the print succeeded")
            });
        }
    }
}

/// The light plate behind a cover: white 86% at the top to 66% at the bottom.
fn paint_plate(painter: &egui::Painter, rect: egui::Rect, radius: CornerRadius) {
    painter.add(vertical_gradient(rect, radius, Color32::from_gray(219), Color32::from_gray(168)));
}

pub fn outcome_icon(outcome: PrintOutcome) -> (&'static str, Color32) {
    match outcome {
        PrintOutcome::Completed => (icon::CHECK_CIRCLE, ACCENT_TEXT),
        PrintOutcome::Failed => (icon::X_CIRCLE, DANGER),
        PrintOutcome::InProgress => (icon::HOURGLASS_MEDIUM, SKY),
        PrintOutcome::Unknown => (icon::QUESTION, TEXT_DIM),
    }
}

/// A text field that commits its value when Return is pressed or focus leaves it. The text being
/// typed lives in egui's memory, so the stored value is not touched while editing.
pub fn commit_text(ui: &mut Ui, id: egui::Id, current: &str, width: f32, hint: &str) -> Option<String> {
    let mut text: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_else(|| current.to_string());
    let response = ui.add(egui::TextEdit::singleline(&mut text).id(id.with("edit")).desired_width(width).hint_text(hint));
    if response.has_focus() || response.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if response.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if !escaped && text != current {
            return Some(text);
        }
    } else if !response.has_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    None
}

/// A number field (decimal comma or point) that commits like `commit_text`.
pub fn commit_number(ui: &mut Ui, id: egui::Id, current: f64, width: f32) -> Option<f64> {
    commit_text(ui, id, &i18n::editable(current), width, "").and_then(|t| spooly_core::color::parse_decimal(&t))
}

/// One line describing a spool: "#4 PLA Black · Bambu Lab · 820 g".
pub fn spool_line(spool: &FilamentSpool) -> String {
    let mut s = format!("#{} {} {}", spool.number, i18n::material_name(&spool.material), i18n::color_name(&spool.color));
    if !spool.brand.is_empty() {
        s.push_str(" · ");
        s.push_str(&spool.brand);
    }
    s.push_str(" · ");
    s.push_str(&i18n::grams(spool.remaining_grams));
    s
}

/// Menu content to pick the spool a print used: the matching ones first. Returns the chosen spool.
pub fn spool_choices(ui: &mut Ui, store: &Store, entry: &PrintHistoryEntry) -> Option<Id> {
    let mut chosen = None;
    let key = entry.match_key();
    let mut active: Vec<&FilamentSpool> = store.spools.iter().filter(|s| !s.is_archived).collect();
    active.sort_by_key(|s| (s.match_key() != key, s.number));
    let archived: Vec<&FilamentSpool> = store.spools.iter().filter(|s| s.is_archived).collect();
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        for s in active {
            let selected = entry.assigned_spool_id == Some(s.id);
            ui.horizontal(|ui| {
                color_dot(ui, &s.color, 10.0);
                if ui.selectable_label(selected, spool_line(s)).clicked() {
                    chosen = Some(s.id);
                }
            });
        }
        if !archived.is_empty() {
            ui.menu_button(tr("Archived spools"), |ui| {
                for s in archived {
                    if ui.selectable_label(entry.assigned_spool_id == Some(s.id), spool_line(s)).clicked() {
                        chosen = Some(s.id);
                    }
                }
            });
        }
    });
    if chosen.is_some() {
        ui.close();
    }
    chosen
}

pub fn empty_state(ui: &mut Ui, glyph: &str, title: &str, detail: &str) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(glyph).size(40.0).color(TEXT_FAINT));
        ui.add_space(6.0);
        ui.label(strong(title, 16.0));
        ui.label(dim(detail));
    });
}

/// True for the models the bundled picture shows (the A1 family).
pub fn has_printer_picture(model: Option<&str>) -> bool {
    model.is_none_or(|m| m.trim().is_empty() || m.to_ascii_uppercase().starts_with("A1"))
}

/// The printer's picture in `rect`: the A1 photo, or a printer glyph for the other models.
pub fn paint_printer(ui: &Ui, rect: egui::Rect, model: Option<&str>) {
    if has_printer_picture(model) {
        egui::Image::new(egui::include_image!("../../../assets/printer-a1.png"))
            .maintain_aspect_ratio(true)
            .paint_at(ui, fit_aspect(rect, 1253.0 / 985.0));
    } else {
        let size = rect.width().min(rect.height());
        let plate = egui::Rect::from_center_size(rect.center(), Vec2::splat(size));
        ui.painter().rect_filled(plate, CornerRadius::same((size * 0.22) as u8), Color32::from_white_alpha(16));
        ui.painter().text(plate.center(), egui::Align2::CENTER_CENTER, icon::PRINTER, regular(size * 0.58), ACCENT_TEXT);
    }
}

fn fit_aspect(rect: egui::Rect, aspect: f32) -> egui::Rect {
    let size = if rect.width() / rect.height() > aspect {
        Vec2::new(rect.height() * aspect, rect.height())
    } else {
        Vec2::new(rect.width(), rect.width() / aspect)
    };
    egui::Rect::from_center_size(rect.center(), size)
}
