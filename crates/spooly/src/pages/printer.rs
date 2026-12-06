//! "Printer" page: a bento dashboard that fits the window. The printer with its spools and this
//! month's spending on top; the last print, the queue and the spools running low in the middle;
//! four numbers of the last 30 days at the bottom. Every tile links to the page it summarises.

use crate::app::{SpoolyApp, Tab};
use crate::i18n::{self, tr};
use crate::theme::*;
use crate::trf;
use crate::widgets;
use chrono::{Datelike, Local};
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Ui, Vec2};
use egui_phosphor::regular as icon;
use spooly_core::money::MoneyPeriod;
use spooly_core::{FilamentSpool, Id, PrintOutcome, Store};
use std::collections::HashSet;

const GAP: f32 = 12.0;

/// The printer as Bambu Cloud names it, from the newest print that has one.
pub fn printer_name(store: &Store) -> String {
    if let Some(name) = store.settings.printer_name.as_ref().filter(|n| !n.trim().is_empty()) {
        return name.clone();
    }
    let from_history = store.history.iter().filter(|e| !e.device.is_empty()).max_by_key(|e| e.date).map(|e| e.device.clone());
    from_history.or_else(|| store.settings.printer_model.as_ref().map(|m| format!("Bambu Lab {m}"))).unwrap_or_else(|| tr("Printer"))
}

/// What is probably on the AMS Lite: the active spools used most recently, filled up to four
/// with the fullest others.
fn ams_spools(store: &Store) -> Vec<FilamentSpool> {
    let active: Vec<&FilamentSpool> = store.spools.iter().filter(|s| !s.is_archived).collect();
    let mut picked: Vec<FilamentSpool> = vec![];
    let mut history: Vec<_> = store.history.iter().collect();
    history.sort_by(|a, b| b.date.cmp(&a.date));
    for entry in history {
        let Some(id) = entry.assigned_spool_id else { continue };
        if picked.iter().any(|s| s.id == id) {
            continue;
        }
        if let Some(s) = active.iter().find(|s| s.id == id) {
            picked.push((*s).clone());
            if picked.len() == 4 {
                return picked;
            }
        }
    }
    let mut rest: Vec<&FilamentSpool> = active.into_iter().filter(|s| !picked.iter().any(|p| p.id == s.id)).collect();
    rest.sort_by(|a, b| b.remaining_grams.total_cmp(&a.remaining_grams));
    let missing = 4 - picked.len();
    for s in rest.into_iter().take(missing) {
        picked.push(s.clone());
    }
    picked
}

enum Action {
    Tab(Tab),
    Print(Id),
    Spool(Id),
}

pub fn show(app: &mut SpoolyApp, ui: &mut Ui) {
    let subtitle = if let Some(status) = app.sync_status() {
        status
    } else if let Some(e) = &app.sync_error {
        e.clone()
    } else {
        match app.store.settings.last_cloud_sync {
            Some(d) => trf!("Synced {}", i18n::sync_description(d)),
            None => tr("Bambu Cloud not synced"),
        }
    };
    page_header(ui, &printer_name(&app.store), Some(&subtitle), |ui| {
        let enabled = !app.syncing && app.has_cloud_token();
        let tip = tr("Sync now with Bambu Cloud");
        let (clicked, _) = toolbar_buttons(ui, &[(icon::ARROW_CLOCKWISE, &tip, enabled)]);
        if clicked.is_some() {
            app.sync_now();
        }
    });
    let mut action = None;
    let full = ui.available_rect_before_wrap();
    // Fills the window when there is room; scrolls only when the window is very small.
    let stats_h = 84.0;
    let middle_h = 140.0;
    let top_h = (full.height() - 32.0 - stats_h - middle_h - GAP * 2.0).max(210.0);
    let total_h = top_h + middle_h + stats_h + GAP * 2.0;
    let draw = |app: &mut SpoolyApp, ui: &mut Ui, action: &mut Option<Action>| {
        ui.add_space(16.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), total_h), Sense::hover());
        let column = ((rect.width() - GAP * 2.0) / 3.0).max(160.0);
        let top = Rect::from_min_size(rect.min, Vec2::new(rect.width(), top_h));
        let printer_rect = Rect::from_min_max(top.min, Pos2::new(top.right() - column - GAP, top.bottom()));
        let spending_rect = Rect::from_min_max(Pos2::new(top.right() - column, top.top()), top.max);
        printer_tile(app, ui, printer_rect, action);
        spending_tile(app, ui, spending_rect, action);
        let mid_top = top.bottom() + GAP;
        let third = (rect.width() - GAP * 2.0) / 3.0;
        let cell = |i: f32| Rect::from_min_size(Pos2::new(rect.left() + i * (third + GAP), mid_top), Vec2::new(third, middle_h));
        last_print_tile(app, ui, cell(0.0), action);
        queue_tile(app, ui, cell(1.0), action);
        low_stock_tile(app, ui, cell(2.0), action);
        let stats = Rect::from_min_size(Pos2::new(rect.left(), mid_top + middle_h + GAP), Vec2::new(rect.width(), stats_h));
        stats_row(app, ui, stats, action);
        ui.add_space(16.0);
    };
    if full.height() >= total_h + 32.0 {
        draw(app, ui, &mut action);
    } else {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| draw(app, ui, &mut action));
    }
    match action {
        Some(Action::Tab(t)) => app.tab = t,
        Some(Action::Print(id)) => app.open_print(id),
        Some(Action::Spool(id)) => app.open_spool(id),
        None => {}
    }
}

