//! History: one table row per print (from Bambu Cloud and from the .3mf folder), with filament,
//! outcome, date, grams, cost and the spool it was charged to. A multi-filament print is one row
//! with its filaments under it. Everything can be corrected by hand.

use crate::app::SpoolyApp;
use crate::i18n::{self, tr};
use crate::platform;
use crate::theme::*;
use crate::trf;
use crate::widgets;
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use egui_phosphor::regular as icon;
use spooly_core::{HistorySource, Id, PrintHistoryEntry, PrintOutcome};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Failed,
    Unassigned,
    Local,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    Title,
    #[default]
    Date,
    Grams,
}

#[derive(Default)]
pub struct State {
    pub focus: Option<Id>,
    pub filter: Filter,
    pub renaming: Option<(Id, String)>,
    pub sort: SortKey,
    pub ascending: bool,
    /// Multi-filament prints showing their filaments (by row key).
    pub expanded: HashSet<String>,
    /// Selected row: an entry id, or a whole print ("print:" + print id).
    pub selected: Option<String>,
    /// Inline field being edited: (row key, column).
    editing: Option<(String, Column)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Column {
    Title,
    Filament,
    Outcome,
    Date,
    Grams,
    Cost,
    Spool,
}

const COLUMNS: [(Column, f32); 7] = [
    (Column::Title, 200.0),
    (Column::Filament, 130.0),
    (Column::Outcome, 90.0),
    (Column::Date, 100.0),
    (Column::Grams, 110.0),
    (Column::Cost, 80.0),
    (Column::Spool, 50.0),
];

const ROW_HEIGHT: f32 = 32.0;
const HEADER_HEIGHT: f32 = 28.0;

/// One line of the table: a print with one filament, a multi-filament print summarised on one
/// line, or one of its filaments (`slot`, 1-based).
struct Row {
    key: String,
    entries: Vec<PrintHistoryEntry>,
    group: bool,
    slot: Option<usize>,
}

impl Row {
    fn first(&self) -> &PrintHistoryEntry {
        &self.entries[0]
    }
    fn grams(&self) -> f64 {
        self.entries.iter().map(|e| e.grams_used).sum()
    }
}

/// One row per print: the filaments of a multi-filament print become one group row, ordered as
/// the slots.
fn rows(history: &[PrintHistoryEntry]) -> Vec<Row> {
    let mut by_print: HashMap<String, Vec<PrintHistoryEntry>> = HashMap::new();
    for e in history {
        by_print.entry(e.print_id()).or_default().push(e.clone());
    }
    by_print
        .into_iter()
        .map(|(pid, mut entries)| {
            if entries.len() == 1 {
                let e = entries.remove(0);
                Row { key: e.id.to_string(), entries: vec![e], group: false, slot: None }
            } else {
                entries.sort_by(|a, b| natural_cmp(&a.source_id, &b.source_id).then(a.id.to_string().cmp(&b.id.to_string())));
                Row { key: format!("print:{pid}"), entries, group: true, slot: None }
            }
        })
        .collect()
}

/// Compares strings with numbers by value: "plate_2" before "plate_10".
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |s: &str| -> Vec<(String, u64)> {
        let mut parts = vec![];
        let mut text = String::new();
        let mut num = String::new();
        for c in s.chars() {
            if c.is_ascii_digit() {
                num.push(c);
            } else {
                if !num.is_empty() {
                    parts.push((std::mem::take(&mut text), num.parse().unwrap_or(0)));
                    num.clear();
                }
                text.push(c);
            }
        }
        parts.push((text, num.parse().unwrap_or(0)));
        parts
    };
    split(&a.to_lowercase()).cmp(&split(&b.to_lowercase()))
}

