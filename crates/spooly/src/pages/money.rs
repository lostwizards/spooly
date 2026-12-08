//! Expenses: what the prints cost (from the price of the spools they used), month by month,
//! by model, by material, and grouped into projects.

use crate::app::SpoolyApp;
use crate::i18n::{self, tr};
use crate::theme::*;
use crate::trf;
use crate::widgets;
use chrono::Datelike;
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use egui_phosphor::regular as icon;
use spooly_core::money::{Bucket, MoneyPeriod, MoneyStats, PrintGroupCost, PrintLine, ProjectStats, Slice};
use spooly_core::Id;
use std::collections::HashSet;

/// The green of the Swift charts and bars, as it renders on the dark card.
const BAR_GREEN: Color32 = Color32::from_rgb(76, 175, 80);
const CARD_STROKE: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupSort {
    #[default]
    Cost,
    Prints,
    Grams,
}

pub struct State {
    pub period: MoneyPeriod,
    pub editing_project: Option<Id>,
    pub new_extra: (String, String),
    pub group_search: String,
    /// The chart shows the spools bought instead of the filament used.
    pub show_purchases: bool,
    pub group_sort: GroupSort,
    pub show_all_groups: bool,
    /// Rows opened to show their prints (projects, models, materials).
    pub expanded: HashSet<String>,
}

impl Default for State {
    fn default() -> Self {
        State {
            period: MoneyPeriod::All,
            editing_project: None,
            new_extra: Default::default(),
            group_search: String::new(),
            show_purchases: false,
            group_sort: GroupSort::Cost,
            show_all_groups: false,
            expanded: HashSet::new(),
        }
    }
}

fn period_name(p: MoneyPeriod) -> String {
    match p {
        MoneyPeriod::All => tr("All time"),
        MoneyPeriod::Year => tr("12 months"),
        MoneyPeriod::Month => tr("30 days"),
    }
}

pub fn show(app: &mut SpoolyApp, ui: &mut Ui) {
    if let Some(id) = app.money.editing_project {
        if app.store.projects.iter().any(|p| p.id == id) {
            return project_editor(app, ui, id);
        }
        app.money.editing_project = None;
    }
    let period = app.money.period;
    let stats = app.store.money_stats(period);
    page_header(ui, &tr("Expenses"), None, |_| {});
    let options: Vec<_> = [MoneyPeriod::All, MoneyPeriod::Year, MoneyPeriod::Month].iter().map(|p| (*p, period_name(*p))).collect();
    let size = toolbar_segmented_size(ui, &options);
    toolbar_center(ui, size, |ui| toolbar_segmented(ui, &mut app.money.period, &options));
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.add_space(20.0);
        ui.spacing_mut().item_spacing.y = 14.0;
        if app.store.spools.iter().all(|s| s.price.is_none()) {
            ui.label(
                RichText::new(format!(
                    "{}  {}",
                    icon::INFO,
                    tr("No spool has a price: add it from the Library (Edit) to see what the prints cost.")
                ))
                .size(12.0)
                .color(TEXT_DIM),
            );
        }
        tiles(ui, &stats);
        let projects = app.store.project_stats(period);
        projects_card(app, ui, &projects, stats.total);
        chart(app, ui, &stats, period);
        top_groups(app, ui, &stats);
        insights(ui, &stats, period);
        if !stats.by_material.is_empty() {
            money_card(ui, icon::STACK, &tr("By material"), |_| {}, |ui| slice_bars(app, ui, &stats.by_material, stats.total));
        }
        if stats.uncosted_count > 0 {
            let text = if stats.uncosted_count == 1 {
                trf!("1 print ({}) has no cost: assign it a spool with a price.", i18n::grams(stats.uncosted_grams))
            } else {
                trf!(
                    "{} prints ({}) have no cost: assign them to a spool with a price.",
                    stats.uncosted_count,
                    i18n::grams(stats.uncosted_grams)
                )
            };
            ui.label(RichText::new(format!("{}  {}", icon::WARNING_CIRCLE, text)).size(10.0).color(TEXT_DIM));
        }
        ui.add_space(10.0);
    });
}

// MARK: - Building blocks

/// A card with an icon and title on top and an optional control at the trailing end.
fn money_card<R>(ui: &mut Ui, glyph: &str, title: &str, accessory: impl FnOnce(&mut Ui), content: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, CARD_STROKE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.horizontal(|ui| {
                ui.set_min_height(24.0);
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(glyph).size(15.0).color(TEXT));
                ui.label(RichText::new(title).font(bold(13.0)).color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), accessory);
            });
            content(ui)
        })
        .inner
}