/// A bento tile: the app's card with a heading and a link to another page on the right. The
/// whole tile is clickable and lights up its border on hover. Returns true when it was clicked.
fn bento_tile(ui: &mut Ui, rect: Rect, title: &str, link: &str, tint: Option<Color32>, content: impl FnOnce(&mut Ui)) -> bool {
    let mut clicked = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        let (_, response) = hover_card(ui, tint, 14, |ui| {
            ui.set_min_height(rect.height() - 28.0);
            ui.set_max_height(rect.height() - 28.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            let hovered = ui.rect_contains_pointer(rect);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let (sq, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                ui.painter().rect_filled(sq, 1.5, ACCENT);
                let link_w = ui.painter().layout_no_wrap(format!("{link} ›"), semibold(11.0), Color32::WHITE).size().x + 8.0;
                let title_w = (ui.available_width() - link_w).max(20.0);
                ui.allocate_ui_with_layout(Vec2::new(title_w, 16.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(title).font(rounded(13.0, Weight::Bold))).truncate());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let color = ACCENT_TEXT.gamma_multiply(if hovered { 1.0 } else { 0.78 });
                    ui.label(RichText::new(icon::CARET_RIGHT).font(bold(9.5)).color(color));
                    ui.label(RichText::new(link).font(semibold(11.0)).color(color));
                });
            });
            content(ui);
        });
        clicked = response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    });
    clicked
}