pub fn show(app: &mut SpoolyApp, ui: &mut Ui) {
    let count = app.store.print_count();
    let folder = match app.watched_folder() {
        Some(f) => f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        None => tr("No folder linked"),
    };
    page_header(ui, &tr("History"), Some(&format!("{} · {}", trf!("Total prints: {}", count), folder)), |ui| {
        let r = toolbar_button(ui, icon::DOTS_THREE_CIRCLE, &tr("More actions"));
        egui::Popup::menu(&r).show(|ui| more_actions(app, ui));
    });
    if let Some(e) = &app.folder_error {
        ui.add_space(6.0);
        ui.label(RichText::new(e).size(10.5).color(DANGER));
    }

    let filter = app.history.filter;
    let source: Vec<PrintHistoryEntry> = app
        .store
        .history
        .iter()
        .filter(|e| match filter {
            Filter::All => true,
            Filter::Failed => e.outcome == PrintOutcome::Failed,
            Filter::Unassigned => e.assigned_spool_id.is_none() && e.has_known_filament(),
            Filter::Local => e.source == HistorySource::Local3mf,
        })
        .cloned()
        .collect();
    let mut groups = rows(&source);
    let (sort, ascending) = (app.history.sort, app.history.ascending);
    groups.sort_by(|a, b| {
        let o = match sort {
            SortKey::Title => a.first().object_name.to_lowercase().cmp(&b.first().object_name.to_lowercase()),
            SortKey::Date => a.first().date.cmp(&b.first().date),
            SortKey::Grams => a.grams().total_cmp(&b.grams()),
        };
        (if ascending { o } else { o.reverse() }).then(a.key.cmp(&b.key))
    });
    // A filament of a multi-filament print to focus: open its print so the row is there.
    let focus = app.history.focus.take();
    if let Some(id) = focus {
        if let Some(g) = groups.iter().find(|g| g.group && g.entries.iter().any(|e| e.id == id)) {
            app.history.expanded.insert(g.key.clone());
        }
        app.history.selected = Some(id.to_string());
    }
    let mut lines: Vec<Row> = vec![];
    for g in groups {
        let open = g.group && app.history.expanded.contains(&g.key);
        let parts: Vec<Row> = if open {
            g.entries
                .iter()
                .enumerate()
                .map(|(i, e)| Row { key: e.id.to_string(), entries: vec![e.clone()], group: false, slot: Some(i + 1) })
                .collect()
        } else {
            vec![]
        };
        lines.push(g);
        lines.extend(parts);
    }

    // The table spans a little wider than the other pages' content, like an inset table.
    let full = ui.available_rect_before_wrap().expand2(Vec2::new(6.0, 0.0));
    let header = Rect::from_min_size(full.min, Vec2::new(full.width(), HEADER_HEIGHT));
    let widths = column_widths(header.width() - 20.0);
    table_header(app, ui, header, &widths);
    let body = Rect::from_min_max(Pos2::new(full.left(), header.bottom() + 6.0), full.max);
    if lines.is_empty() {
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            let detail = if count == 0 {
                tr("Connect Bambu Cloud in Settings, or choose the folder where you save your .3mf projects.")
            } else {
                tr("No print matches the filter.")
            };
            super::queue::content_unavailable(ui, icon::CLOCK_COUNTER_CLOCKWISE, &tr("No prints"), &detail);
        });
        return;
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        let mut scroll = egui::ScrollArea::vertical().auto_shrink(false);
        if let Some(id) = focus {
            if let Some(i) = lines.iter().position(|l| l.key == id.to_string()) {
                scroll = scroll.vertical_scroll_offset((ROW_HEIGHT * i as f32 - body.height() / 2.0).max(0.0));
            }
        }
        scroll.show_rows(ui, ROW_HEIGHT, lines.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                row(app, ui, &lines[i], i, &widths);
            }
        });
    });
}

/// Column widths for the available width, keeping the ideal proportions.
fn column_widths(width: f32) -> Vec<f32> {
    let ideal: f32 = COLUMNS.iter().map(|(_, w)| w).sum();
    COLUMNS.iter().map(|(_, w)| w * width / ideal).collect()
}

