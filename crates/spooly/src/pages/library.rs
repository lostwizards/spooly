//! Library: the spools in material sections (identical ones stacked), the form to add or edit a
//! spool, and a spool's own history.

use crate::app::SpoolyApp;
use crate::i18n::{self, tr};
use crate::theme::*;
use crate::trf;
use crate::widgets;
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use egui::{Color32, CornerRadius, RichText, Sense, Shape, Stroke, Ui, Vec2};
use egui_phosphor::regular as icon;
use spooly_core::color::{self, parse_decimal};
use spooly_core::layout::{self, LibrarySection, SpoolStack};
use spooly_core::{FilamentBrand, FilamentSpool, Id};
use std::collections::HashSet;

pub const MATERIALS: [&str; 12] = ["PLA", "PLA Matte", "PLA Silk", "PLA-CF", "PETG", "PETG-CF", "ABS", "ASA", "TPU", "PA", "PC", "PVA"];

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    #[default]
    Grid,
    Add,
    Edit(Id),
    SpoolHistory(Id),
}

pub struct SpoolForm {
    pub material: String,
    pub color: String,
    pub brand: String,
    pub remaining: String,
    pub capacity: String,
    pub price: String,
    pub order_date: NaiveDate,
    pub weighed: String,
    pub restore_calculated: bool,
    pub error: Option<String>,
    loaded_for: Option<Route>,
}

impl Default for SpoolForm {
    fn default() -> Self {
        SpoolForm {
            material: "PLA".into(),
            color: "#000000".into(),
            brand: FilamentBrand::BambuLab.display_name().into(),
            remaining: "1000".into(),
            capacity: "1000".into(),
            price: String::new(),
            order_date: Local::now().date_naive(),
            weighed: String::new(),
            restore_calculated: false,
            error: None,
            loaded_for: None,
        }
    }
}

#[derive(Default)]
pub struct State {
    pub route: Route,
    pub expanded: HashSet<String>,
    pub show_archived: bool,
    pub form: SpoolForm,
    /// Spool being weighed from its menu, and the typed grams.
    pub weighing: Option<(Id, String)>,
}

pub fn show(app: &mut SpoolyApp, ui: &mut Ui) {
    match app.library.route {
        Route::Grid => grid(app, ui),
        Route::Add | Route::Edit(_) => form(app, ui),
        Route::SpoolHistory(id) => spool_history(app, ui, id),
    }
    weigh_dialog(app, ui.ctx());
}

// MARK: - Grid

fn grid(app: &mut SpoolyApp, ui: &mut Ui) {
    let active: Vec<FilamentSpool> = app.store.spools.iter().filter(|s| !s.is_archived).cloned().collect();
    let total: f64 = active.iter().map(|s| s.remaining_grams).sum();
    let subtitle = trf!("{} active · {} available", active.len(), i18n::grams(total));
    let mut add = false;
    page_header(ui, &tr("Library"), Some(&subtitle), |ui| {
        add = toolbar_button(ui, icon::PLUS, &tr("Add spool")).clicked();
    });
    add |= ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::N)));
    if add {
        app.library.form = SpoolForm::default();
        app.library.route = Route::Add;
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.add_space(14.0);
        if active.is_empty() {
            ui.add_space(26.0);
            ui.vertical_centered(|ui| {
                let text = if app.store.spools.is_empty() { tr("No spools in the library: add one.") } else { tr("No active spools.") };
                ui.label(RichText::new(text).size(12.0).color(TEXT_DIM));
            });
        }
        let (left, right) = layout::columns(layout::sections(&active));
        if ui.available_width() >= 560.0 {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let w = (ui.available_width() - 14.0) / 2.0;
                for list in [&left, &right] {
                    ui.allocate_ui_with_layout(Vec2::new(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for s in list.iter() {
                            section(app, ui, s);
                        }
                    });
                }
            });
        } else {
            for s in left.iter().chain(&right) {
                section(app, ui, s);
            }
        }
        archived(app, ui);
        ui.add_space(8.0);
    });
}