/// A row inside a tile that opens something of its own (a spool): highlighted on hover.
fn hover_row(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut Ui)) -> bool {
    let where_bg = ui.painter().add(egui::Shape::Noop);
    let inner = egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    let rect = inner.response.rect;
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let fill = Color32::from_white_alpha(if r.hovered() { 26 } else { 13 });
    ui.painter().set(where_bg, egui::Shape::rect_filled(rect, CornerRadius::same(8), fill));
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn spool_name(s: &FilamentSpool) -> String {
    format!("{} · {}", i18n::material_name(&s.material), i18n::color_name(&s.color))
}

// MARK: Printer

/// The printer's picture with the spools probably on it; a spool opens its page.
fn printer_tile(app: &SpoolyApp, ui: &mut Ui, rect: Rect, action: &mut Option<Action>) {
    let spools = ams_spools(&app.store);
    let threshold = app.store.low_stock_threshold();
    let mut open_spool = None;
    let clicked = bento_tile(ui, rect, &tr("Recently used spools"), &tr("Library"), None, |ui| {
        let content = ui.available_rect_before_wrap();
        let image_w = 190.0_f32.min(content.width() * 0.45);
        let image_rect = Rect::from_min_size(content.min, Vec2::new(image_w, content.height()));
        widgets::paint_printer(ui, fit_rect(image_rect, 1253.0 / 985.0), app.store.settings.printer_model.as_deref());
        let list = Rect::from_min_max(Pos2::new(image_rect.right() + 14.0, content.top()), content.max);
        if spools.is_empty() {
            ui.painter().text(list.center(), Align2::CENTER_CENTER, tr("No spools in the library"), regular(12.0), TEXT_DIM);
            return;
        }
        let row_h = 30.0;
        let list_h = spools.len() as f32 * row_h + (spools.len() as f32 - 1.0) * 4.0;
        let list = Rect::from_min_size(Pos2::new(list.left(), list.center().y - list_h / 2.0), Vec2::new(list.width(), list_h));
        ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for s in &spools {
                let low = s.remaining_grams < threshold;
                let clicked = hover_row(ui, ("ams", s.id), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        spool_glyph(ui, &s.color, 20.0);
                        let name_w = (ui.available_width() * 0.42).clamp(80.0, 200.0);
                        ui.allocate_ui_with_layout(Vec2::new(name_w, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(spool_name(s)).font(semibold(12.0))).truncate());
                        });
                        let gauge_w = (ui.available_width() - 58.0).max(30.0);
                        let fraction = if s.capacity_grams > 0.0 { s.remaining_grams / s.capacity_grams } else { 0.0 };
                        ui.vertical(|ui| {
                            ui.add_space(7.0);
                            gauge_bar(ui, fraction, if low { AMBER } else { ACCENT }, gauge_w);
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let grams = format!("{} g", s.remaining_grams.floor() as i64);
                            ui.label(RichText::new(grams).size(12.0).color(if low { AMBER } else { TEXT_DIM }));
                        });
                    });
                });
                if clicked {
                    open_spool = Some(s.id);
                }
            }
        });
    });
    if let Some(id) = open_spool {
        *action = Some(Action::Spool(id));
    } else if clicked {
        *action = Some(Action::Tab(Tab::Library));
    }
}

/// The largest rect of the given aspect ratio centred in `outer`.
fn fit_rect(outer: Rect, aspect: f32) -> Rect {
    let w = outer.width().min(outer.height() * aspect);
    Rect::from_center_size(outer.center(), Vec2::new(w, w / aspect))
}

// MARK: Spending

/// This month's filament cost, compared with last month, over a small chart of six months.
fn spending_tile(app: &SpoolyApp, ui: &mut Ui, rect: Rect, action: &mut Option<Action>) {
    let stats = app.store.money_stats(MoneyPeriod::Year);
    let skip = stats.buckets.len().saturating_sub(6);
    let months: Vec<_> = stats.buckets.iter().skip(skip).cloned().collect();
    let this_month = months.last().map(|b| b.cost).unwrap_or(0.0);
    let last_month = if months.len() > 1 { months[months.len() - 2].cost } else { 0.0 };
    let bought = stats.purchase_buckets.last().map(|b| b.cost).unwrap_or(0.0);
    let now = Local::now();
    let title = trf!("{} spending", capitalized(&i18n::month_name(now.month())));
    let clicked = bento_tile(ui, rect, &title, &tr("Expenses"), None, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.label(RichText::new(i18n::euros(this_month)).font(rounded(26.0, Weight::Heavy)));
        let previous = i18n::month_name(if now.month() == 1 { 12 } else { now.month() - 1 });
        if last_month > 0.0 {
            let change = (this_month - last_month) / last_month;
            let up = change >= 0.0;
            let text = trf!("{} compared with {}", format!("{}{}", if up { "+" } else { "" }, i18n::percent(change)), previous);
            let glyph = if up { icon::ARROW_UP_RIGHT } else { icon::ARROW_DOWN_RIGHT };
            let color = if up { AMBER } else { ACCENT_TEXT };
            ui.add(egui::Label::new(RichText::new(format!("{glyph}  {text}")).font(semibold(11.0)).color(color)).truncate());
        } else {
            ui.label(RichText::new(tr("filament used this month")).size(11.0).color(TEXT_DIM));
        }
        ui.add(egui::Label::new(RichText::new(trf!("Spools bought: {}", i18n::euros(bought))).size(11.0).color(TEXT_DIM)).truncate());
        // Six bars, this month in the accent colour, with the month's initial below.
        let chart = ui.available_rect_before_wrap();
        if chart.height() < 40.0 || months.is_empty() {
            return;
        }
        let label_h = 16.0;
        let bars = Rect::from_min_max(chart.min + Vec2::new(0.0, 4.0), Pos2::new(chart.right(), chart.bottom() - label_h));
        let max = months.iter().map(|b| b.cost).fold(0.0_f64, f64::max).max(0.01);
        let slot = bars.width() / months.len() as f32;
        let bar_w = (slot * 0.68).min(28.0);
        for (i, b) in months.iter().enumerate() {
            let cx = bars.left() + slot * (i as f32 + 0.5);
            let h = ((b.cost / max) as f32 * bars.height()).max(if b.cost > 0.0 { 3.0 } else { 0.0 });
            let color = if i == months.len() - 1 { ACCENT } else { ACCENT.gamma_multiply(0.35) };
            if h > 0.0 {
                let r = Rect::from_min_max(Pos2::new(cx - bar_w / 2.0, bars.bottom() - h), Pos2::new(cx + bar_w / 2.0, bars.bottom()));
                ui.painter().rect_filled(r, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, color);
            }
            let letter = i18n::month_letter(b.start.month());
            ui.painter().text(Pos2::new(cx, chart.bottom() - label_h / 2.0), Align2::CENTER_CENTER, letter, regular(10.5), TEXT_DIM);
        }
    });
    if clicked {
        *action = Some(Action::Tab(Tab::Money));
    }
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