fn column_title(c: Column) -> String {
    match c {
        Column::Title => tr("Print"),
        Column::Filament => tr("Filament"),
        Column::Outcome => tr("Outcome"),
        Column::Date => tr("Date"),
        Column::Grams => tr("Grams"),
        Column::Cost => tr("Cost"),
        Column::Spool => tr("Spool"),
    }
}

fn sort_key(c: Column) -> Option<SortKey> {
    match c {
        Column::Title => Some(SortKey::Title),
        Column::Date => Some(SortKey::Date),
        Column::Grams => Some(SortKey::Grams),
        _ => None,
    }
}

/// Column titles with thin separators between them; a click on a sortable one sorts by it.
fn table_header(app: &mut SpoolyApp, ui: &mut Ui, rect: Rect, widths: &[f32]) {
    ui.painter().hline(rect.x_range(), rect.bottom() + 0.5, Stroke::new(1.0, Color32::from_white_alpha(22)));
    let mut x = rect.left() + 10.0;
    for (i, (column, _)) in COLUMNS.iter().enumerate() {
        let cell = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(widths[i], rect.height()));
        let key = sort_key(*column);
        let sorted = key.is_some() && key == Some(app.history.sort);
        let font = if sorted { semibold(13.0) } else { regular(13.0) };
        ui.painter().text(Pos2::new(cell.left() + 7.0, cell.center().y), Align2::LEFT_CENTER, column_title(*column), font, TEXT);
        if sorted {
            let chevron = if app.history.ascending { icon::CARET_UP } else { icon::CARET_DOWN };
            ui.painter().text(Pos2::new(cell.right() - 10.0, cell.center().y), Align2::CENTER_CENTER, chevron, bold(10.0), TEXT_DIM);
        }
        if i > 0 {
            ui.painter().vline(cell.left(), (cell.top() + 6.0)..=(cell.bottom() - 6.0), Stroke::new(1.0, Color32::from_white_alpha(28)));
        }
        if let Some(k) = key {
            let r = ui.interact(cell, ui.scope_id().with(("history-header", i)), Sense::click());
            if r.clicked() {
                if app.history.sort == k {
                    app.history.ascending = !app.history.ascending;
                } else {
                    app.history.sort = k;
                    app.history.ascending = k == SortKey::Title;
                }
            }
        }
        x += widths[i];
    }
}

