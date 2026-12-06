//! The welcome shown at the first launch (and again from Settings): what Spooly does with your
//! data, the optional Bambu Lab sign-in, the printer, and a short tour of the pages.

use crate::app::{LoginStep, SpoolyApp, Tab, PASSWORD_FIELD};
use crate::i18n::tr;
use crate::platform;
use crate::theme::*;
use crate::trf;
use crate::widgets;
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use egui_phosphor::regular as icon;
use spooly_core::cloud::{self, CloudError, RemotePrinter};
use spooly_core::settings::HistoryImport;
use spooly_core::time;
use std::sync::mpsc::{channel, Receiver};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Step {
    #[default]
    Welcome,
    Account,
    Printer,
    Tour(usize),
}

const STEPS: usize = 4;

impl Step {
    fn index(self) -> usize {
        match self {
            Step::Welcome => 0,
            Step::Account => 1,
            Step::Printer => 2,
            Step::Tour(_) => 3,
        }
    }
}

/// Models offered when the printer is picked by hand.
pub(crate) const MODELS: [&str; 9] = ["A1 mini", "A1", "P1P", "P1S", "P2S", "X1 Carbon", "X1E", "H2D", "H2S"];

#[derive(Default)]
pub struct State {
    pub step: Step,
    /// The account's printers, once asked for.
    printers: Option<Result<Vec<RemotePrinter>, String>>,
    printers_rx: Option<Receiver<Result<Vec<RemotePrinter>, CloudError>>>,
    /// Printer of the account picked, or None for "pick the model yourself".
    picked: Option<usize>,
    model: Option<String>,
    name: String,
    /// Which cloud prints to import, applied when the account step is left.
    import: ImportPick,
}

// MARK: - What to import

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImportChoice {
    Nothing,
    NewOnly,
    LastDays,
    Everything,
}

/// The choice offered in the welcome and in Settings. "Start fresh" and "last N days" become a
/// date when applied.
#[derive(Clone, Copy, Debug)]
pub struct ImportPick {
    pub choice: ImportChoice,
    pub days: u32,
}

const MIN_DAYS: u32 = 30;
const MAX_DAYS: u32 = 90;

impl Default for ImportPick {
    fn default() -> Self {
        ImportPick { choice: ImportChoice::Everything, days: MIN_DAYS }
    }
}

impl ImportPick {
    pub fn from_setting(h: HistoryImport) -> Self {
        match h {
            HistoryImport::Nothing => ImportPick { choice: ImportChoice::Nothing, ..Default::default() },
            HistoryImport::Everything => ImportPick::default(),
            HistoryImport::Since(d) => {
                let days = (time::now() - d).num_days();
                if days < 1 {
                    ImportPick { choice: ImportChoice::NewOnly, ..Default::default() }
                } else {
                    ImportPick { choice: ImportChoice::LastDays, days: (days as u32).clamp(MIN_DAYS, MAX_DAYS) }
                }
            }
        }
    }

    pub fn to_setting(self) -> HistoryImport {
        match self.choice {
            ImportChoice::Nothing => HistoryImport::Nothing,
            ImportChoice::NewOnly => HistoryImport::Since(time::now()),
            ImportChoice::LastDays => HistoryImport::Since(time::now() - chrono::Duration::days(self.days as i64)),
            ImportChoice::Everything => HistoryImport::Everything,
        }
    }
}

