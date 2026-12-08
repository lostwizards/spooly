//! The print queue, working like Reminders: a ring to tick off each item, the name edited right
//! in the row, Return to add the next one, completed items hidden until "Show" and cleared in
//! one go.

use crate::app::{Alert, SpoolyApp};
use crate::i18n::{self, tr};
use crate::theme::*;
use crate::trf;
use egui::{Color32, RichText, Sense, Stroke, Ui, Vec2};
use egui_phosphor::regular as icon;
use spooly_core::{Id, PrintQueueItem};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct State {
    pub show_completed: bool,
    /// The row being typed in at the bottom of the list.
    pub adding: bool,
    pub new_name: String,
    focus_new: bool,
    /// Items ticked a moment ago: they stay in place, checked, before leaving the list.
    just_completed: HashMap<Id, Instant>,
    /// Item whose details are open.
    info: Option<Id>,
}

const LINGER: Duration = Duration::from_millis(1400);

pub fn show(app: &mut SpoolyApp, ui: &mut Ui) {
    app.queue.just_completed.retain(|_, t| t.elapsed() < LINGER);
    if let Some(t) = app.queue.just_completed.values().map(|t| LINGER.saturating_sub(t.elapsed())).min() {
        ui.ctx().request_repaint_after(t);
    }
    let mut items: Vec<PrintQueueItem> = app.store.queue.clone();
    items.sort_by_key(|q| q.sort_order);
    let pending_count = items.iter().filter(|q| !q.is_completed).count();
    let active: Vec<PrintQueueItem> =
        items.iter().filter(|q| !q.is_completed || app.queue.just_completed.contains_key(&q.id)).cloned().collect();
    let mut completed: Vec<PrintQueueItem> =
        items.iter().filter(|q| q.is_completed && !app.queue.just_completed.contains_key(&q.id)).cloned().collect();
    completed.sort_by(|a, b| b.date_added.cmp(&a.date_added));
    let completed_total = items.iter().filter(|q| q.is_completed).count();

    let subtitle = if pending_count == 1 { tr("1 to print") } else { trf!("{} to print", pending_count) };
    page_header(ui, &tr("Queue"), Some(&subtitle), |ui| {
        let show = app.queue.show_completed;
        let eye = if show { icon::EYE_SLASH } else { icon::EYE };
        let eye_tip = if show { tr("Hide completed") } else { tr("Show completed") };
        let new_tip = tr("New item");
        let (clicked, _) = toolbar_buttons(ui, &[(icon::PLUS, &new_tip, true), (eye, &eye_tip, true)]);
        match clicked {
            Some(0) => start_adding(app),
            Some(1) => app.queue.show_completed = !show,
            _ => {}
        }
    });
    if ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::N))) {
        start_adding(app);
    }

    let full = ui.available_rect_before_wrap();
    let footer_h = 44.0;
    let list_rect = egui::Rect::from_min_max(full.min, egui::pos2(full.right(), full.bottom() - footer_h));
    let footer_rect = egui::Rect::from_min_max(egui::pos2(full.left(), full.bottom() - footer_h), full.max);

    ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(8.0);
            completed_header(app, ui, completed_total, completed.len());
            for item in &active {
                row(app, ui, item);
            }
            if app.queue.adding {
                new_item_row(app, ui);
            }
            if app.queue.show_completed && !completed.is_empty() {
                ui.add_space(14.0);
                ui.label(RichText::new(tr("Completed")).font(semibold(11.0)).color(TEXT_DIM));
                ui.add_space(2.0);
                for item in &completed {
                    row(app, ui, item);
                }
            }
            ui.add_space(20.0);
        });
    });
    if active.is_empty() && !app.queue.adding && (!app.queue.show_completed || completed.is_empty()) {
        ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
            content_unavailable(
                ui,
                icon::CHECK_SQUARE,
                &tr("No prints in the queue"),
                &tr("Add the things you want to print: tick them off when they are done."),
            );
        });
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
        ui.horizontal_centered(|ui| {
            ui.add_space(8.0);
            let label =
                RichText::new(format!("{}  {}", icon::PLUS_CIRCLE, tr("New item"))).font(sf(13.0, Weight::Medium)).color(ACCENT_TEXT);
            if ui.add(egui::Button::new(label).frame(false)).clicked() {
                start_adding(app);
            }
        });
    });
    info_window(app, ui.ctx());
}