/// A material's heading and its cards; clicking the heading folds the cards away.
fn section(app: &mut SpoolyApp, ui: &mut Ui, section: &LibrarySection) {
    let collapsed = app.store.settings.collapsed_sections.contains(&section.family);
    let r = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(if collapsed { icon::CARET_RIGHT } else { icon::CARET_DOWN }).font(bold(10.0)).color(TEXT_DIM));
        ui.label(RichText::new(&section.family).font(bold(13.0)));
        ui.label(
            RichText::new(format!("{} · {} g", section.spool_count(), section.total_grams().floor() as i64)).size(10.5).color(TEXT_DIM),
        );
        ui.add_space(ui.available_width());
    });
    if ui.interact(r.response.rect, ui.scope_id().with(("section", &section.family)), Sense::click()).clicked() {
        let list = &mut app.store.settings.collapsed_sections;
        if collapsed {
            list.retain(|f| f != &section.family);
        } else {
            list.push(section.family.clone());
        }
        app.store.settings_changed();
    }
    ui.add_space(10.0);
    if !collapsed {
        for (i, item) in section.items.iter().enumerate() {
            let neighbours = (i.checked_sub(1).map(|p| section.items[p].id.clone()), section.items.get(i + 1).map(|n| n.id.clone()));
            stack_view(app, ui, section, item, &neighbours);
            ui.add_space(10.0);
        }
    }
    ui.add_space(8.0);
}

type Neighbours = (Option<String>, Option<String>);

/// A card (with the edges of the ones behind it, for a stack), and the rest of the stack when
/// opened.
fn stack_view(app: &mut SpoolyApp, ui: &mut Ui, section: &LibrarySection, item: &SpoolStack, neighbours: &Neighbours) {
    let expanded = app.library.expanded.contains(&item.id);
    let behind = ui.painter().add(Shape::Noop);
    let stack = item.is_stack().then(|| (item.spools.len(), item.total_grams(), expanded));
    let rect = spool_card(app, ui, item.top(), stack, Some((section, item, neighbours)));
    if item.is_stack() && !expanded {
        // The edges of the cards behind the top one of a closed stack.
        let mut layers = vec![];
        let layer = |inset: f32, offset: f32| {
            let r = egui::Rect::from_min_max(
                egui::pos2(rect.left() + inset, rect.top() + offset),
                egui::pos2(rect.right() - inset, rect.bottom() + offset),
            );
            Shape::Vec(vec![
                Shape::rect_filled(r, CornerRadius::same(10), CARD),
                Shape::rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0, Color32::from_white_alpha(36)), egui::StrokeKind::Inside),
            ])
        };
        if item.spools.len() > 2 {
            layers.push(layer(12.0, 8.0));
        }
        layers.push(layer(6.0, 4.0));
        ui.painter().set(behind, Shape::Vec(layers));
        ui.add_space(8.0);
    }
    if expanded {
        for s in item.spools.iter().skip(1) {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    spool_card(app, ui, s, None, None);
                });
            });
        }
    }
}

/// Green from 70% up, yellow 35–70%, red 5–35%, primary text colour below 5%.
fn spool_level_color(s: &FilamentSpool) -> Color32 {
    let fraction = if s.capacity_grams > 0.0 { s.remaining_grams / s.capacity_grams } else { 0.0 };
    if fraction < 0.05 {
        TEXT
    } else if fraction < 0.35 {
        Color32::from_rgb(255, 69, 58)
    } else if fraction < 0.70 {
        Color32::from_rgb(255, 214, 10)
    } else {
        ACCENT
    }
}