/// Four options, one line of explanation each; the days slider under "Recent prints".
pub fn import_picker(ui: &mut Ui, pick: &mut ImportPick) {
    ui.spacing_mut().item_spacing.y = 6.0;
    let options = [
        (ImportChoice::Everything, tr("My whole history"), tr("Every print on your account. The first sync can take a few minutes.")),
        (ImportChoice::LastDays, tr("Recent prints"), trf!("The last {} days.", pick.days)),
        (ImportChoice::NewOnly, tr("Start fresh"), tr("Only the prints you start from now on.")),
        (ImportChoice::Nothing, tr("No history"), tr("Spooly only lists your printers.")),
    ];
    for (choice, title, text) in options {
        ui.horizontal_top(|ui| {
            ui.radio_value(&mut pick.choice, choice, "");
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let r = ui.add(egui::Label::new(RichText::new(title).font(semibold(13.0))).sense(Sense::click()));
                if r.clicked() {
                    pick.choice = choice;
                }
                ui.label(RichText::new(text).size(11.5).color(TEXT_DIM));
                if choice == ImportChoice::LastDays && pick.choice == ImportChoice::LastDays {
                    ui.add_space(4.0);
                    ui.add(egui::Slider::new(&mut pick.days, MIN_DAYS..=MAX_DAYS).step_by(1.0).show_value(false));
                }
            });
        });
    }
}

impl State {
    /// Back to the first page (Settings → Show the welcome again).
    pub fn restart(&mut self) {
        *self = State::default();
    }
}

struct Slide {
    glyph: &'static str,
    title: String,
    text: String,
}

fn slides() -> Vec<Slide> {
    vec![
        Slide {
            glyph: Tab::Printer.icon(),
            title: Tab::Printer.title(),
            text: tr("A dashboard of your printer: the spools on it, this month's spending, the last print and what comes next in the queue."),
        },
        Slide {
            glyph: Tab::Library.icon(),
            title: Tab::Library.title(),
            text: tr("Every spool you own, grouped by material, with the filament left. Prints are subtracted automatically; weigh a spool to correct it."),
        },
        Slide {
            glyph: Tab::History.icon(),
            title: Tab::History.title(),
            text: tr("Every print, from Bambu Cloud or from your .3mf projects folder. Fix the outcome, the grams or the spool right in the table."),
        },
        Slide {
            glyph: Tab::Money.icon(),
            title: Tab::Money.title(),
            text: tr("What your prints cost, from the price of each spool: month by month, by model, by material and by project."),
        },
        Slide {
            glyph: Tab::Queue.icon(),
            title: Tab::Queue.title(),
            text: tr("A simple list of what you want to print next. Tick things off when they are done."),
        },
        Slide {
            glyph: icon::BELL_SIMPLE,
            title: tr("Always at hand"),
            text: tr("Closing the window keeps Spooly in the menu bar, where it syncs and warns you when a spool runs low. Settings are behind the gear at the bottom of the sidebar."),
        },
    ]
}

/// Draws the welcome over the whole window.
pub fn show(app: &mut SpoolyApp, ui: &mut Ui) {
    poll(app);
    let page = ui.max_rect();
    paint_page_background(ui, page);
    // The top strip moves the window, as the title bar does elsewhere.
    let drag = Rect::from_min_size(page.min, Vec2::new(page.width(), TOOLBAR_HEIGHT));
    let r = ui.interact(drag, egui::Id::unique("onboarding-drag"), Sense::click_and_drag());
    if r.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }

    let footer_h = 76.0;
    let body = Rect::from_min_max(Pos2::new(page.left(), page.top() + TOOLBAR_HEIGHT), Pos2::new(page.right(), page.bottom() - footer_h));
    let column_w = 560.0_f32.min(body.width() - 48.0);
    let column = Rect::from_center_size(Pos2::new(body.center().x, body.center().y), Vec2::new(column_w, body.height()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            ui.set_width(column_w);
            // Centre short pages vertically.
            let id = egui::Id::unique(("onboarding-height", app.onboarding.step.index()));
            let last_h: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
            let top = ((column.height() - last_h) / 2.0).max(12.0);
            ui.add_space(top);
            let start = ui.cursor().top();
            match app.onboarding.step {
                Step::Welcome => welcome(ui),
                Step::Account => account(app, ui),
                Step::Printer => printer(app, ui),
                Step::Tour(i) => tour(app, ui, i),
            }
            if matches!(app.onboarding.step, Step::Printer | Step::Tour(_)) {
                sync_note(app, ui);
            }
            let h = ui.cursor().top() - start;
            if (h - last_h).abs() > 1.0 {
                ui.data_mut(|d| d.insert_temp(id, h));
                ui.ctx().request_repaint();
            }
            ui.add_space(12.0);
        });
    });

    let footer = Rect::from_min_max(Pos2::new(page.left(), page.bottom() - footer_h), page.max);
    ui.painter().hline(footer.x_range(), footer.top(), Stroke::new(1.0, Color32::from_white_alpha(14)));
    footer_bar(app, ui, footer.shrink2(Vec2::new(28.0, 20.0)));
}