// MARK: Last print

fn outcome_color(outcome: PrintOutcome) -> Color32 {
    match outcome {
        PrintOutcome::Completed => ACCENT,
        PrintOutcome::Failed => DANGER,
        PrintOutcome::InProgress => SKY,
        PrintOutcome::Unknown => Color32::GRAY,
    }
}

/// The outcome of a print in a tinted capsule: "✓ Completed".
pub fn outcome_badge(ui: &mut Ui, outcome: PrintOutcome) {
    let (title, glyph) = match outcome {
        PrintOutcome::Completed => (tr("Completed"), icon::CHECK_CIRCLE),
        PrintOutcome::Failed => (tr("Failed"), icon::X_CIRCLE),
        PrintOutcome::InProgress => (tr("Printing"), icon::HOURGLASS_MEDIUM),
        PrintOutcome::Unknown => (tr("Unknown outcome"), icon::QUESTION),
    };
    let color = if outcome == PrintOutcome::Completed { ACCENT_TEXT } else { outcome_color(outcome) };
    let galley = ui.painter().layout_no_wrap(format!("{glyph} {title}"), semibold(10.5), color);
    let size = galley.size() + Vec2::new(14.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(255), outcome_color(outcome).gamma_multiply(0.15));
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
}

fn last_print_tile(app: &SpoolyApp, ui: &mut Ui, rect: Rect, action: &mut Option<Action>) {
    let last = app.store.history.iter().max_by_key(|e| e.date).cloned();
    let tint = last.as_ref().map(|e| outcome_color(e.outcome));
    let clicked = bento_tile(ui, rect, &tr("Last print"), &tr("History"), tint, |ui| {
        let Some(entry) = &last else {
            ui.label(RichText::new(tr("No prints in the history")).size(12.0).color(TEXT_DIM));
            return;
        };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            widgets::cover(ui, entry, 52.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let name = if entry.object_name.is_empty() { tr("(untitled)") } else { entry.object_name.clone() };
                ui.add(egui::Label::new(RichText::new(name).font(semibold(14.0))).wrap());
                let line = format!(
                    "{} · {} · {} g",
                    i18n::relative_day(entry.date),
                    i18n::material_name(&entry.material),
                    entry.grams_used.round() as i64
                );
                ui.label(RichText::new(line).size(11.5).color(TEXT_DIM));
                outcome_badge(ui, entry.outcome);
            });
        });
    });
    if clicked {
        *action = Some(match last {
            Some(e) => Action::Print(e.id),
            None => Action::Tab(Tab::History),
        });
    }
}