/// Horizontal card for one spool: coloured spool icon, material and brand, remaining grams with
/// a progress bar, and the ⋯ menu with its actions. Clicking the card opens the spool's prints.
fn spool_card(
    app: &mut SpoolyApp,
    ui: &mut Ui,
    s: &FilamentSpool,
    stack: Option<(usize, f64, bool)>,
    placement: Option<(&LibrarySection, &SpoolStack, &Neighbours)>,
) -> egui::Rect {
    let level = spool_level_color(s);
    let where_bg = ui.painter().add(Shape::Noop);
    let mut open = false;
    let mut toggle_stack = false;
    // The card's click is registered below its contents, so the ⋯ menu and the stack badge
    // inside it still get their own clicks.
    let card = ui.scope_builder(egui::UiBuilder::new().id_salt(("spool-card", s.id)).sense(Sense::click()), |ui| {
        egui::Frame::new().inner_margin(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let full = ui.max_rect();
            // Spool icon (36 wide) · text column · ⋯ menu (22 wide), 12 and 10 points apart.
            let text_left = full.left() + 36.0 + 12.0;
            let text_right = full.right() - 22.0 - 10.0;
            let column = egui::Rect::from_min_max(egui::pos2(text_left, full.top()), egui::pos2(text_right, full.bottom()));
            let col = ui.scope_builder(egui::UiBuilder::new().max_rect(column).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let row = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(i18n::material_name(&s.material)).font(bold(13.0)));
                    pill(ui, &format!("#{}", s.number), Color32::from_white_alpha(28), TEXT_DIM);
                    if s.is_preferred {
                        ui.label(RichText::new(icon::PUSH_PIN).size(11.0).color(ACCENT_TEXT))
                            .on_hover_text(tr("Preferred for automatic matching"));
                    }
                    if let Some((count, _, expanded)) = stack {
                        let badge = format!("×{count} {}", if expanded { icon::CARET_DOWN } else { icon::CARET_RIGHT });
                        let tip = if expanded { tr("Close the stack") } else { tr("Show the spools of the stack") };
                        if pill(ui, &badge, ACCENT, Color32::WHITE)
                            .on_hover_text(tip)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            toggle_stack = true;
                        }
                    }
                });
                let grams = format!("{} g", s.remaining_grams.floor() as i64);
                ui.painter().text(
                    egui::pos2(text_right, row.response.rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    grams,
                    bold(12.0),
                    level,
                );
                let row = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.set_min_height(14.0);
                    if !s.brand.trim().is_empty() {
                        brand_badge(ui, &s.brand, 14.0);
                        ui.label(RichText::new(&s.brand).size(10.0).color(TEXT_DIM));
                    }
                });
                let info = match stack {
                    Some((_, total, _)) => trf!("{} g in total", total.floor() as i64),
                    None => trf!("of {}", i18n::grams(s.capacity_grams)),
                };
                ui.painter().text(
                    egui::pos2(text_right, row.response.rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    info,
                    regular(10.0),
                    TEXT_DIM,
                );
                ui.add_space(1.0);
                progress_bar(ui, s.remaining_grams.min(s.capacity_grams) / s.capacity_grams.max(1.0), level, column.width());
                overflow_warning(app, ui, s);
            });
            let used = col.response.rect;
            let middle = used.center().y;
            paint_spool(ui.painter(), egui::Rect::from_center_size(egui::pos2(full.left() + 18.0, middle), Vec2::splat(32.0)), &s.color);
            let menu_rect = egui::Rect::from_center_size(egui::pos2(full.right() - 11.0, middle), Vec2::splat(22.0));
            let r = ui
                .put(menu_rect, egui::Button::new(RichText::new(icon::DOTS_THREE_CIRCLE).size(18.0).color(ACCENT_TEXT)).frame(false))
                .on_hover_text(tr("More actions"));
            egui::Popup::menu(&r).show(|ui| spool_menu(app, ui, s, placement));
            ui.advance_cursor_after_rect(egui::Rect::from_min_max(
                full.min,
                egui::pos2(full.right(), used.bottom().max(full.top() + 40.0)),
            ));
        })
    });
    let rect = card.inner.response.rect;
    let click = card.response;
    if click.clicked() {
        open = true;
    }
    let hovered = click.hovered();
    let mut shapes = vec![
        Shape::rect_filled(rect, CornerRadius::same(10), CARD),
        Shape::rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, Color32::from_white_alpha(if hovered { 52 } else { 36 })),
            egui::StrokeKind::Inside,
        ),
    ];
    if s.is_archived {
        shapes.push(Shape::rect_filled(rect, CornerRadius::same(10), PAGE.gamma_multiply(0.4)));
    }
    ui.painter().set(where_bg, Shape::Vec(shapes));
    if toggle_stack {
        if let Some((_, item, _)) = placement {
            if !app.library.expanded.remove(&item.id) {
                app.library.expanded.insert(item.id.clone());
            }
        }
    } else if open {
        app.library.route = Route::SpoolHistory(s.id);
    }
    rect
}