// MARK: - Pieces

/// The first sync runs while the welcome goes on: say so, so an empty history later is not a
/// surprise.
fn sync_note(app: &SpoolyApp, ui: &mut Ui) {
    let Some(status) = app.sync_status() else { return };
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.spinner();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(status).size(12.0).color(TEXT));
            ui.label(RichText::new(tr("Your print history is coming in from Bambu Cloud. You can keep going.")).size(11.5).color(TEXT_DIM));
        });
    });
}

fn header(ui: &mut Ui, glyph: &str, title: &str, subtitle: &str) {
    ui.vertical_centered(|ui| {
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(60.0), Sense::hover());
        ui.painter().add(vertical_gradient(tile, CornerRadius::same(15), Color32::from_rgb(40, 196, 98), Color32::from_rgb(0, 140, 54)));
        ui.painter().text(tile.center(), Align2::CENTER_CENTER, glyph, regular(30.0), Color32::WHITE);
        ui.add_space(12.0);
        ui.label(RichText::new(title).font(rounded(24.0, Weight::Bold)).color(TEXT));
        ui.add_space(4.0);
        ui.label(RichText::new(subtitle).size(13.5).color(TEXT_DIM));
    });
    ui.add_space(18.0);
}

fn panel<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, Color32::from_white_alpha(18)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(18)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A line of the privacy list: an icon in a green circle, a title and a sentence.
fn point(ui: &mut Ui, glyph: &str, title: &str, text: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (c, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
        ui.painter().circle_filled(c.center(), 15.0, ACCENT.gamma_multiply(0.18));
        ui.painter().text(c.center(), Align2::CENTER_CENTER, glyph, regular(16.0), ACCENT_TEXT);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).font(semibold(13.0)).color(TEXT));
            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(TEXT_DIM)).wrap());
        });
    });
}

fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> egui::Response {
    let label = RichText::new(text).font(semibold(13.0)).color(if enabled { Color32::WHITE } else { TEXT_DIM });
    ui.add_enabled(
        enabled,
        egui::Button::new(label)
            .fill(if enabled { ACCENT } else { Color32::from_white_alpha(14) })
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(120.0, 32.0)),
    )
}

fn secondary_button(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(13.0).color(TEXT))
            .fill(Color32::from_white_alpha(16))
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(0.0, 32.0)),
    )
}

fn text_field(ui: &mut Ui, text: &mut String, hint: &str, password: bool) -> egui::Response {
    let mut edit = egui::TextEdit::singleline(text)
        .hint_text(hint)
        .font(regular(14.0))
        .margin(egui::Margin::symmetric(10, 7))
        .desired_width(f32::INFINITY);
    if password {
        edit = edit.password(true).id(egui::Id::unique(PASSWORD_FIELD));
    }
    ui.add(edit)
}

fn dots(ui: &Ui, center: Pos2, count: usize, current: usize) {
    let gap = 18.0;
    let left = center.x - gap * (count as f32 - 1.0) / 2.0;
    for i in 0..count {
        let c = Pos2::new(left + gap * i as f32, center.y);
        if i == current {
            ui.painter().rect_filled(Rect::from_center_size(c, Vec2::new(16.0, 6.0)), CornerRadius::same(3), ACCENT_TEXT);
        } else {
            ui.painter().circle_filled(c, 3.0, Color32::from_white_alpha(50));
        }
    }
}