fn stat_tile(ui: &mut Ui, width: f32, title: &str, value: &str, detail: Option<&str>, tip: Option<&str>) {
    let r = ui
        .allocate_ui_with_layout(Vec2::new(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            egui::Frame::new()
                .fill(CARD)
                .stroke(Stroke::new(1.0, CARD_STROKE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_width(width - 24.0);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(RichText::new(title).size(10.0).color(TEXT_DIM));
                    ui.add(egui::Label::new(RichText::new(value).font(semibold(17.0))).truncate());
                    ui.add(
                        egui::Label::new(RichText::new(detail.unwrap_or(" ")).font(sf(10.0, Weight::Medium)).color(TEXT_DIM)).truncate(),
                    );
                });
        })
        .response;
    if let Some(t) = tip {
        r.on_hover_text(t);
    }
}

/// A segmented picker as on a card: the selected segment filled with the accent colour.
fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, String)]) {
    let font = regular(13.0);
    let galleys: Vec<_> = options.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.clone(), font.clone(), TEXT)).collect();
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 22.0).collect();
    let height = 24.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(widths.iter().sum(), height), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(6), Color32::from_white_alpha(18));
    let mut x = rect.left();
    let selected = options.iter().position(|(o, _)| o == value);
    for (i, galley) in galleys.into_iter().enumerate() {
        let cell = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(widths[i], height));
        x += widths[i];
        let r = ui.interact(cell, ui.scope_id().with(("segment", i, &options[0].1)), Sense::click());
        let on = selected == Some(i);
        if on {
            ui.painter().rect_filled(cell, CornerRadius::same(6), BAR_GREEN);
        } else if i > 0 && selected != Some(i - 1) {
            ui.painter().vline(cell.left(), (cell.top() + 6.0)..=(cell.bottom() - 6.0), Stroke::new(1.0, Color32::from_white_alpha(40)));
        }
        let color = if on { Color32::WHITE } else { TEXT };
        ui.painter().galley(cell.center() - galley.size() / 2.0, galley, color);
        if r.clicked() {
            *value = options[i].0;
        }
    }
}

/// The period picker in the window toolbar: a glass capsule with a white pill on the selection.
fn toolbar_segment_width<T>(ui: &Ui, options: &[(T, String)]) -> f32 {
    let font = sf(13.0, Weight::Medium);
    options.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.clone(), font.clone(), TEXT).size().x + 44.0).fold(0.0_f32, f32::max)
}

fn toolbar_segmented_size<T>(ui: &Ui, options: &[(T, String)]) -> Vec2 {
    Vec2::new(toolbar_segment_width(ui, options) * options.len() as f32 + 8.0, 36.0)
}

fn toolbar_segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, String)]) {
    let font = sf(13.0, Weight::Medium);
    let segment = toolbar_segment_width(ui, options);
    let (rect, _) = ui.allocate_exact_size(toolbar_segmented_size(ui, options), Sense::hover());
    paint_glass(ui.painter(), rect);
    for (i, (option, label)) in options.iter().enumerate() {
        let cell = Rect::from_min_size(Pos2::new(rect.left() + 4.0 + segment * i as f32, rect.top() + 4.0), Vec2::new(segment, 28.0));
        let r = ui.interact(cell, ui.scope_id().with(("period", i)), Sense::click());
        let on = *value == *option;
        if on {
            ui.painter().rect_filled(cell, CornerRadius::same(14), Color32::from_gray(236));
        } else if r.hovered() {
            ui.painter().rect_filled(cell, CornerRadius::same(14), Color32::from_white_alpha(12));
        }
        let color = if on { Color32::from_gray(20) } else { Color32::from_gray(238) };
        ui.painter().text(cell.center(), Align2::CENTER_CENTER, label, font.clone(), color);
        if r.clicked() {
            *value = *option;
        }
    }
}

/// Thin capsule: `fraction` of the row's width, at least a dot.
fn cost_bar(ui: &mut Ui, fraction: f64) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(3), Color32::from_white_alpha(18));
    let w = (rect.width() * fraction.clamp(0.0, 1.0) as f32).max(4.0);
    ui.painter().rect_filled(Rect::from_min_size(rect.min, Vec2::new(w, 6.0)), CornerRadius::same(3), BAR_GREEN);
}

fn chevron(ui: &mut Ui, open: bool) {
    ui.label(RichText::new(if open { icon::CARET_DOWN } else { icon::CARET_RIGHT }).font(bold(9.0)).color(TEXT_FAINT));
}

fn toggle(app: &mut SpoolyApp, key: &str) {
    if !app.money.expanded.remove(key) {
        app.money.expanded.insert(key.to_string());
    }
}

/// The prints behind a row: date, title, grams and cost.
fn print_lines(ui: &mut Ui, lines: &[PrintLine]) {
    ui.spacing_mut().item_spacing.y = 3.0;
    for line in lines {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_sized([84.0, 14.0], egui::Label::new(RichText::new(i18n::date_short(line.date())).size(10.0).color(TEXT_DIM)));
            if line.failed {
                ui.label(RichText::new(icon::WARNING).size(10.0).color(Color32::from_rgb(255, 69, 58))).on_hover_text(tr("Failed"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let cost = if line.is_costed { i18n::euros(line.cost) } else { "– €".into() };
                ui.add_sized(
                    [70.0, 14.0],
                    egui::Label::new(RichText::new(cost).size(10.0).color(if line.is_costed { TEXT } else { TEXT_DIM })),
                );
                ui.label(RichText::new(format!("{:.1} g", line.grams)).size(10.0).color(TEXT_DIM));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let name = if line.entry.object_name.is_empty() { tr("(untitled)") } else { line.entry.object_name.clone() };
                    ui.add(egui::Label::new(RichText::new(name).size(10.0)).truncate());
                });
            });
        });
    }
}