fn start_adding(app: &mut SpoolyApp) {
    app.queue.adding = true;
    app.queue.focus_new = true;
}

/// "3 completed · Clear" on the left, "Show" on the right, as in Reminders.
fn completed_header(app: &mut SpoolyApp, ui: &mut Ui, total: usize, clearable: usize) {
    if total == 0 {
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(if total == 1 { tr("1 completed") } else { trf!("{} completed", total) }).size(12.0).color(TEXT_DIM));
        ui.label(RichText::new("·").size(12.0).color(TEXT_FAINT));
        let clear = ui
            .add_enabled(clearable > 0, egui::Button::new(RichText::new(tr("Clear")).size(12.0).color(ACCENT_TEXT)).frame(false))
            .on_hover_text(tr("Delete all completed items"));
        if clear.clicked() {
            let title = if clearable == 1 { tr("Delete 1 completed item?") } else { trf!("Delete {} completed items?", clearable) };
            app.alert = Some(Alert {
                title,
                message: String::new(),
                action: Some((tr("Delete"), Box::new(|app: &mut SpoolyApp| app.store.delete_completed_queue_items()))),
                close_label: tr("Cancel"),
            });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if app.queue.show_completed { tr("Hide") } else { tr("Show") };
            if ui.add(egui::Button::new(RichText::new(label).size(12.0).color(ACCENT_TEXT)).frame(false)).clicked() {
                app.queue.show_completed = !app.queue.show_completed;
            }
        });
    });
    ui.add_space(4.0);
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, Color32::from_white_alpha(22)));
    ui.add_space(6.0);
}

/// Reminders' round checkbox: an empty ring, filled with a dot in the accent colour when done.
fn checkbox(ui: &mut Ui, checked: bool, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(18.0), if enabled { Sense::click() } else { Sense::hover() });
    let t = ui.ctx().animate_bool_with_time(response.id, checked, 0.15);
    let ring = if checked { ACCENT } else { Color32::from_white_alpha(80) };
    ui.painter().circle_stroke(rect.center(), 8.25, Stroke::new(1.5, ring));
    if t > 0.0 {
        ui.painter().circle_filled(rect.center(), 5.5 * t, ACCENT);
    }
    response
}