// MARK: Queue

fn queue_tile(app: &SpoolyApp, ui: &mut Ui, rect: Rect, action: &mut Option<Action>) {
    let mut pending: Vec<_> = app.store.queue.iter().filter(|q| !q.is_completed).cloned().collect();
    pending.sort_by_key(|q| q.sort_order);
    let clicked = bento_tile(ui, rect, &tr("Next in the queue"), &tr("Queue"), None, |ui| {
        if pending.is_empty() {
            ui.label(RichText::new(tr("Nothing in the queue")).size(12.0).color(TEXT_DIM));
            return;
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        for (i, item) in pending.iter().take(3).enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(6), ACCENT.gamma_multiply(if i == 0 { 0.9 } else { 0.25 }));
                ui.painter().text(r.center(), Align2::CENTER_CENTER, (i + 1).to_string(), rounded(11.0, Weight::Bold), Color32::WHITE);
                ui.add(egui::Label::new(RichText::new(&item.name).size(13.0)).truncate());
            });
        }
        bottom_caption(ui, &if pending.len() == 1 { tr("1 waiting") } else { trf!("{} waiting", pending.len()) });
    });
    if clicked {
        *action = Some(Action::Tab(Tab::Queue));
    }
}

/// A caption pinned to the bottom of a tile.
fn bottom_caption(ui: &mut Ui, text: &str) {
    let rest = ui.available_rect_before_wrap();
    ui.painter().text(Pos2::new(rest.left(), rest.bottom()), Align2::LEFT_BOTTOM, text, regular(10.5), TEXT_DIM);
}

// MARK: Low stock

fn low_stock_tile(app: &SpoolyApp, ui: &mut Ui, rect: Rect, action: &mut Option<Action>) {
    let threshold = app.store.low_stock_threshold();
    let mut low: Vec<_> = app.store.spools.iter().filter(|s| !s.is_archived && s.remaining_grams < threshold).cloned().collect();
    low.sort_by(|a, b| a.remaining_grams.total_cmp(&b.remaining_grams));
    let mut open_spool = None;
    let tint = (!low.is_empty()).then_some(AMBER);
    let clicked = bento_tile(ui, rect, &tr("Running low"), &tr("Library"), tint, |ui| {
        if low.is_empty() {
            ui.label(RichText::new(format!("{} {}", icon::CHECK_CIRCLE, tr("All spools are fine"))).size(12.0).color(TEXT_DIM));
            return;
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        for s in low.iter().take(3) {
            let clicked = hover_row(ui, ("low", s.id), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    spool_glyph(ui, &s.color, 18.0);
                    ui.label(RichText::new(spool_name(s)).font(semibold(12.0)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{} g", s.remaining_grams.floor() as i64)).font(semibold(12.0)).color(AMBER));
                    });
                });
            });
            if clicked {
                open_spool = Some(s.id);
            }
        }
        let t = threshold.round() as i64;
        let caption = if low.len() > 3 { trf!("and {} more · under {} g", low.len() - 3, t) } else { trf!("under {} g", t) };
        bottom_caption(ui, &caption);
    });
    if let Some(id) = open_spool {
        *action = Some(Action::Spool(id));
    } else if clicked {
        *action = Some(Action::Tab(Tab::Library));
    }
}

// MARK: Numbers

struct Stat {
    title: String,
    value: String,
    unit: Option<&'static str>,
    detail: String,
    glyph: &'static str,
    tint: Color32,
    tab: Tab,
}