// MARK: - Tiles

fn tiles(ui: &mut Ui, s: &MoneyStats) {
    let spools_detail = if s.spools_without_price > 0 {
        trf!("{} spools without a price", s.spools_without_price)
    } else if s.spools_bought == 1 {
        tr("1 spool ordered")
    } else {
        trf!("{} spools ordered", s.spools_bought)
    };
    let waste_detail = match s.finished_spools_counted {
        0 => tr("no finished spool with a price"),
        1 => trf!("{} · 1 finished spool", i18n::grams(s.waste_estimate_grams)),
        n => trf!("{} · {} finished spools", i18n::grams(s.waste_estimate_grams), n),
    };
    let items: [(String, String, Option<String>, Option<String>); 6] = [
        (
            tr("Filament used"),
            i18n::euros(s.total),
            Some(trf!("{} printed", i18n::grams(s.costed_grams + s.uncosted_grams))),
            Some(tr("Value of the filament the period's prints used, at the spool's price per gram")),
        ),
        (
            tr("Spent on spools"),
            i18n::euros(s.invested),
            Some(spools_detail),
            Some(tr("Prices of the spools ordered in the period, by order date (archived ones too)")),
        ),
        (tr("Prints"), s.print_count.to_string(), (s.failed_count > 0).then(|| trf!("{} of them failed", s.failed_count)), None),
        (
            tr("Average per print"),
            s.average_per_print().map(i18n::euros).unwrap_or_else(|| "–".into()),
            s.average_per_kg().map(|k| trf!("{}/kg on average", i18n::euros(k))),
            None,
        ),
        (
            tr("Lost to failures"),
            i18n::euros(s.failed_cost),
            (s.total > 0.0).then(|| trf!("{} of spending", i18n::percent(s.failed_cost / s.total))),
            Some(tr("Wasted grams entered by hand in History for the failed prints")),
        ),
        (
            tr("Total wasted (estimate)"),
            if s.finished_spools_counted > 0 { i18n::euros(s.waste_estimate) } else { "–".into() },
            Some(waste_detail),
            Some(tr("Worked out from the finished spools: what they held at the start minus the weight of the successful prints. Includes failed prints, purges and tests, even without the wasted grams.")),
        ),
    ];
    // An adaptive grid with 150 pt minimum columns, as the Swift LazyVGrid.
    let gap = 10.0;
    let available = ui.available_width();
    let per_row = (((available + gap) / (150.0 + gap)).floor() as usize).clamp(1, items.len());
    let width = (available - gap * (per_row as f32 - 1.0)) / per_row as f32;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = gap;
        for row in items.chunks(per_row) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (t, v, d, tip) in row {
                    stat_tile(ui, width, t, v, d.as_deref(), tip.as_deref());
                }
            });
        }
    });
}

// MARK: - Projects

fn projects_card(app: &mut SpoolyApp, ui: &mut Ui, projects: &[ProjectStats], filament_total: f64) {
    let mut create = false;
    money_card(
        ui,
        icon::FOLDER_SIMPLE,
        &tr("Projects"),
        |ui| {
            let label = RichText::new(format!("{}  {}", icon::PLUS, tr("New project"))).size(12.0).color(ACCENT_TEXT);
            let button = egui::Button::new(label)
                .fill(Color32::from_white_alpha(8))
                .corner_radius(CornerRadius::same(5))
                .min_size(Vec2::new(0.0, 22.0));
            if ui.add(button).clicked() {
                create = true;
            }
        },
        |ui| {
            if projects.is_empty() {
                ui.label(
                    RichText::new(tr(
                        "Create a project and add the prints that belong to it, to see what it costs and how much filament it uses.",
                    ))
                    .size(10.0)
                    .color(TEXT_DIM),
                );
            }
            ui.spacing_mut().item_spacing.y = 14.0;
            for p in projects {
                project_row(app, ui, p, filament_total);
            }
        },
    );
    if create {
        let id = app.store.create_project(&tr("New project"));
        app.money.editing_project = Some(id);
    }
}

fn delete_project_alert(app: &mut SpoolyApp, id: Id, name: &str) {
    app.alert = Some(crate::app::Alert {
        title: trf!("Delete {}?", name),
        message: tr("The prints stay in the history: only the project goes, with the costs added by hand."),
        action: Some((tr("Delete"), Box::new(move |app: &mut SpoolyApp| app.store.delete_project(id)))),
        close_label: tr("Cancel"),
    });
}