fn row(app: &mut SpoolyApp, ui: &mut Ui, item: &PrintQueueItem) {
    let row_top = ui.cursor().top();
    let id = ui.scope_id().with(("queue-row", item.id));
    // The row's right-click target is registered *below* its contents (`UiBuilder::sense`), so the
    // checkbox, the text fields and the link keep receiving their clicks.
    let scope = ui.scope_builder(egui::UiBuilder::new().id_salt(("queue-row", item.id)).sense(Sense::click()), |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.add_space(5.0);
                let hint = if item.is_completed { tr("Mark as to do") } else { tr("Mark as done") };
                if checkbox(ui, item.is_completed, true).on_hover_text(hint).clicked() {
                    toggle(app, item);
                }
            });
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 34.0).max(80.0));
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                let color = if item.is_completed { TEXT_DIM } else { TEXT };
                let mut name = item.name.clone();
                let field = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .id(id.with("name"))
                        .frame(egui::Frame::NONE)
                        .text_color(color)
                        .font(regular(13.0))
                        .hint_text(tr("Name"))
                        .desired_width(f32::INFINITY),
                );
                if field.changed() {
                    app.store.set_queue_item_text(item.id, Some(&name), None);
                }
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    start_adding(app);
                }
                let editing = field.has_focus() || ui.memory(|m| m.has_focus(id.with("note")));
                if !item.note.is_empty() || editing {
                    let mut note = item.note.clone();
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut note)
                            .id(id.with("note"))
                            .frame(egui::Frame::NONE)
                            .text_color(TEXT_DIM)
                            .font(regular(12.0))
                            .hint_text(tr("Add link"))
                            .desired_width(f32::INFINITY),
                    );
                    if r.changed() {
                        app.store.set_queue_item_text(item.id, None, Some(&note));
                    }
                    if let Some(url) = web_url(&item.note).filter(|_| !r.has_focus()) {
                        let host = url.split("//").nth(1).and_then(|r| r.split('/').next()).unwrap_or(&url).to_string();
                        let link = ui
                            .add(
                                egui::Button::new(RichText::new(format!("{} {}", icon::LINK, host)).size(10.5).color(ACCENT_TEXT))
                                    .frame(false),
                            )
                            .on_hover_text(&url);
                        if link.clicked() {
                            let _ = open::that(&url);
                        }
                    }
                }
                ui.add_space(4.0);
            });
        })
    });
    let menu_target = scope.response;
    let response = scope.inner;
    let rect = egui::Rect::from_min_max(
        egui::pos2(ui.max_rect().left(), row_top),
        egui::pos2(ui.max_rect().right(), response.response.rect.bottom()),
    );
    let hovered = ui.rect_contains_pointer(rect) || app.queue.info == Some(item.id);
    // The (i) button, shown on hover.
    let info_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - 14.0, row_top + 14.0), Vec2::splat(22.0));
    let info = ui.interact(info_rect, id.with("info"), Sense::click());
    if hovered {
        ui.painter().text(info_rect.center(), egui::Align2::CENTER_CENTER, icon::INFO, regular(18.0), ACCENT_TEXT);
    }
    if info.on_hover_text(tr("Details")).clicked() {
        app.queue.info = Some(item.id);
    }
    // Separator under the row, starting at the text like an inset list.
    ui.painter().hline((rect.left() + 32.0)..=rect.right(), rect.bottom() + 0.5, Stroke::new(1.0, Color32::from_white_alpha(18)));
    ui.add_space(2.0);
    menu_target.context_menu(|ui| {
        let toggle_label = if item.is_completed { tr("Mark as to do") } else { tr("Mark as done") };
        if ui.button(toggle_label).clicked() {
            toggle(app, item);
        }
        if let Some(url) = web_url(&item.note) {
            if ui.button(tr("Open link")).clicked() {
                let _ = open::that(&url);
            }
        }
        if !item.note.is_empty() && ui.button(tr("Copy link")).clicked() {
            ui.ctx().copy_text(item.note.clone());
        }
        if !item.is_completed {
            let mut ids: Vec<(i64, Id)> = app.store.queue.iter().filter(|q| !q.is_completed).map(|q| (q.sort_order, q.id)).collect();
            ids.sort_by_key(|(order, _)| *order);
            let ids: Vec<Id> = ids.into_iter().map(|(_, id)| id).collect();
            if let Some(i) = ids.iter().position(|x| *x == item.id) {
                if i > 0 && ui.button(tr("Move up")).clicked() {
                    let mut new = ids.clone();
                    new.swap(i, i - 1);
                    app.store.reorder_queue(&new);
                }
                if i + 1 < ids.len() && ui.button(tr("Move down")).clicked() {
                    let mut new = ids.clone();
                    new.swap(i, i + 1);
                    app.store.reorder_queue(&new);
                }
            }
        }
        if ui.button(tr("Details…")).clicked() {
            app.queue.info = Some(item.id);
        }
        ui.separator();
        if ui.button(RichText::new(tr("Delete")).color(DANGER)).clicked() {
            app.store.delete_queue_item(item.id);
        }
    });
}