fn spool_menu(app: &mut SpoolyApp, ui: &mut Ui, s: &FilamentSpool, placement: Option<(&LibrarySection, &SpoolStack, &Neighbours)>) {
    if ui.button(tr("Edit")).clicked() {
        app.library.route = Route::Edit(s.id);
        ui.close();
    }
    if ui.button(tr("Weigh…")).clicked() {
        app.library.weighing = Some((s.id, String::new()));
        ui.close();
    }
    // Only meaningful when another active spool has the same material/colour.
    let identical = app.store.spools.iter().any(|o| o.id != s.id && !o.is_archived && o.match_key() == s.match_key());
    if !s.is_archived && identical {
        let star = if s.is_preferred { tr("Remove preferred") } else { tr("Use as preferred") };
        if ui.button(star).on_hover_text(tr("Automatic matching uses this spool instead of the most used one")).clicked() {
            app.store.toggle_preferred(s.id);
            ui.close();
        }
    }
    let stackable = app.store.spools.iter().any(|o| o.id != s.id && !o.is_archived && !o.is_unstacked && o.stack_key() == s.stack_key());
    if !s.is_archived && stackable {
        let label = if s.is_unstacked { tr("Put back in the stack") } else { tr("Take out of the stack") };
        if ui.button(label).clicked() {
            app.store.set_spool_stacked(s.id, s.is_unstacked);
            ui.close();
        }
    }
    if let Some((section, item, neighbours)) = placement {
        let mut target = None;
        if let Some(prev) = &neighbours.0 {
            if ui.button(tr("Move up")).clicked() {
                target = Some(prev.clone());
            }
        }
        if let Some(next) = &neighbours.1 {
            if ui.button(tr("Move down")).clicked() {
                target = Some(next.clone());
            }
        }
        if let Some(t) = target {
            if let Some(order) = layout::reordering(section, &item.id, &t) {
                app.store.reorder_library(&order);
            }
            ui.close();
        }
    }
    ui.separator();
    if s.is_archived {
        if ui.button(tr("Back in use")).clicked() {
            app.store.unarchive_spool(s.id);
            ui.close();
        }
    } else if ui.button(tr("Archive")).clicked() {
        app.store.archive_spool(s.id);
        ui.close();
    }
    if ui.button(RichText::new(tr("Delete")).color(DANGER)).clicked() {
        let id = s.id;
        app.alert = Some(crate::app::Alert {
            title: trf!("Delete spool #{}?", s.number),
            message: tr(
                "Its prints stay in the history without a spool, ready to be assigned again. If the spool is just finished, use Archive.",
            ),
            action: Some((tr("Delete"), Box::new(move |app: &mut SpoolyApp| app.store.delete_spool(id)))),
            close_label: tr("Cancel"),
        });
        ui.close();
    }
}

fn overflow_warning(app: &mut SpoolyApp, ui: &mut Ui, s: &FilamentSpool) {
    let Some(excess) = app.store.visible_overflow(s) else { return };
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("{} {}", icon::WARNING, trf!("{} more than the spool held were charged to it.", i18n::grams(excess))))
                .size(10.5)
                .color(Color32::from_rgb(255, 159, 10)),
        )
        .on_hover_text(tr("The print was probably finished with another spool: tell Spooly which one."));
        ui.menu_button(RichText::new(tr("Finished with…")).size(10.5), |ui| {
            for t in app.store.overflow_targets(s.id) {
                if ui.button(widgets::spool_line(&t)).clicked() {
                    app.store.assign_overflow(s.id, t.id);
                    ui.close();
                }
            }
        });
        if ui.small_button(tr("Ignore")).clicked() {
            app.store.dismiss_overflow(s.id);
        }
    });
}

fn archived(app: &mut SpoolyApp, ui: &mut Ui) {
    let mut list: Vec<FilamentSpool> = app.store.spools.iter().filter(|s| s.is_archived).cloned().collect();
    if list.is_empty() {
        return;
    }
    list.sort_by_key(|s| std::cmp::Reverse(s.number));
    ui.add_space(16.0);
    let r = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let caret = if app.library.show_archived { icon::CARET_DOWN } else { icon::CARET_RIGHT };
        ui.label(RichText::new(caret).font(bold(10.0)).color(TEXT_DIM));
        ui.label(RichText::new(tr("Archived")).font(bold(11.0)).color(TEXT_DIM));
        pill(ui, &list.len().to_string(), Color32::from_white_alpha(28), TEXT_DIM);
        ui.add_space(ui.available_width());
    });
    if ui.interact(r.response.rect, ui.scope_id().with("archived-header"), Sense::click()).clicked() {
        app.library.show_archived = !app.library.show_archived;
    }
    ui.add_space(4.0);
    if !app.library.show_archived {
        return;
    }
    // An adaptive grid: as many 290-point columns as fit.
    let gap = 10.0;
    let per_row = ((ui.available_width() + gap) / (290.0 + gap)).floor().max(1.0) as usize;
    let w = (ui.available_width() - gap * (per_row as f32 - 1.0)) / per_row as f32;
    for row in list.chunks(per_row) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for s in row {
                ui.allocate_ui_with_layout(Vec2::new(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(w);
                    spool_card(app, ui, s, None, None);
                });
            }
        });
        ui.add_space(gap);
    }
}