fn row(app: &mut SpoolyApp, ui: &mut Ui, line: &Row, index: usize, widths: &[f32]) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::click());
    let selected = app.history.selected.as_deref() == Some(line.key.as_str());
    let bg = rect.shrink2(Vec2::new(0.0, 1.0));
    if selected {
        ui.painter().rect_filled(bg, CornerRadius::same(6), ACCENT.gamma_multiply(0.85));
    } else {
        // Alternating rows, as in an inset macOS table.
        let alpha = if index % 2 == 0 { 6 } else { 14 };
        ui.painter().rect_filled(bg, CornerRadius::same(6), Color32::from_white_alpha(alpha));
    }
    if response.clicked() {
        app.history.selected = Some(line.key.clone());
    }
    let e = line.first().clone();
    response.context_menu(|ui| row_menu(app, ui, line));
    let mut x = rect.left() + 10.0;
    for (i, (column, _)) in COLUMNS.iter().enumerate() {
        let cell = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(widths[i], rect.height())).shrink2(Vec2::new(7.0, 0.0));
        x += widths[i];
        let mut child = ui.new_child(
            egui::UiBuilder::new().max_rect(cell).id_salt((&line.key, i)).layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.set_clip_rect(cell.intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing.x = 4.0;
        let ui = &mut child;
        match (line.group, line.slot, column) {
            (true, _, Column::Title) => {
                let open = app.history.expanded.contains(&line.key);
                let caret = RichText::new(if open { icon::CARET_DOWN } else { icon::CARET_RIGHT }).font(bold(10.0)).color(TEXT_DIM);
                if ui.add(egui::Button::new(caret).frame(false)).clicked() && !app.history.expanded.remove(&line.key) {
                    app.history.expanded.insert(line.key.clone());
                }
                title_cell(app, ui, &e, selected);
            }
            (false, Some(slot), Column::Title) => {
                ui.add_space(22.0);
                ui.label(RichText::new(trf!("Filament {}", slot)).size(13.0).color(TEXT_DIM));
            }
            (false, None, Column::Title) => title_cell(app, ui, &e, selected),
            (true, _, Column::Filament) => {
                for p in &line.entries {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, hex_color(&p.color));
                    resp.on_hover_text(format!("{} · {}", i18n::material_name(&p.material), i18n::color_name(&p.color)));
                }
                ui.label(RichText::new(trf!("{} filaments", line.entries.len())).size(13.0).color(TEXT_DIM));
            }
            (_, _, Column::Filament) => filament_cell(app, ui, &e),
            (_, Some(_), Column::Outcome | Column::Date) => {}
            (_, _, Column::Outcome) => outcome_cell(app, ui, &e),
            (_, _, Column::Date) => {
                ui.label(RichText::new(i18n::date_short(e.date)).size(13.0).color(TEXT_DIM)).on_hover_text(i18n::date_long(e.date));
            }
            (true, _, Column::Grams) => group_grams(ui, line),
            (_, _, Column::Grams) => grams_cell(app, ui, &line.key, &e),
            (true, _, Column::Cost) => group_cost(app, ui, line),
            (_, _, Column::Cost) => cost_cell(app, ui, &e),
            (true, _, Column::Spool) => {
                let missing = line.entries.iter().filter(|p| !app.store.is_assignment_valid(p)).count();
                if missing > 0 {
                    ui.with_layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                        ui.label(RichText::new(icon::QUESTION).size(15.0).color(AMBER))
                            .on_hover_text(trf!("{} filaments without a spool: expand to assign them", missing));
                    });
                }
            }
            (_, _, Column::Spool) => spool_cell(app, ui, &e),
        }
    }
}

fn title_cell(app: &mut SpoolyApp, ui: &mut Ui, e: &PrintHistoryEntry, selected: bool) {
    ui.spacing_mut().item_spacing.x = 8.0;
    widgets::cover(ui, e, 24.0);
    if let Some((id, text)) = &mut app.history.renaming {
        if *id == e.id {
            let r = ui.add(egui::TextEdit::singleline(text).desired_width(ui.available_width()).font(regular(13.0)));
            // Check for the end of the edit *before* asking for focus: requesting it first gives
            // the focus straight back, so Return or a click elsewhere would never commit.
            if r.lost_focus() {
                let (id, text) = app.history.renaming.take().unwrap();
                if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    app.store.rename_entry(id, text.trim());
                }
            } else if !r.has_focus() {
                r.request_focus();
            }
            return;
        }
    }
    let color = if selected {
        Color32::WHITE
    } else if e.outcome == PrintOutcome::Failed {
        Color32::from_rgb(255, 69, 58)
    } else {
        TEXT
    };
    let text = if e.object_name.is_empty() {
        RichText::new(tr("Give it a title…")).color(TEXT_DIM)
    } else {
        RichText::new(&e.object_name).color(color)
    };
    let r = ui.add(egui::Label::new(text.size(13.0)).truncate().sense(Sense::click()));
    if r.on_hover_text(tr("Double-click to rename")).double_clicked() {
        app.history.renaming = Some((e.id, e.object_name.clone()));
    }
}