fn project_row(app: &mut SpoolyApp, ui: &mut Ui, p: &ProjectStats, filament_total: f64) {
    let key = format!("project:{}", p.project.id);
    let open = app.money.expanded.contains(&key);
    let mut parts = vec![if p.lines.len() == 1 { tr("1 print") } else { trf!("{} prints", p.lines.len()) }, i18n::grams(p.grams)];
    if p.failed_count > 0 {
        parts.push(trf!("{} of them failed", p.failed_count));
    }
    if filament_total > 0.0 && p.prints_cost > 0.0 {
        parts.push(trf!("{} of filament spending", i18n::percent(p.prints_cost / filament_total)));
    }
    // The row's click is registered below its contents, so the ⋯ menu and the caret keep theirs.
    let row = ui.scope_builder(egui::UiBuilder::new().id_salt(&key).sense(Sense::click()), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            match p.cover() {
                Some(e) => widgets::cover(ui, e, 34.0),
                None => {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, icon::FOLDER_SIMPLE, regular(18.0), TEXT_DIM);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let more = ui
                    .add(egui::Button::new(RichText::new(icon::DOTS_THREE_CIRCLE).size(17.0).color(ACCENT_TEXT)).frame(false))
                    .on_hover_text(tr("More actions"));
                egui::Popup::menu(&more).show(|ui| {
                    if ui.button(tr("Edit")).clicked() {
                        app.money.editing_project = Some(p.project.id);
                        ui.close();
                    }
                    if ui.button(RichText::new(tr("Delete")).color(DANGER)).clicked() {
                        delete_project_alert(app, p.project.id, &p.project.name);
                        ui.close();
                    }
                });
                let caret = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
                if ui.add(egui::Button::new(RichText::new(caret).font(bold(11.0)).color(TEXT_DIM)).frame(false)).clicked() {
                    toggle(app, &key);
                }
                ui.label(RichText::new(i18n::euros(p.total())).font(semibold(15.0)));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let name = if p.project.name.is_empty() { tr("(no name)") } else { p.project.name.clone() };
                        ui.add(egui::Label::new(RichText::new(name).font(sf(13.0, Weight::Medium))).truncate());
                        ui.add(egui::Label::new(RichText::new(parts.join(" · ")).size(10.0).color(TEXT_DIM)).truncate());
                    });
                });
            });
        })
    });
    if row.response.clicked() {
        toggle(app, &key);
    }
    if !open {
        return;
    }
    ui.horizontal(|ui| {
        ui.add_space(44.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            if p.lines.is_empty() && p.extras.is_empty() {
                ui.label(RichText::new(tr("No prints in this period.")).size(10.0).color(TEXT_DIM));
                if ui.button(tr("Add prints")).clicked() {
                    app.money.editing_project = Some(p.project.id);
                }
            }
            if !p.filaments.is_empty() {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    for f in &p.filaments {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{} · {}", f.material, f.color)).size(10.0));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(i18n::grams(f.grams)).size(10.0).color(TEXT_DIM));
                            });
                        });
                    }
                });
            }
            if p.project.detects_gridfinity && p.prints_cost > 0.0 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    for (t, v) in [(tr("Baseplate"), p.baseplates_cost), (tr("Bins and accessories"), p.prints_cost - p.baseplates_cost)] {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new(t).size(10.0).color(TEXT_DIM));
                            ui.label(RichText::new(i18n::euros(v)).font(semibold(12.0)));
                        });
                    }
                });
            }
            if !p.lines.is_empty() {
                ui.separator();
                print_lines(ui, &p.lines);
            }
            if !p.extras.is_empty() {
                ui.separator();
                for x in &p.extras {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon::HAND_POINTING).size(10.0).color(TEXT_DIM));
                        ui.label(RichText::new(&x.name).size(10.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(i18n::euros(x.cost)).size(10.0));
                        });
                    });
                }
            }
            if p.uncosted_grams >= 0.5 {
                ui.label(
                    RichText::new(trf!("{} without a cost: their spool has no price.", i18n::grams(p.uncosted_grams)))
                        .size(10.0)
                        .color(TEXT_DIM),
                );
            }
        });
    });
}

// MARK: - Spending over time

fn chart(app: &mut SpoolyApp, ui: &mut Ui, s: &MoneyStats, period: MoneyPeriod) {
    let by_day = period.by_day();
    let title = if by_day { tr("Spending per day") } else { tr("Spending per month") };
    let mut show_purchases = app.money.show_purchases;
    let purchases = show_purchases;
    money_card(
        ui,
        icon::CHART_BAR,
        &title,
        |ui| {
            segmented(ui, &mut show_purchases, &[(false, tr("Filament used")), (true, tr("Spools bought"))]);
            ui.response().on_hover_text(tr("Filament used: value of the filament the prints used. Spools bought: prices by order date."));
        },
        |ui| {
            let buckets = if purchases { &s.purchase_buckets } else { &s.buckets };
            if buckets.iter().all(|b| b.cost == 0.0) {
                ui.add_sized(
                    [ui.available_width(), 80.0],
                    egui::Label::new(RichText::new(tr("No spending in this period")).size(12.0).color(TEXT_DIM)),
                );
                return;
            }
            bar_chart(ui, buckets, period);
        },
    );
    app.money.show_purchases = show_purchases;
}