// MARK: - Pages

fn welcome(ui: &mut Ui) {
    ui.vertical_centered(|ui| {
        ui.add(egui::Image::new(egui::include_image!("../../../../assets/icon-256.png")).fit_to_exact_size(Vec2::splat(96.0)));
        ui.add_space(14.0);
        ui.label(RichText::new(tr("Welcome to Spooly")).font(rounded(28.0, Weight::Bold)).color(TEXT));
        ui.add_space(6.0);
        ui.label(RichText::new(tr("Your filament, your prints and what they cost, in one place.")).size(14.0).color(TEXT_DIM));
    });
    ui.add_space(26.0);
    panel(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 16.0;
        point(
            ui,
            icon::HARD_DRIVES,
            &tr("Everything stays on this computer"),
            &tr("Your library, history and spending are saved only in a private folder on this computer. There is no Spooly server and no Spooly account."),
        );
        point(
            ui,
            icon::EYE_SLASH,
            &tr("No tracking of any kind"),
            &tr("No analytics, no ads, no crash reports. Spooly connects to Bambu Lab only, and only if you sign in."),
        );
        point(
            ui,
            icon::KEY,
            &tr("Your password is never saved"),
            &tr("It goes straight to Bambu Lab over an encrypted connection. What Spooly keeps is the access key Bambu gives back, locked in the system keychain."),
        );
    });
}

fn account(app: &mut SpoolyApp, ui: &mut Ui) {
    header(
        ui,
        icon::CLOUD,
        &tr("Connect your Bambu Lab account"),
        &tr("Optional: Spooly then imports your prints with their outcome, grams and cover."),
    );
    panel(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;
        if app.has_cloud_token() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::CHECK_CIRCLE).size(22.0).color(ACCENT_TEXT));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(tr("Connected")).font(semibold(13.0)));
                    ui.label(RichText::new(app.store.settings.cloud_email.clone().unwrap_or_default()).size(12.0).color(TEXT_DIM));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, &tr("Use another account")).clicked() {
                        app.disconnect_cloud();
                        app.onboarding.printers = None;
                    }
                });
            });
            return;
        }
        let busy = app.login.busy;
        match app.login.step {
            LoginStep::Credentials => {
                let mut submit = false;
                ui.label(RichText::new(tr("Email")).size(12.0).color(TEXT_DIM));
                text_field(ui, &mut app.login.email, "name@example.com", false);
                ui.label(RichText::new(tr("Password")).size(12.0).color(TEXT_DIM));
                let r = text_field(ui, &mut app.login.password, "", true);
                submit |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ready = !busy && !app.login.email.trim().is_empty() && !app.login.password.is_empty();
                ui.horizontal(|ui| {
                    if primary_button(ui, &tr("Sign in"), ready).clicked() {
                        submit = true;
                    }
                    if busy {
                        ui.spinner();
                    }
                });
                if submit && ready {
                    app.login_submit();
                }
            }
            LoginStep::Code => {
                if let Some(n) = &app.login.notice {
                    ui.label(RichText::new(n).size(12.0).color(TEXT_DIM));
                }
                let mut submit = false;
                ui.label(RichText::new(tr("Code")).size(12.0).color(TEXT_DIM));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut app.login.code)
                        .font(rounded(20.0, Weight::Semibold))
                        .margin(egui::Margin::symmetric(10, 6))
                        .char_limit(6)
                        .desired_width(140.0),
                );
                submit |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ready = !busy && app.login.code.trim().len() == 6;
                ui.horizontal(|ui| {
                    if primary_button(ui, &tr("Verify"), ready).clicked() {
                        submit = true;
                    }
                    if ui.add_enabled(!busy, egui::Button::new(tr("Send a new code")).frame(false)).clicked() {
                        app.login_resend();
                    }
                    if ui.add(egui::Button::new(tr("Back")).frame(false)).clicked() {
                        app.login.step = LoginStep::Credentials;
                        app.login.error = None;
                    }
                    if busy {
                        ui.spinner();
                    }
                });
                if submit && ready {
                    app.login_verify();
                }
            }
        }
        if let Some(e) = &app.login.error {
            ui.label(RichText::new(e).size(12.0).color(DANGER));
        }
    });
    if app.has_cloud_token() {
        ui.add_space(14.0);
        panel(ui, |ui| {
            ui.label(RichText::new(tr("Which prints should Spooly import?")).size(12.0).color(TEXT_DIM));
            ui.add_space(4.0);
            import_picker(ui, &mut app.onboarding.import);
            ui.add_space(2.0);
            ui.label(RichText::new(tr("You can change this later in Settings.")).size(11.5).color(TEXT_DIM));
        });
    }
    ui.add_space(14.0);
    panel(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        ui.label(RichText::new(format!("{}  {}", icon::SHIELD_CHECK, tr("How your sign-in is handled"))).font(semibold(13.0)).color(TEXT));
        let bullets = [
            tr("Email and password go only to Bambu Lab (api.bambulab.com), encrypted. Spooly has no server in between and sends nothing anywhere else."),
            tr("The password is never written to disk: it is erased from memory as soon as Bambu answers."),
            trf!("Bambu returns an access key, kept {}. Disconnecting in Settings deletes it.", keychain_name()),
            tr("From the printers, Spooly reads only their name and model: never their serial number or access code."),
            tr("Spooly uses the same unofficial service as the Bambu Handy app; Bambu Lab does not document it."),
        ];
        for b in bullets {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").size(12.0).color(ACCENT_TEXT));
                ui.add(egui::Label::new(RichText::new(b).size(12.0).color(TEXT_DIM)).wrap());
            });
        }
    });
}