/// Material and colour; a click opens the choices.
fn filament_cell(app: &mut SpoolyApp, ui: &mut Ui, e: &PrintHistoryEntry) {
    let r = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new(i18n::material_name(&e.material)).size(13.0).color(TEXT_DIM));
            ui.label(RichText::new("·").size(13.0).color(TEXT_DIM));
            let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 3.5, hex_color(&e.color));
            ui.label(RichText::new(i18n::color_name(&e.color)).size(13.0).color(TEXT_DIM));
        })
        .response;
    let r = ui.interact(r.rect, ui.scope_id().with(("filament", e.id)), Sense::click()).on_hover_text(tr("Change the filament"));
    egui::Popup::menu(&r).show(|ui| {
        ui.label(small_dim(tr("Material")));
        for m in super::library::MATERIALS {
            if ui.selectable_label(e.material == m, m).clicked() {
                app.store.set_filament(e.id, Some(m), None);
                ui.close();
            }
        }
        ui.separator();
        ui.label(small_dim(tr("Color")));
        ui.horizontal_wrapped(|ui| {
            ui.set_max_width(200.0);
            for (name, hex) in spooly_core::color::SWATCHES {
                let hex = format!("#{hex}");
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                ui.painter().circle_filled(rect.center(), 9.0, hex_color(&hex));
                if resp.on_hover_text(tr(name)).clicked() {
                    app.store.set_filament(e.id, None, Some(&hex));
                    ui.close();
                }
            }
        });
    });
}

/// Clickable outcome: switches between success and failure. Right click goes back to what the
/// imports report.
fn outcome_cell(app: &mut SpoolyApp, ui: &mut Ui, e: &PrintHistoryEntry) {
    let (title, color, next) = match e.outcome {
        PrintOutcome::Failed => (tr("Failed"), Color32::from_rgb(255, 69, 58), PrintOutcome::Completed),
        PrintOutcome::InProgress => (tr("Printing"), Color32::from_rgb(255, 159, 10), PrintOutcome::Completed),
        _ => (tr("Success"), ACCENT_TEXT, PrintOutcome::Failed),
    };
    let tip = if next == PrintOutcome::Failed { tr("Mark as failed") } else { tr("Mark as successful") };
    let galley = ui.painter().layout_no_wrap(title, semibold(10.5), color);
    let (rect, r) = ui.allocate_exact_size(Vec2::new(14.0 + 7.0 + galley.size().x, 16.0), Sense::click());
    let r = r.on_hover_text(tip);
    let c = Pos2::new(rect.left() + 7.0, rect.center().y);
    paint_outcome_icon(ui.painter(), c, e.outcome, color);
    ui.painter().galley(Pos2::new(rect.left() + 21.0, rect.center().y - galley.size().y / 2.0), galley, color);
    if r.clicked() {
        app.store.correct_outcome(e.id, next);
    }
    if e.outcome_edited_manually {
        r.context_menu(|ui| {
            if ui.button(tr("Back to the automatic outcome")).clicked() {
                app.store.reset_outcome(e.id);
                ui.close();
            }
        });
    }
}

/// SF Symbols' "checkmark.circle.fill" / "exclamationmark.triangle.fill" / "clock.fill".
fn paint_outcome_icon(painter: &egui::Painter, c: Pos2, outcome: PrintOutcome, color: Color32) {
    let dark = Color32::from_rgb(30, 31, 33);
    match outcome {
        PrintOutcome::Failed => {
            let pts = vec![Pos2::new(c.x, c.y - 6.5), Pos2::new(c.x + 7.0, c.y + 5.5), Pos2::new(c.x - 7.0, c.y + 5.5)];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
            painter.line_segment([Pos2::new(c.x, c.y - 2.5), Pos2::new(c.x, c.y + 1.5)], Stroke::new(1.6, dark));
            painter.circle_filled(Pos2::new(c.x, c.y + 3.6), 0.9, dark);
        }
        PrintOutcome::InProgress => {
            painter.circle_filled(c, 6.5, color);
            painter.line_segment([c, Pos2::new(c.x, c.y - 4.0)], Stroke::new(1.5, dark));
            painter.line_segment([c, Pos2::new(c.x + 3.0, c.y)], Stroke::new(1.5, dark));
        }
        _ => {
            painter.circle_filled(c, 6.5, color);
            let pts = vec![Pos2::new(c.x - 3.0, c.y + 0.2), Pos2::new(c.x - 0.8, c.y + 2.5), Pos2::new(c.x + 3.2, c.y - 2.3)];
            painter.add(egui::Shape::line(pts, Stroke::new(1.7, dark)));
        }
    }
}