fn next_bucket(d: chrono::NaiveDate, by_day: bool) -> chrono::NaiveDate {
    if by_day {
        d + chrono::Duration::days(1)
    } else {
        d.checked_add_months(chrono::Months::new(1)).unwrap_or(d + chrono::Duration::days(31))
    }
}

/// Round step for about three gridlines up to `top`.
fn nice_step(top: f64) -> f64 {
    let raw = (top / 3.0).max(0.01);
    let magnitude = 10f64.powf(raw.log10().floor());
    let n = raw / magnitude;
    let nice = if n <= 1.0 {
        1.0
    } else if n <= 2.0 {
        2.0
    } else if n <= 2.5 {
        2.5
    } else if n <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * magnitude
}

/// Bars with the amounts on a right-hand axis, as Swift Charts draws them; the hovered bar shows
/// its amount.
fn bar_chart(ui: &mut Ui, buckets: &[Bucket], period: MoneyPeriod) {
    let by_day = period.by_day();
    let today = spooly_core::money::bucket_of(spooly_core::time::now(), by_day);
    let first_data = buckets.iter().map(|b| b.start).min().unwrap_or(today);
    let first = period.start().map(|d| spooly_core::money::bucket_of(d, by_day)).unwrap_or(first_data);
    let last = buckets.iter().map(|b| b.start).max().unwrap_or(today).max(today);
    let mut slots = vec![];
    let mut d = first;
    while d <= last && slots.len() < 400 {
        slots.push(d);
        d = next_bucket(d, by_day);
    }
    if slots.is_empty() {
        return;
    }
    let top = buckets.iter().map(|b| b.cost).fold(0.0_f64, f64::max).max(0.01) * 1.3;
    let step = nice_step(top);

    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 190.0), Sense::hover());
    let painter = ui.painter();
    let axis_font = regular(10.5);
    let label_w = painter.layout_no_wrap(i18n::euros(step * 3.0), axis_font.clone(), TEXT_DIM).size().x;
    let plot = Rect::from_min_max(rect.min, Pos2::new(rect.right() - label_w - 10.0, rect.bottom() - 22.0));
    let y_of = |v: f64| plot.bottom() - (v / top) as f32 * plot.height();
    let grid = Color32::from_white_alpha(26);

    // Horizontal gridlines with the amounts on the right.
    let mut v = 0.0;
    while v <= top + 1e-9 {
        let y = y_of(v);
        painter.hline(plot.left()..=plot.right(), y, Stroke::new(1.0, grid));
        painter.text(Pos2::new(plot.right() + 8.0, y), Align2::LEFT_CENTER, i18n::euros(v), axis_font.clone(), TEXT_DIM);
        v += step;
    }

    // Dashed ticks with a label, about six across.
    let slot_w = plot.width() / slots.len() as f32;
    let every = ((slots.len() as f32 / 4.0).ceil() as usize).max(1);
    for (i, d) in slots.iter().enumerate() {
        let tick = i % every == 0;
        if !tick {
            continue;
        }
        let x = plot.left() + slot_w * i as f32;
        let mut y = plot.top();
        while y < rect.bottom() - 4.0 {
            painter.vline(x, y..=(y + 3.0).min(rect.bottom() - 4.0), Stroke::new(1.0, grid));
            y += 6.0;
        }
        let label = if by_day {
            format!("{} {}", d.day(), short_month(d.month()))
        } else if d.month() == 1 && slots.len() > 12 {
            format!("{} {}", short_month(d.month()), d.year())
        } else {
            short_month(d.month())
        };
        painter.text(Pos2::new(x + 6.0, plot.bottom() + 12.0), Align2::LEFT_CENTER, label, axis_font.clone(), TEXT_DIM);
    }

    let hovered_slot =
        response.hover_pos().filter(|p| plot.contains(*p)).map(|p| (((p.x - plot.left()) / slot_w) as usize).min(slots.len() - 1));
    let selected = hovered_slot.and_then(|i| buckets.iter().find(|b| b.start == slots[i]).map(|b| (i, b)));
    let bar_w = (slot_w * 0.68).max(1.0);
    for b in buckets {
        let Some(i) = slots.iter().position(|d| *d == b.start) else { continue };
        if b.cost <= 0.0 {
            continue;
        }
        let cx = plot.left() + slot_w * (i as f32 + 0.5);
        let r = Rect::from_min_max(
            Pos2::new(cx - bar_w / 2.0, y_of(b.cost).min(plot.bottom() - 1.5)),
            Pos2::new(cx + bar_w / 2.0, plot.bottom()),
        );
        let dim = selected.is_some_and(|(s, _)| s != i);
        let radius = if bar_w > 8.0 { 3 } else { 1 };
        let color = if dim { BAR_GREEN.gamma_multiply(0.35) } else { BAR_GREEN };
        painter.rect_filled(r, CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 }, color);
    }
    if let Some((i, b)) = selected {
        let cx = plot.left() + slot_w * (i as f32 + 0.5);
        let label = if by_day {
            format!("{} {}", b.start.day(), short_month(b.start.month()))
        } else {
            format!("{} {}", capitalized(&i18n::month_name(b.start.month())), b.start.year())
        };
        let g1 = painter.layout_no_wrap(label, regular(10.0), TEXT_DIM);
        let g2 = painter.layout_no_wrap(i18n::euros(b.cost), semibold(10.5), TEXT);
        let size = Vec2::new(g1.size().x.max(g2.size().x) + 16.0, g1.size().y + g2.size().y + 9.0);
        let x = (cx - size.x / 2.0).clamp(plot.left(), plot.right() - size.x);
        let bubble = Rect::from_min_size(Pos2::new(x, plot.top() - 2.0), size);
        painter.add(
            egui::Shadow { offset: [0, 1], blur: 4, spread: 0, color: Color32::from_black_alpha(90) }
                .as_shape(bubble, CornerRadius::same(6)),
        );
        painter.rect_filled(bubble, CornerRadius::same(6), Color32::from_rgb(38, 39, 42));
        let h1 = g1.size().y;
        painter.galley(bubble.min + Vec2::new(8.0, 4.0), g1, TEXT_DIM);
        painter.galley(bubble.min + Vec2::new(8.0, 5.0 + h1), g2, TEXT);
    }
}