fn keychain_name() -> String {
    if cfg!(target_os = "macos") {
        tr("in the macOS Keychain")
    } else if cfg!(target_os = "windows") {
        tr("in the Windows Credential Manager")
    } else {
        tr("in the system keyring")
    }
}

fn printer(app: &mut SpoolyApp, ui: &mut Ui) {
    header(ui, icon::PRINTER, &tr("Choose your printer"), &tr("Spooly shows it on the dashboard and in the sidebar."));
    if app.has_cloud_token() && app.onboarding.printers.is_none() && app.onboarding.printers_rx.is_none() {
        start_fetch(app);
    }
    let mut picked = app.onboarding.picked;
    if app.has_cloud_token() {
        panel(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new(tr("On your Bambu Lab account")).size(12.0).color(TEXT_DIM));
            match &app.onboarding.printers {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(tr("Looking for your printers…")).size(12.0).color(TEXT_DIM));
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).size(12.0).color(AMBER));
                    if ui.button(tr("Try again")).clicked() {
                        app.onboarding.printers = None;
                    }
                }
                Some(Ok(list)) if list.is_empty() => {
                    ui.label(RichText::new(tr("No printer is linked to this account.")).size(12.0).color(TEXT_DIM));
                }
                Some(Ok(list)) => {
                    for (i, p) in list.iter().enumerate() {
                        let name = if p.name.is_empty() { format!("Bambu Lab {}", p.model) } else { p.name.clone() };
                        if printer_row(ui, &name, &p.model, Some(p.online), picked == Some(i)).clicked() {
                            picked = Some(i);
                        }
                    }
                }
            }
        });
        ui.add_space(14.0);
    }
    panel(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;
        let manual = picked.is_none();
        let title = if app.has_cloud_token() { tr("Or pick the model yourself") } else { tr("Pick the model") };
        ui.label(RichText::new(title).size(12.0).color(TEXT_DIM));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            for m in MODELS {
                let on = manual && app.onboarding.model.as_deref() == Some(m);
                let chip = egui::Button::new(RichText::new(m).size(13.0).color(if on { Color32::WHITE } else { TEXT }))
                    .fill(if on { ACCENT } else { Color32::from_white_alpha(14) })
                    .corner_radius(CornerRadius::same(14))
                    .min_size(Vec2::new(0.0, 28.0));
                if ui.add(chip).clicked() {
                    app.onboarding.model = Some(m.to_string());
                    picked = None;
                }
            }
        });
        if manual {
            ui.label(RichText::new(tr("Name (optional)")).size(12.0).color(TEXT_DIM));
            let hint = app.onboarding.model.as_ref().map(|m| format!("Bambu Lab {m}")).unwrap_or_default();
            text_field(ui, &mut app.onboarding.name, &hint, false);
        }
    });
    app.onboarding.picked = picked;
}