fn weigh_dialog(app: &mut SpoolyApp, ctx: &egui::Context) {
    let Some((id, text)) = app.library.weighing.as_mut() else { return };
    let id = *id;
    let Some(spool) = app.store.spools.iter().find(|s| s.id == id).cloned() else {
        app.library.weighing = None;
        return;
    };
    let mut close = false;
    let mut save = None;
    egui::Modal::new(egui::Id::unique("weigh")).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(strong(trf!("Weigh spool #{}", spool.number), 16.0));
        ui.label(dim(tr("Filament left, without the empty spool. Only prints after now are subtracted from it.")));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(text).desired_width(100.0).hint_text(i18n::editable(spool.remaining_grams)));
            ui.label("g");
            // As in the history's rename: check Return before keeping the focus in the field.
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                save = parse_decimal(text);
            } else if !r.has_focus() {
                r.request_focus();
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if accent_button(ui, tr("Save")).clicked() {
                save = parse_decimal(text);
            }
            if ui.button(tr("Cancel")).clicked() {
                close = true;
            }
        });
    });
    if let Some(g) = save {
        app.store.weigh_spool(id, g);
        close = true;
    }
    if close {
        app.library.weighing = None;
    }
}

// MARK: - Form

fn local_day(date: spooly_core::time::Date) -> NaiveDate {
    date.with_timezone(&Local).date_naive()
}

fn load_form(app: &mut SpoolyApp) {
    let route = app.library.route;
    if app.library.form.loaded_for == Some(route) {
        return;
    }
    let mut form = SpoolForm::default();
    if let Route::Edit(id) = route {
        if let Some(s) = app.store.spools.iter().find(|s| s.id == id) {
            form.material = s.material.clone();
            form.color = s.color.clone();
            form.brand = s.brand.clone();
            form.remaining = i18n::editable(s.remaining_grams);
            form.capacity = i18n::editable(s.capacity_grams);
            form.price = s.price.map(i18n::editable).unwrap_or_default();
            form.order_date = local_day(s.order_date);
        }
    }
    form.loaded_for = Some(route);
    app.library.form = form;
}