fn short_month(m: u32) -> String {
    capitalized(&i18n::month_name(m).chars().take(3).collect::<String>())
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

// MARK: - Most expensive models

fn top_groups(app: &mut SpoolyApp, ui: &mut Ui, s: &MoneyStats) {
    let mut sort = app.money.group_sort;
    let current = sort;
    money_card(
        ui,
        icon::TROPHY,
        &tr("Prints that cost the most"),
        |ui| {
            let options = [(GroupSort::Cost, tr("Cost")), (GroupSort::Prints, tr("Prints")), (GroupSort::Grams, tr("Grams"))];
            segmented(ui, &mut sort, &options);
        },
        |ui| {
            let mut all: Vec<&PrintGroupCost> = s.groups.iter().filter(|g| g.cost > 0.0 || g.grams > 0.0).collect();
            match current {
                GroupSort::Cost => all.sort_by(|a, b| b.cost.total_cmp(&a.cost)),
                GroupSort::Prints => all.sort_by(|a, b| b.print_count().cmp(&a.print_count()).then(b.cost.total_cmp(&a.cost))),
                GroupSort::Grams => all.sort_by(|a, b| b.grams.total_cmp(&a.grams)),
            }
            if all.is_empty() {
                ui.label(RichText::new(tr("No prints in this period")).size(12.0).color(TEXT_DIM));
                return;
            }
            ui.label(
                RichText::new(tr("Plates and versions of the same model are grouped together. Click a model to see its detail."))
                    .size(10.0)
                    .color(TEXT_DIM),
            );
            let top = all.iter().map(|g| g.cost).fold(0.0_f64, f64::max);
            let shown = if app.money.show_all_groups { all.len() } else { all.len().min(8) };
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                for (i, g) in all.iter().take(shown).enumerate() {
                    group_row(app, ui, i + 1, g, if top > 0.0 { g.cost / top } else { 0.0 });
                }
            });
            if all.len() > 8 {
                let label = if app.money.show_all_groups { tr("Show less") } else { trf!("Show all ({})", all.len()) };
                let text = RichText::new(label).font(sf(10.0, Weight::Medium)).color(ACCENT_TEXT);
                if ui.add(egui::Button::new(text).frame(false)).clicked() {
                    app.money.show_all_groups = !app.money.show_all_groups;
                }
            }
        },
    );
    app.money.group_sort = sort;
}

fn group_row(app: &mut SpoolyApp, ui: &mut Ui, rank: usize, g: &PrintGroupCost, fraction: f64) {
    let key = format!("group:{}", g.key);
    let open = app.money.expanded.contains(&key);
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.add_sized([20.0, 30.0], egui::Label::new(RichText::new(rank.to_string()).size(10.0).color(TEXT_DIM)));
        if let Some(e) = g.cover() {
            widgets::cover(ui, e, 30.0);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.set_width(ui.available_width() - 8.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_sized([70.0, 16.0], egui::Label::new(RichText::new(i18n::euros(g.cost)).size(13.0)).halign(egui::Align::Max));
                    ui.add_sized(
                        [44.0, 16.0],
                        egui::Label::new(RichText::new(i18n::grams(g.grams)).size(10.0).color(TEXT_DIM)).halign(egui::Align::Max),
                    );
                    let count = if g.print_count() == 1 { tr("1 print") } else { trf!("{} prints", g.print_count()) };
                    ui.label(RichText::new(count).size(10.0).color(TEXT_DIM));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let name = if g.name.is_empty() { tr("(untitled)") } else { g.name.clone() };
                        ui.add(egui::Label::new(RichText::new(name).size(13.0)).truncate());
                        chevron(ui, open);
                    });
                });
            });
            cost_bar(ui, fraction);
        });
    });
    if ui.interact(row.response.rect, ui.scope_id().with(&key), Sense::click()).clicked() {
        toggle(app, &key);
    }
    if open {
        ui.horizontal(|ui| {
            ui.add_space(66.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 8.0);
                print_lines(ui, &g.lines);
            });
        });
    }
}