fn stats_row(app: &SpoolyApp, ui: &mut Ui, rect: Rect, action: &mut Option<Action>) {
    let since = chrono::Utc::now() - chrono::Duration::days(30);
    let recent: Vec<_> = app.store.history.iter().filter(|e| e.date >= since && !e.excluded_from_stock).collect();
    // Prints that really ran, as in the Expenses tab: not the one still printing.
    let finished: Vec<_> = recent.iter().filter(|e| e.outcome != PrintOutcome::InProgress).collect();
    let prints: HashSet<String> = finished.iter().map(|e| e.print_id()).collect();
    let failed: HashSet<String> = finished.iter().filter(|e| e.outcome == PrintOutcome::Failed).map(|e| e.print_id()).collect();
    let success = (!prints.is_empty()).then(|| (prints.len() - failed.len()) as f64 / prints.len() as f64);
    let grams: f64 = recent.iter().map(|e| e.charged_grams()).sum();
    let active: Vec<_> = app.store.spools.iter().filter(|s| !s.is_archived).collect();
    let stock: f64 = active.iter().map(|s| s.remaining_grams).sum();
    let last_30 = tr("last 30 days");
    let tiles = [
        Stat {
            title: tr("Prints"),
            value: prints.len().to_string(),
            unit: None,
            detail: last_30.clone(),
            glyph: icon::PACKAGE,
            tint: ACCENT_TEXT,
            tab: Tab::History,
        },
        Stat {
            title: tr("Filament"),
            value: if grams >= 1000.0 { i18n::number(grams / 1000.0, 1) } else { i18n::number(grams.round(), 0) },
            unit: Some(if grams >= 1000.0 { "kg" } else { "g" }),
            detail: last_30.clone(),
            glyph: icon::CHART_LINE_UP,
            tint: SKY,
            tab: Tab::Money,
        },
        Stat {
            title: tr("Spools"),
            value: active.len().to_string(),
            unit: None,
            detail: trf!("{} kg in stock", i18n::number(stock / 1000.0, 1)),
            glyph: icon::TRAY,
            tint: LIME,
            tab: Tab::Library,
        },
        Stat {
            title: tr("Successful"),
            value: success.map(|s| format!("{}", (s * 100.0).round() as i64)).unwrap_or_else(|| "–".into()),
            unit: success.map(|_| "%"),
            detail: if failed.is_empty() { last_30.clone() } else { trf!("{} failed in 30 days", failed.len()) },
            glyph: icon::SEAL_CHECK,
            tint: if success.unwrap_or(1.0) < 0.8 { AMBER } else { ACCENT_TEXT },
            tab: Tab::History,
        },
    ];
    let w = (rect.width() - GAP * 3.0) / 4.0;
    for (i, stat) in tiles.iter().enumerate() {
        let cell = Rect::from_min_size(Pos2::new(rect.left() + i as f32 * (w + GAP), rect.top()), Vec2::new(w, rect.height()));
        if overview_tile(ui, cell, stat) {
            *action = Some(Action::Tab(stat.tab));
        }
    }
}

/// A big number (with a smaller unit) and its label underneath; the icon in a small rounded badge
/// in the top-right corner. A click opens the page behind the number.
fn overview_tile(ui: &mut Ui, rect: Rect, stat: &Stat) -> bool {
    let mut clicked = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        let (_, r) = hover_card(ui, None, 12, |ui| {
            ui.set_min_height(rect.height() - 24.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            let inner = ui.max_rect();
            let badge = Rect::from_min_size(Pos2::new(inner.right() - 26.0, inner.top()), Vec2::splat(26.0));
            ui.painter().rect_filled(badge, CornerRadius::same(7), stat.tint.gamma_multiply(0.15));
            ui.painter().text(badge.center(), Align2::CENTER_CENTER, stat.glyph, bold(13.0), stat.tint);
            ui.horizontal(|ui| {
                ui.set_height(28.0);
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.label(RichText::new(&stat.value).font(rounded(22.0, Weight::Heavy)).color(stat.tint));
                if let Some(u) = stat.unit {
                    ui.vertical(|ui| {
                        ui.add_space(9.0);
                        ui.label(RichText::new(u).font(rounded(13.0, Weight::Bold)).color(stat.tint));
                    });
                }
            });
            ui.add(egui::Label::new(RichText::new(&stat.title).font(semibold(12.0))).truncate());
            ui.add(egui::Label::new(RichText::new(&stat.detail).size(10.5).color(TEXT_DIM)).truncate());
        });
        clicked = r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    });
    clicked
}