fn printer_row(ui: &mut Ui, name: &str, model: &str, online: Option<bool>, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
    let fill = if selected {
        ACCENT.gamma_multiply(0.16)
    } else if response.hovered() {
        Color32::from_white_alpha(10)
    } else {
        Color32::from_white_alpha(5)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
    if selected {
        ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.5, ACCENT_TEXT), egui::StrokeKind::Inside);
    }
    let image = Rect::from_min_size(rect.min + Vec2::new(10.0, 6.0), Vec2::new(54.0, 44.0));
    widgets::paint_printer(ui, image, Some(model));
    let x = image.right() + 12.0;
    ui.painter().text(Pos2::new(x, rect.center().y - 9.0), Align2::LEFT_CENTER, name, semibold(13.0), TEXT);
    let mut detail = model.to_string();
    if let Some(on) = online {
        detail = format!("{} · {}", detail, if on { tr("Online") } else { tr("Offline") });
    }
    ui.painter().text(Pos2::new(x, rect.center().y + 9.0), Align2::LEFT_CENTER, detail, regular(11.5), TEXT_DIM);
    let mark = if selected { icon::CHECK_CIRCLE } else { icon::CIRCLE };
    let color = if selected { ACCENT_TEXT } else { TEXT_FAINT };
    ui.painter().text(Pos2::new(rect.right() - 20.0, rect.center().y), Align2::CENTER_CENTER, mark, regular(20.0), color);
    response
}

fn tour(app: &mut SpoolyApp, ui: &mut Ui, index: usize) {
    let slides = slides();
    let slide = &slides[index.min(slides.len() - 1)];
    header(ui, slide.glyph, &slide.title, &tr("A quick look around"));
    panel(ui, |ui| {
        let w = ui.available_width();
        ui.allocate_ui_with_layout(
            Vec2::new(w, 84.0),
            egui::Layout::top_down(egui::Align::Center).with_main_align(egui::Align::Center),
            |ui| {
                ui.set_min_size(Vec2::new(w, 84.0));
                ui.add(egui::Label::new(RichText::new(&slide.text).size(15.0).color(TEXT)).wrap().halign(egui::Align::Center));
            },
        );
    });
    ui.add_space(16.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), Sense::hover());
    dots(ui, r.center(), slides.len(), index);
    // Arrow keys move through the slides.
    let (left, right) = ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
    if right && index + 1 < slides.len() {
        app.onboarding.step = Step::Tour(index + 1);
    } else if left && index > 0 {
        app.onboarding.step = Step::Tour(index - 1);
    }
}

// MARK: - Footer and navigation