fn form(app: &mut SpoolyApp, ui: &mut Ui) {
    load_form(app);
    let editing = match app.library.route {
        Route::Edit(id) => app.store.spools.iter().find(|s| s.id == id).cloned(),
        _ => None,
    };
    let title = match &editing {
        Some(s) => trf!("Spool #{}", s.number),
        None => tr("New spool"),
    };
    let mut back = false;
    page_header(ui, &title, None, |ui| {
        if ui.button(format!("{} {}", icon::ARROW_LEFT, tr("Back"))).clicked() {
            back = true;
        }
    });
    ui.add_space(12.0);
    let threshold = app.store.low_stock_threshold();
    let mut submit = false;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let f = &mut app.library.form;
        ui.set_max_width(560.0);
        card(ui, Some(hex_color(&f.color)), |ui| {
            egui::Grid::new("spool-form").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
                ui.label(dim(tr("Material")));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut f.material).desired_width(160.0));
                    ui.menu_button(icon::CARET_DOWN, |ui| {
                        for m in MATERIALS {
                            if ui.button(m).clicked() {
                                f.material = m.into();
                                ui.close();
                            }
                        }
                    });
                });
                ui.end_row();

                ui.label(dim(tr("Color")));
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
                        for (name, hex) in color::SWATCHES {
                            let hex = format!("#{hex}");
                            let selected = color::normalized(&f.color) == hex;
                            let (rect, r) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
                            ui.painter().circle_filled(rect.center(), 10.0, hex_color(&hex));
                            let ring =
                                if selected { egui::Stroke::new(2.0, TEXT) } else { egui::Stroke::new(0.5, Color32::from_white_alpha(60)) };
                            ui.painter().circle_stroke(rect.center(), 10.5, ring);
                            if r.on_hover_text(tr(name)).clicked() {
                                f.color = hex.clone();
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        let mut rgb = color::rgb(&f.color).map(|c| [c.r, c.g, c.b]).unwrap_or([0, 0, 0]);
                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                            f.color = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                        }
                        ui.add(egui::TextEdit::singleline(&mut f.color).desired_width(80.0));
                        ui.label(small_dim(i18n::color_name(&color::normalized(&f.color))));
                    });
                });
                ui.end_row();

                ui.label(dim(tr("Brand")));
                ui.horizontal(|ui| {
                    brand_badge(ui, &f.brand, 20.0);
                    ui.add(egui::TextEdit::singleline(&mut f.brand).desired_width(140.0));
                    ui.menu_button(icon::CARET_DOWN, |ui| {
                        for b in FilamentBrand::ALL {
                            if ui.button(b.display_name()).clicked() {
                                f.brand = b.display_name().into();
                                ui.close();
                            }
                        }
                    });
                });
                ui.end_row();

                if editing.is_none() {
                    ui.label(dim(tr("Filament left")));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut f.remaining).desired_width(80.0));
                        ui.label("g");
                    });
                    ui.end_row();
                    ui.label(dim(tr("Spool size")));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut f.capacity).desired_width(80.0));
                        ui.label("g");
                        for c in [250.0, 500.0, 750.0, 1000.0] {
                            if ui.small_button(i18n::grams(c)).clicked() {
                                f.capacity = i18n::editable(c);
                                f.remaining = i18n::editable(c);
                            }
                        }
                    });
                    ui.end_row();
                }

                ui.label(dim(tr("Price")));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut f.price).desired_width(80.0).hint_text(tr("optional")));
                    ui.label("€");
                });
                ui.end_row();

                ui.label(dim(tr("Bought on")));
                let mut day = jiff::civil::date(f.order_date.year() as i16, f.order_date.month() as i8, f.order_date.day() as i8);
                if ui.add(egui_extras::DatePickerButton::new(&mut day).id_salt("order-date")).changed() {
                    if let Some(d) = NaiveDate::from_ymd_opt(day.year() as i32, day.month() as u32, day.day() as u32) {
                        f.order_date = d;
                    }
                }
                ui.end_row();
            });
        });
        if let Some(s) = &editing {
            ui.add_space(12.0);
            card(ui, None, |ui| {
                ui.label(strong(tr("Filament left"), 14.0));
                ui.horizontal(|ui| {
                    gauge_bar(ui, 1.0 - s.consumed_fraction(), level_color(s.remaining_grams, s.capacity_grams, threshold), 180.0);
                    ui.label(format!("{} / {}", i18n::grams(s.remaining_grams), i18n::grams(s.capacity_grams)));
                });
                if let Some(lost) = app.store.grams_lost_to_failures(s) {
                    ui.label(small_dim(trf!("Of which {} lost to failed prints.", i18n::grams(lost))));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(dim(tr("Weighed now:")));
                    ui.add(egui::TextEdit::singleline(&mut f.weighed).desired_width(80.0).hint_text(tr("grams")));
                    ui.label("g");
                });
                ui.label(small_dim(tr("A weigh-in replaces the calculated value; later prints are subtracted from it.")));
                if s.baseline_date > spooly_core::time::distant_past() {
                    ui.checkbox(&mut f.restore_calculated, tr("Forget the weigh-ins and go back to the calculated value"));
                }
                if !s.received_overflow.is_empty() {
                    ui.add_space(6.0);
                    ui.label(dim(tr("Grams received from other spools")));
                    for t in s.received_overflow.clone() {
                        ui.horizontal(|ui| {
                            let from = app
                                .store
                                .spools
                                .iter()
                                .find(|o| o.id == t.from_spool_id)
                                .map(|o| format!("#{}", o.number))
                                .unwrap_or_else(|| "?".into());
                            ui.label(small_dim(format!("{} · {} · {}", from, i18n::grams(t.grams), i18n::date_short(t.date))));
                            if ui.small_button(icon::X).on_hover_text(tr("Remove")).clicked() {
                                app.store.remove_overflow_transfer(t.id, s.id);
                            }
                        });
                    }
                }
            });
        }
        let f = &mut app.library.form;
        if let Some(e) = &f.error {
            ui.add_space(6.0);
            ui.label(RichText::new(e).color(DANGER));
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if accent_button(ui, if editing.is_some() { tr("Save") } else { tr("Add spool") }).clicked() {
                submit = true;
            }
            if ui.button(tr("Cancel")).clicked() {
                back = true;
            }
        });
        ui.add_space(30.0);
    });
    if submit {
        let f = &mut app.library.form;
        let price = if f.price.trim().is_empty() { Ok(None) } else { parse_decimal(&f.price).map(Some).ok_or(()) };
        let material = f.material.trim().to_string();
        let color = color::normalized(&f.color);
        let order = Local
            .from_local_datetime(&f.order_date.and_hms_opt(12, 0, 0).unwrap())
            .single()
            .map(|d| spooly_core::time::saved_precision(d.to_utc()))
            .unwrap_or_else(spooly_core::time::now);
        if material.is_empty() || !color::is_hex_color(&color) || price.is_err() {
            f.error = Some(tr("Check the material, the color and the price."));
            return;
        }
        let price = price.unwrap();
        match &editing {
            Some(s) => {
                let weighed = if f.weighed.trim().is_empty() { None } else { parse_decimal(&f.weighed) };
                if !f.weighed.trim().is_empty() && weighed.is_none() {
                    f.error = Some(tr("The weighed grams are not a number."));
                    return;
                }
                app.store.update_spool(s.id, material, color, f.brand.trim().to_string(), price, order, weighed, f.restore_calculated);
            }
            None => {
                let (Some(remaining), Some(capacity)) = (parse_decimal(&f.remaining), parse_decimal(&f.capacity)) else {
                    f.error = Some(tr("The grams are not a number."));
                    return;
                };
                if capacity <= 0.0 {
                    f.error = Some(tr("The spool size must be more than 0 g."));
                    return;
                }
                app.store.add_spool(material, color, f.brand.trim().to_string(), remaining, capacity, price, order);
            }
        }
        back = true;
    }
    if back {
        app.library.form.loaded_for = None;
        app.library.route = Route::Grid;
    }
}