// MARK: - Other numbers

fn insights(ui: &mut Ui, s: &MoneyStats, period: MoneyPeriod) {
    let mut items: Vec<(String, String, String, Option<String>)> = vec![];
    if let Some((name, cost, date)) = &s.priciest_print {
        let name = if name.is_empty() { tr("(untitled)") } else { name.clone() };
        items.push((tr("Most expensive single print"), i18n::euros(*cost), format!("{} · {}", name, i18n::date_short(*date)), None));
    }
    if let Some(b) = s.priciest_bucket() {
        let (title, detail) = if period == MoneyPeriod::Month {
            (tr("Most expensive day"), format!("{} {} {}", b.start.day(), i18n::month_name(b.start.month()), b.start.year()))
        } else {
            (tr("Most expensive month"), format!("{} {}", capitalized(&i18n::month_name(b.start.month())), b.start.year()))
        };
        items.push((title, i18n::euros(b.cost), detail, None));
    }
    items.push((tr("Value of the filament left"), i18n::euros(s.remaining_value), tr("in the active spools with a price"), None));
    if let Some(spool) = s.by_spool.first() {
        items.push((
            tr("Most used spool"),
            i18n::euros(spool.cost),
            format!("{} · {}", spool.name, i18n::grams(spool.grams)),
            spool.color_hex.clone(),
        ));
    }
    money_card(
        ui,
        icon::SPARKLE,
        &tr("Other numbers"),
        |_| {},
        |ui| {
            let gap = 10.0;
            let available = ui.available_width();
            let per_row = (((available + gap) / (200.0 + gap)).floor() as usize).clamp(1, items.len());
            let width = (available - gap * (per_row as f32 - 1.0)) / per_row as f32;
            ui.spacing_mut().item_spacing.y = 12.0;
            for row in items.chunks(per_row) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (title, value, detail, color) in row {
                        ui.allocate_ui_with_layout(Vec2::new(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.set_width(width);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new(title).size(10.0).color(TEXT_DIM));
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if let Some(c) = color {
                                    spool_glyph(ui, c, 13.0);
                                }
                                ui.label(RichText::new(value).font(semibold(15.0)));
                            });
                            ui.add(egui::Label::new(RichText::new(detail).size(10.0).color(TEXT_DIM)).wrap());
                        });
                    }
                });
            }
        },
    );
}

// MARK: - By material

fn slice_bars(app: &mut SpoolyApp, ui: &mut Ui, slices: &[Slice], total: f64) {
    let top = slices.first().map(|s| s.cost).unwrap_or(0.0);
    ui.spacing_mut().item_spacing.y = 8.0;
    for slice in slices {
        let key = format!("slice:{}", slice.name);
        let open = app.money.expanded.contains(&key);
        let r = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_sized(
                        [70.0, 16.0],
                        egui::Label::new(RichText::new(i18n::euros(slice.cost)).size(13.0)).halign(egui::Align::Max),
                    );
                    let pct = if total > 0.0 { i18n::percent(slice.cost / total) } else { String::new() };
                    ui.add_sized([40.0, 16.0], egui::Label::new(RichText::new(pct).size(10.0).color(TEXT_DIM)).halign(egui::Align::Max));
                    ui.label(RichText::new(i18n::grams(slice.grams)).size(10.0).color(TEXT_DIM));
                    let count = if slice.lines.len() == 1 { tr("1 print") } else { trf!("{} prints", slice.lines.len()) };
                    ui.label(RichText::new(count).size(10.0).color(TEXT_DIM));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(i18n::material_name(&slice.name)).size(13.0));
                        chevron(ui, open);
                    });
                });
            });
            cost_bar(ui, if top > 0.0 { slice.cost / top } else { 0.0 });
        });
        if ui.interact(r.response.rect, ui.scope_id().with(&key), Sense::click()).clicked() {
            toggle(app, &key);
        }
        if open {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.vertical(|ui| print_lines(ui, &slice.lines));
            });
        }
    }
}

// MARK: - Project editor