/// An inline editable number: the value as text; a click turns it into a field.
fn inline_number(app: &mut SpoolyApp, ui: &mut Ui, key: &str, column: Column, display: RichText, value: f64, width: f32) -> Option<f64> {
    let editing = app.history.editing.as_ref().is_some_and(|(k, c)| k == key && *c == column);
    if editing {
        let id = ui.scope_id().with(("inline", key, format!("{column:?}")));
        let first_frame = ui.data(|d| d.get_temp::<bool>(id.with("opened"))).is_none();
        if first_frame {
            ui.data_mut(|d| d.insert_temp(id.with("opened"), true));
            ui.memory_mut(|m| m.request_focus(id.with("edit")));
        }
        let r = widgets::commit_number(ui, id, value, width);
        let focused = ui.memory(|m| m.has_focus(id.with("edit")));
        if r.is_some() || (!focused && !first_frame) {
            app.history.editing = None;
            ui.data_mut(|d| d.remove::<bool>(id.with("opened")));
        }
        return r;
    }
    let r = ui.add(egui::Label::new(display).sense(Sense::click())).on_hover_text(tr("Click to edit"));
    if r.clicked() {
        app.history.editing = Some((key.to_string(), column));
    }
    None
}

/// Failed prints are charged only the grams entered as wasted; everything else shows the planned
/// weight.
fn grams_cell(app: &mut SpoolyApp, ui: &mut Ui, key: &str, e: &PrintHistoryEntry) {
    if e.outcome == PrintOutcome::Failed && !e.excluded_from_stock {
        ui.label(RichText::new(tr("wasted")).size(10.0).color(TEXT_DIM));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label("g");
            let wasted = e.wasted_grams.unwrap_or(0.0);
            let id = ui.scope_id().with(("wasted", e.id));
            // A borderless field, as the Swift table's inline text field.
            ui.visuals_mut().extreme_bg_color = Color32::TRANSPARENT;
            if let Some(text) = widgets::commit_text(ui, id, &i18n::editable(wasted), 44.0, "0") {
                let value = if text.trim().is_empty() { None } else { spooly_core::color::parse_decimal(&text) };
                app.store.set_wasted_grams(e.id, value);
            }
            if e.wasted_grams.unwrap_or(0.0) > e.grams_used + 0.5 {
                ui.label(RichText::new(icon::WARNING).size(10.0).color(Color32::from_rgb(255, 159, 10)))
                    .on_hover_text(trf!("More than the whole model weighs ({}): check the value", i18n::grams_1(e.grams_used)));
            }
        });
        return;
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let dim = e.excluded_from_stock || e.outcome == PrintOutcome::InProgress;
        let mut text = RichText::new(format!("{:.1} g", e.grams_used)).size(13.0).color(if dim { TEXT_DIM } else { TEXT });
        if e.excluded_from_stock {
            text = text.strikethrough();
        }
        if let Some(g) = inline_number(app, ui, key, Column::Grams, text, e.grams_used, 56.0) {
            app.store.set_planned_grams(e.id, g);
        }
    });
}

fn group_grams(ui: &mut Ui, line: &Row) {
    let failed = line.first().outcome == PrintOutcome::Failed;
    let total = if failed { line.entries.iter().map(|e| e.charged_grams()).sum() } else { line.grams() };
    let excluded = line.entries.iter().all(|e| e.excluded_from_stock);
    let dim = excluded || failed || line.first().outcome == PrintOutcome::InProgress;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let mut text = RichText::new(format!("{total:.1} g")).size(13.0).color(if dim { TEXT_DIM } else { TEXT });
        if excluded {
            text = text.strikethrough();
        }
        ui.label(text).on_hover_text(if failed {
            tr("Grams wasted in total: enter them on each filament")
        } else {
            tr("Total of the filaments: expand to edit them one by one")
        });
    });
}