// MARK: - Spool history

fn spool_history(app: &mut SpoolyApp, ui: &mut Ui, id: Id) {
    let Some(spool) = app.store.spools.iter().find(|s| s.id == id).cloned() else {
        app.library.route = Route::Grid;
        return;
    };
    let mut entries: Vec<_> = app.store.history.iter().filter(|e| e.assigned_spool_id == Some(id)).cloned().collect();
    entries.sort_by(|a, b| b.date.cmp(&a.date));
    let used: f64 = entries.iter().map(|e| e.charged_grams()).sum();
    let mut back = false;
    page_header(ui, &widgets::spool_line(&spool), Some(&trf!("{} prints · {} used", entries.len(), i18n::grams(used))), |ui| {
        if ui.button(format!("{} {}", icon::ARROW_LEFT, tr("Back"))).clicked() {
            back = true;
        }
        if ui.button(tr("Edit…")).clicked() {
            app.library.route = Route::Edit(id);
        }
    });
    ui.add_space(12.0);
    let mut open = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        if entries.is_empty() {
            widgets::empty_state(
                ui,
                icon::CLOCK_COUNTER_CLOCKWISE,
                &tr("No prints with this spool"),
                &tr("Prints are assigned automatically by material and color."),
            );
        }
        card(ui, None, |ui| {
            for e in &entries {
                let before = app.store.predates_baseline(e.date, &spool);
                ui.horizontal(|ui| {
                    widgets::cover(ui, e, 36.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        if ui.link(&e.object_name).clicked() {
                            open = Some(e.id);
                        }
                        let mut d = i18n::date_short(e.date);
                        if before {
                            d.push_str(" · ");
                            d.push_str(&tr("before the last weigh-in"));
                        }
                        ui.label(small_dim(d));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (glyph, color) = widgets::outcome_icon(e.outcome);
                        ui.label(RichText::new(glyph).color(color));
                        let g = RichText::new(i18n::grams_1(e.charged_grams()));
                        ui.label(if before || e.excluded_from_stock { g.color(TEXT_FAINT).strikethrough() } else { g });
                    });
                });
            }
        });
        ui.add_space(30.0);
    });
    if let Some(e) = open {
        app.open_print(e);
    }
    if back {
        app.library.route = Route::Grid;
    }
}