/// The row being typed in: Return adds it and opens the next one, like Reminders.
fn new_item_row(app: &mut SpoolyApp, ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_space(4.0);
        checkbox(ui, false, false);
        let r = ui.add(
            egui::TextEdit::singleline(&mut app.queue.new_name)
                .frame(egui::Frame::NONE)
                .font(regular(13.0))
                .hint_text(tr("New item"))
                .desired_width(f32::INFINITY),
        );
        if app.queue.focus_new {
            r.request_focus();
            app.queue.focus_new = false;
        }
        if r.lost_focus() {
            let name = app.queue.new_name.trim().to_string();
            let entered = ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !name.is_empty() {
                app.store.add_queue_item(&name, "");
            }
            app.queue.new_name.clear();
            if entered && !name.is_empty() {
                app.queue.focus_new = true;
            } else {
                app.queue.adding = false;
            }
        }
    });
    ui.add_space(6.0);
}

/// Ticking an item fills its ring; it leaves the list a moment later (unless unticked).
fn toggle(app: &mut SpoolyApp, item: &PrintQueueItem) {
    let completed = app.store.queue.iter().find(|q| q.id == item.id).map(|q| q.is_completed).unwrap_or(item.is_completed);
    if completed {
        app.store.set_queue_item_completed(item.id, false);
        app.queue.just_completed.remove(&item.id);
    } else {
        app.store.set_queue_item_completed(item.id, true);
        app.queue.just_completed.insert(item.id, Instant::now());
    }
}

/// The details of a queue item: name, link, when it was added.
fn info_window(app: &mut SpoolyApp, ctx: &egui::Context) {
    let Some(id) = app.queue.info else { return };
    let Some(item) = app.store.queue.iter().find(|q| q.id == id).cloned() else {
        app.queue.info = None;
        return;
    };
    let mut open = true;
    let mut delete = false;
    egui::Window::new(tr("Details"))
        .id(egui::Id::unique("queue-info"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .default_width(340.0)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Grid::new("queue-info-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label(dim(tr("Name")));
                let mut name = item.name.clone();
                if ui.add(egui::TextEdit::singleline(&mut name).desired_width(220.0)).changed() {
                    app.store.set_queue_item_text(id, Some(&name), None);
                }
                ui.end_row();
                ui.label(dim(tr("Link")));
                ui.horizontal(|ui| {
                    let mut note = item.note.clone();
                    if ui.add(egui::TextEdit::singleline(&mut note).hint_text("https://…").desired_width(190.0)).changed() {
                        app.store.set_queue_item_text(id, None, Some(&note));
                    }
                    if let Some(url) = web_url(&item.note) {
                        if ui.add(egui::Button::new(icon::COMPASS).frame(false)).on_hover_text(tr("Open link")).clicked() {
                            let _ = open::that(&url);
                        }
                    }
                });
                ui.end_row();
                ui.label(dim(tr("Added")));
                ui.label(i18n::date_short(item.date_added));
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(RichText::new(tr("Delete")).color(DANGER)).clicked() {
                    delete = true;
                }
            });
        });
    if delete {
        app.store.delete_queue_item(id);
        app.queue.info = None;
    } else if !open {
        app.queue.info = None;
    }
}

/// The first web address in a note.
fn web_url(note: &str) -> Option<String> {
    note.split_whitespace().find(|w| w.starts_with("http://") || w.starts_with("https://")).map(str::to_string)
}

/// SwiftUI's ContentUnavailableView: a big symbol, a title and a description, centred.
pub fn content_unavailable(ui: &mut Ui, glyph: &str, title: &str, detail: &str) {
    let rect = ui.max_rect();
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Center)), |ui| {
        ui.add_space((rect.height() / 2.0 - 70.0).max(20.0));
        ui.label(RichText::new(glyph).size(44.0).color(TEXT_DIM));
        ui.add_space(8.0);
        ui.label(RichText::new(title).font(bold(17.0)));
        ui.add_space(2.0);
        ui.add(egui::Label::new(RichText::new(detail).size(13.0).color(TEXT_DIM)).wrap());
    });
}