/// Filament cost of the charged grams; a hint instead when the spool or its price is missing.
fn cost_cell(app: &mut SpoolyApp, ui: &mut Ui, e: &PrintHistoryEntry) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if let Some(c) = app.store.cost_of(e) {
            let charged = e.charged_grams() > 0.0;
            ui.label(RichText::new(i18n::euros(c)).size(13.0).color(if charged { TEXT } else { TEXT_DIM }));
        } else if e.charged_grams() > 0.0 {
            let hint = if app.store.costing_spool(e).is_none() {
                tr("Assign a spool to see the cost")
            } else {
                tr("Add the spool's price to see the cost")
            };
            ui.label(RichText::new("– €").size(13.0).color(TEXT_FAINT)).on_hover_text(hint);
        }
    });
}

fn group_cost(app: &mut SpoolyApp, ui: &mut Ui, line: &Row) {
    let charged: Vec<_> = line.entries.iter().filter(|e| e.charged_grams() > 0.0).collect();
    if charged.is_empty() {
        return;
    }
    let costs: Vec<Option<f64>> = charged.iter().map(|e| app.store.cost_of(e)).collect();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if costs.iter().all(Option::is_some) {
            ui.label(RichText::new(i18n::euros(costs.iter().flatten().sum())).size(13.0));
        } else {
            ui.label(RichText::new("– €").size(13.0).color(TEXT_FAINT))
                .on_hover_text(tr("Assign a spool with a price to each filament to see the cost"));
        }
    });
}

/// The spool the print was charged to, as a cylinder in its colour; a click changes it.
fn spool_cell(app: &mut SpoolyApp, ui: &mut Ui, e: &PrintHistoryEntry) {
    let spool = e.assigned_spool_id.and_then(|id| app.store.spools.iter().find(|s| s.id == id)).cloned();
    let cell = ui.max_rect();
    let center = cell.center();
    let r = ui.interact(Rect::from_center_size(center, Vec2::splat(22.0)), ui.scope_id().with(("spool", e.id)), Sense::click());
    match &spool {
        Some(s) => {
            paint_cylinder(ui.painter(), center, ACCENT_TEXT);
            r.clone().on_hover_text(trf!("Charged to {}: click to correct", widgets::spool_line(s)));
        }
        None => {
            ui.painter().text(center, Align2::CENTER_CENTER, icon::QUESTION, regular(16.0), AMBER);
            r.clone().on_hover_text(tr("Assign spool"));
        }
    }
    egui::Popup::menu(&r).show(|ui| {
        if let Some(id) = widgets::spool_choices(ui, &app.store, e) {
            app.store.assign_spool(id, e.id);
        }
        ui.separator();
        projects_menu(app, ui, e);
        let label = if e.excluded_from_stock { tr("Count in the spool") } else { tr("Do not count in the spool") };
        if ui.button(label).clicked() {
            app.store.set_excluded_from_stock(&[e.id], !e.excluded_from_stock);
            ui.close();
        }
    });
}

/// SF Symbols' "cylinder.fill": a filled can with a lighter top.
fn paint_cylinder(painter: &egui::Painter, center: Pos2, color: Color32) {
    let w = 13.0;
    let h = 15.0;
    let body = Rect::from_center_size(center, Vec2::new(w, h));
    let cap = 2.6;
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(body.left(), body.top() + cap), body.max),
        CornerRadius { nw: 0, ne: 0, sw: 6, se: 6 },
        color,
    );
    let top = egui::epaint::EllipseShape::filled(Pos2::new(center.x, body.top() + cap), Vec2::new(w / 2.0, cap), color);
    painter.add(top);
    let rim = egui::epaint::EllipseShape::stroke(
        Pos2::new(center.x, body.top() + cap),
        Vec2::new(w / 2.0 - 0.5, cap - 0.5),
        Stroke::new(1.0, Color32::from_black_alpha(70)),
    );
    painter.add(rim);
}