fn footer_bar(app: &mut SpoolyApp, ui: &mut Ui, rect: Rect) {
    dots(ui, rect.center(), STEPS, app.onboarding.step.index());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 10.0;
    let step = app.onboarding.step;
    let slide_count = slides().len();
    // Leading: back, or skip the whole welcome.
    match step {
        Step::Welcome => {
            if ui.add(egui::Button::new(RichText::new(tr("Skip")).size(13.0).color(TEXT_DIM)).frame(false)).clicked() {
                finish(app);
            }
        }
        _ => {
            if secondary_button(ui, &format!("{}  {}", icon::CARET_LEFT, tr("Back"))).clicked() {
                app.onboarding.step = match step {
                    Step::Account => Step::Welcome,
                    Step::Printer => Step::Account,
                    Step::Tour(0) => Step::Printer,
                    Step::Tour(i) => Step::Tour(i - 1),
                    Step::Welcome => Step::Welcome,
                };
            }
        }
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        match step {
            Step::Welcome => {
                if primary_button(ui, &tr("Get started"), true).clicked() {
                    app.onboarding.step = Step::Account;
                }
            }
            Step::Account => {
                if app.has_cloud_token() {
                    if primary_button(ui, &tr("Continue"), true).clicked() {
                        // The first sync starts now, and runs while the welcome goes on.
                        app.store.set_history_import(app.onboarding.import.to_setting());
                        app.sync_now();
                        app.onboarding.step = Step::Printer;
                    }
                } else if secondary_button(ui, &tr("Continue without an account")).clicked() {
                    // Nothing typed is kept when the sign-in is skipped.
                    crate::app::wipe(&mut app.login.password);
                    crate::app::forget_password_field(ui.ctx());
                    app.onboarding.step = Step::Printer;
                }
            }
            Step::Printer => {
                let chosen = app.onboarding.picked.is_some() || app.onboarding.model.is_some();
                if primary_button(ui, &tr("Continue"), true).clicked() {
                    save_printer(app);
                    app.onboarding.step = Step::Tour(0);
                }
                if !chosen && ui.add(egui::Button::new(RichText::new(tr("Skip")).size(13.0).color(TEXT_DIM)).frame(false)).clicked() {
                    app.onboarding.step = Step::Tour(0);
                }
            }
            Step::Tour(i) => {
                if i + 1 < slide_count {
                    if primary_button(ui, &tr("Next"), true).clicked() {
                        app.onboarding.step = Step::Tour(i + 1);
                    }
                    if ui.add(egui::Button::new(RichText::new(tr("Skip the tour")).size(13.0).color(TEXT_DIM)).frame(false)).clicked() {
                        finish(app);
                    }
                } else if primary_button(ui, &tr("Start using Spooly"), true).clicked() {
                    finish(app);
                }
            }
        }
    });
}

fn save_printer(app: &mut SpoolyApp) {
    let settings = &mut app.store.settings;
    if let (Some(i), Some(Ok(list))) = (app.onboarding.picked, &app.onboarding.printers) {
        if let Some(p) = list.get(i) {
            settings.printer_name = Some(p.name.clone()).filter(|n| !n.trim().is_empty());
            settings.printer_model = Some(p.model.clone()).filter(|m| !m.trim().is_empty());
        }
    } else if let Some(model) = &app.onboarding.model {
        settings.printer_model = Some(model.clone());
        settings.printer_name = Some(app.onboarding.name.trim().to_string()).filter(|n| !n.is_empty());
    } else {
        return;
    }
    app.store.settings_changed();
}

fn finish(app: &mut SpoolyApp) {
    app.store.settings.onboarding_done = true;
    app.store.settings_changed();
    app.onboarding.restart();
    app.tab = Tab::Printer;
}

fn start_fetch(app: &mut SpoolyApp) {
    let Some(token) = platform::read_token() else {
        app.onboarding.printers = Some(Err(tr("The access key could not be read from the keychain.")));
        return;
    };
    let (tx, rx) = channel();
    let ctx = app.ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(cloud::Client::new().printers(&token));
        ctx.request_repaint();
    });
    app.onboarding.printers_rx = Some(rx);
}

fn poll(app: &mut SpoolyApp) {
    let Some(rx) = &app.onboarding.printers_rx else { return };
    let Ok(result) = rx.try_recv() else { return };
    app.onboarding.printers_rx = None;
    let result = result.map_err(|e| crate::app::cloud_error_text(&e));
    // With a single printer, it is the one.
    if let Ok(list) = &result {
        if list.len() == 1 && app.onboarding.model.is_none() {
            app.onboarding.picked = Some(0);
        }
    }
    app.onboarding.printers = Some(result);
}