fn project_editor(app: &mut SpoolyApp, ui: &mut Ui, id: Id) {
    let all = app.store.project_stats(MoneyPeriod::All);
    let Some(stats) = all.iter().find(|p| p.project.id == id) else { return };
    let project = stats.project.clone();
    let members = app.store.member_prints(&project);
    let mut back = false;
    page_header(ui, &project.name, Some(&trf!("{} in total", i18n::euros(stats.total()))), |ui| {
        let back_tip = tr("Back");
        let delete_tip = tr("Delete project");
        let (clicked, _) = toolbar_buttons(ui, &[(icon::TRASH, &delete_tip, true), (icon::CARET_LEFT, &back_tip, true)]);
        match clicked {
            Some(0) => delete_project_alert(app, id, &project.name),
            Some(1) => back = true,
            _ => {}
        }
    });
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.add_space(20.0);
        ui.spacing_mut().item_spacing.y = 14.0;
        money_card(
            ui,
            icon::FOLDER_SIMPLE,
            &tr("Project"),
            |_| {},
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Name")).color(TEXT_DIM));
                    if let Some(name) = widgets::commit_text(ui, egui::Id::unique(("project-name", id)), &project.name, 260.0, "") {
                        if !name.trim().is_empty() {
                            app.store.rename_project(id, name.trim());
                        }
                    }
                });
                ui.label(
                    RichText::new(trf!(
                        "Prints {} · extras {} · {}",
                        i18n::euros(stats.prints_cost),
                        i18n::euros(stats.extras_cost()),
                        i18n::grams(stats.grams)
                    ))
                    .size(10.0)
                    .color(TEXT_DIM),
                );
                for f in &stats.filaments {
                    ui.horizontal(|ui| {
                        color_dot(ui, &f.color, 9.0);
                        let text =
                            format!("{} {} · {}", i18n::material_name(&f.material), i18n::color_name(&f.color), i18n::grams(f.grams));
                        ui.label(RichText::new(text).size(10.0).color(TEXT_DIM));
                    });
                }
            },
        );
        money_card(
            ui,
            icon::HAND_POINTING,
            &tr("Other costs"),
            |_| {},
            |ui| {
                ui.label(RichText::new(tr("Project costs that are not prints in the history.")).size(10.0).color(TEXT_DIM));
                for x in &project.extras {
                    ui.horizontal(|ui| {
                        if let Some(n) = widgets::commit_text(ui, egui::Id::unique(("extra-name", x.id)), &x.name, 200.0, "") {
                            app.store.update_project_extra(id, x.id, Some(n.trim()), None);
                        }
                        if let Some(c) = widgets::commit_number(ui, egui::Id::unique(("extra-cost", x.id)), x.cost, 70.0) {
                            app.store.update_project_extra(id, x.id, None, Some(c));
                        }
                        ui.label("€");
                        if ui.add(egui::Button::new(RichText::new(icon::TRASH).color(TEXT_DIM)).frame(false)).clicked() {
                            app.store.delete_project_extra(id, x.id);
                        }
                    });
                }
                ui.horizontal(|ui| {
                    let (name, cost) = &mut app.money.new_extra;
                    ui.add(egui::TextEdit::singleline(name).hint_text(tr("Magnets, screws…")).desired_width(200.0));
                    ui.add(egui::TextEdit::singleline(cost).hint_text("0").desired_width(70.0));
                    ui.label("€");
                    if ui.add(egui::Button::new(RichText::new(icon::PLUS_CIRCLE).size(16.0).color(ACCENT_TEXT)).frame(false)).clicked() {
                        if let Some(c) = spooly_core::color::parse_decimal(cost) {
                            if !name.trim().is_empty() {
                                app.store.add_project_extra(id, name.trim(), c);
                                app.money.new_extra = Default::default();
                            }
                        }
                    }
                });
            },
        );
        let everything = app.store.money_stats(MoneyPeriod::All);
        let mut search = std::mem::take(&mut app.money.group_search);
        let query = search.trim().to_lowercase();
        money_card(
            ui,
            icon::PRINTER,
            &tr("Prints in the project"),
            |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut search)
                        .hint_text(format!("{} {}", icon::MAGNIFYING_GLASS, tr("Search the history")))
                        .desired_width(220.0),
                );
            },
            |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for g in everything.groups.iter().filter(|g| query.is_empty() || g.name.to_lowercase().contains(&query)) {
                    let included = g.prints.iter().filter(|p| members.contains(*p)).count();
                    let mut on = included == g.prints.len() && !g.prints.is_empty();
                    ui.horizontal(|ui| {
                        let label =
                            if included > 0 && !on { format!("{} ({}/{})", g.name, included, g.prints.len()) } else { g.name.clone() };
                        if ui.checkbox(&mut on, label).changed() {
                            let ids: HashSet<String> = g.prints.iter().cloned().collect();
                            app.store.set_prints(&ids, on, id);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let text = format!("{} · {}", i18n::euros(g.cost), trf!("{} prints", g.print_count()));
                            ui.label(RichText::new(text).size(10.0).color(TEXT_DIM));
                        });
                    });
                }
            },
        );
        app.money.group_search = search;
        ui.add_space(10.0);
    });
    if back {
        app.money.editing_project = None;
    }
}