/// Puts the print in a project of the Expenses tab, or takes it out.
fn projects_menu(app: &mut SpoolyApp, ui: &mut Ui, e: &PrintHistoryEntry) {
    if app.store.projects.is_empty() {
        return;
    }
    let projects = app.store.projects.clone();
    ui.menu_button(tr("Projects"), |ui| {
        for p in &projects {
            let inside = app.store.member_prints(p).contains(&e.print_id());
            let label = if inside { format!("✓ {}", p.name) } else { p.name.clone() };
            if ui.button(label).clicked() {
                app.store.set_prints(&HashSet::from([e.print_id()]), !inside, p.id);
                ui.close();
            }
        }
    });
}

/// Right click on a row: rename, assign, count it or leave it out, show the file.
fn row_menu(app: &mut SpoolyApp, ui: &mut Ui, line: &Row) {
    let e = line.first().clone();
    let ids: Vec<Id> = line.entries.iter().map(|e| e.id).collect();
    if !line.group {
        if ui.button(tr("Rename")).clicked() {
            app.history.renaming = Some((e.id, e.object_name.clone()));
            ui.close();
        }
        ui.menu_button(tr("Assign to"), |ui| {
            if let Some(id) = widgets::spool_choices(ui, &app.store, &e) {
                app.store.assign_spool(id, e.id);
            }
        });
    } else {
        ui.menu_button(tr("Assign to"), |ui| {
            let mut spools: Vec<_> = app.store.spools.iter().filter(|s| !s.is_archived).cloned().collect();
            spools.sort_by_key(|s| s.number);
            for s in spools {
                if ui.button(widgets::spool_line(&s)).clicked() {
                    app.store.assign_spool_to_entries(s.id, &ids);
                    ui.close();
                }
            }
        });
    }
    ui.separator();
    let all_excluded = line.entries.iter().all(|e| e.excluded_from_stock);
    let label = if all_excluded { tr("Count in the spool") } else { tr("Do not count in the spool") };
    if ui.button(label).clicked() {
        app.store.set_excluded_from_stock(&ids, !all_excluded);
        ui.close();
    }
    if e.source == HistorySource::Local3mf {
        let path = std::path::PathBuf::from(PrintHistoryEntry::base_source_id(&e.source_id));
        if path.exists() && ui.button(tr("Show the file")).clicked() {
            platform::reveal(&path);
            ui.close();
        }
    }
    if let Some(spool) = e.assigned_spool_id {
        if ui.button(tr("Open the spool")).clicked() {
            app.open_spool(spool);
            ui.close();
        }
    }
}

/// The toolbar's ⋯ menu.
fn more_actions(app: &mut SpoolyApp, ui: &mut Ui) {
    if ui.button(tr("Choose the Bambu Studio projects folder…")).clicked() {
        ui.close();
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            app.set_bambu_folder(folder);
        }
    }
    if ui.button(tr("Import a .3mf file manually…")).clicked() {
        ui.close();
        if let Some(file) = rfd::FileDialog::new().add_filter("3MF", &["3mf"]).pick_file() {
            app.import_file(file);
        }
    }
    if ui.button(tr("Assign the spools again")).clicked() {
        ui.close();
        let n = app.store.reassign_automatically();
        app.alert = Some(crate::app::Alert::info(tr("History"), trf!("{} prints changed spool.", n)));
    }
    if app.has_cloud_token() && ui.add_enabled(!app.syncing, egui::Button::new(tr("Sync now"))).clicked() {
        ui.close();
        app.sync_now();
    }
    ui.separator();
    ui.menu_button(tr("Show"), |ui| {
        for (f, label) in [
            (Filter::All, tr("All")),
            (Filter::Failed, tr("Failed")),
            (Filter::Unassigned, tr("Without spool")),
            (Filter::Local, tr("From .3mf")),
        ] {
            if ui.selectable_label(app.history.filter == f, label).clicked() {
                app.history.filter = f;
                ui.close();
            }
        }
    });
}
