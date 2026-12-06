//! Settings: language and alerts, the .3mf folder, the Bambu Cloud account, backups, and a few
//! tools to look into the data.

use crate::app::{Alert, LoginStep, SpoolyApp};
use crate::i18n::{self, tr};
use crate::pages::onboarding::{import_picker, ImportPick};
use crate::platform;
use crate::theme::*;
use crate::trf;
use crate::widgets;
use egui::{RichText, Ui};
use egui_phosphor::regular as icon;
use spooly_core::backup::{self, RestoreError};
use spooly_core::settings::HistoryImport;
use spooly_core::update;
use std::sync::mpsc::Receiver;

#[derive(Default)]
pub struct State {
    pub data_warning_dismissed: bool,
    pub show_tools: bool,
    /// The history import choice being changed, if it is.
    pub import_edit: Option<ImportPick>,
    pub update: UpdateCheck,
}

/// The check for a newer release, made the first time Settings opens and on request.
#[derive(Default)]
pub enum UpdateCheck {
    #[default]
    NotChecked,
    Checking(Receiver<Result<String, String>>),
    /// The latest published version.
    Done(String),
    Failed,
}

pub fn show(app: &mut SpoolyApp, ui: &mut Ui) {
    page_header(ui, &tr("Settings"), None, |_| {});
    ui.add_space(12.0);
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.set_max_width(680.0);
        general(app, ui);
        ui.add_space(14.0);
        folder(app, ui);
        ui.add_space(14.0);
        cloud(app, ui);
        ui.add_space(14.0);
        privacy(app, ui);
        ui.add_space(14.0);
        data(app, ui);
        ui.add_space(14.0);
        updates(app, ui);
        ui.add_space(14.0);
        tools(app, ui);
        ui.add_space(30.0);
    });
}

fn general(app: &mut SpoolyApp, ui: &mut Ui) {
    section_label(ui, &tr("General"), None);
    ui.add_space(4.0);
    card(ui, None, |ui| {
        ui.horizontal(|ui| {
            ui.label(dim(tr("Language")));
            let current = app.store.settings.language.clone();
            let name = |c: &Option<String>| match c.as_deref() {
                Some("it") => "Italiano".to_string(),
                Some("en") => "English".to_string(),
                _ => tr("System"),
            };
            egui::ComboBox::from_id_salt("language").selected_text(name(&current)).show_ui(ui, |ui| {
                for option in [None, Some("en".to_string()), Some("it".to_string())] {
                    let label = name(&option);
                    if ui.selectable_label(current == option, label).clicked() {
                        i18n::set_language(option.as_deref());
                        app.store.settings.language = option;
                        app.store.settings_changed();
                    }
                }
            });
        });
        let mut login = app.store.settings.launch_at_login;
        if ui.checkbox(&mut login, tr("Open Spooly at login")).changed() {
            match platform::set_launch_at_login(login) {
                Ok(()) => {
                    app.store.settings.launch_at_login = login;
                    app.store.settings_changed();
                }
                Err(e) => app.alert = Some(Alert::info(tr("Settings"), trf!("Could not change the login item: {}", e))),
            }
        }
        let mut alerts = app.store.settings.low_stock_alerts;
        ui.horizontal(|ui| {
            if ui.checkbox(&mut alerts, tr("Tell me when a spool is running low, below")).changed() {
                app.store.settings.low_stock_alerts = alerts;
                app.store.settings_changed();
            }
            if let Some(g) = widgets::commit_number(ui, egui::Id::unique("threshold"), app.store.settings.low_stock_threshold, 50.0) {
                if g > 0.0 {
                    app.store.settings.low_stock_threshold = g;
                    app.store.settings_changed();
                }
            }
            ui.label("g");
        });
        ui.label(small_dim(tr(
            "Closing the window keeps Spooly running in the menu bar (tray on Windows), so syncs and alerts keep working.",
        )));
    });
}

fn start_update_check(app: &mut SpoolyApp, ctx: &egui::Context) {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(update::latest_version());
        ctx.request_repaint();
    });
    app.settings.update = UpdateCheck::Checking(rx);
}

fn updates(app: &mut SpoolyApp, ui: &mut Ui) {
    if matches!(app.settings.update, UpdateCheck::NotChecked) {
        start_update_check(app, ui.ctx());
    }
    if let UpdateCheck::Checking(rx) = &app.settings.update {
        match rx.try_recv() {
            Ok(Ok(v)) => app.settings.update = UpdateCheck::Done(v),
            Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => app.settings.update = UpdateCheck::Failed,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
    let current = env!("CARGO_PKG_VERSION");
    section_label(ui, &tr("Updates"), None);
    ui.add_space(4.0);
    card(ui, None, |ui| {
        ui.label(trf!("Spooly {}", current));
        let mut check = false;
        ui.horizontal(|ui| match &app.settings.update {
            UpdateCheck::NotChecked | UpdateCheck::Checking(_) => {
                ui.spinner();
                ui.label(small_dim(tr("Checking for a new version…")));
            }
            UpdateCheck::Done(latest) if update::is_newer(latest, current) => {
                ui.label(RichText::new(icon::ARROW_CIRCLE_UP).color(AMBER).size(18.0));
                ui.label(RichText::new(trf!("Spooly {} is available.", latest)).color(AMBER));
                if ui.button(tr("Download")).clicked() {
                    let _ = open::that(update::RELEASES_PAGE);
                }
            }
            UpdateCheck::Done(_) => {
                ui.label(RichText::new(icon::CHECK_CIRCLE).color(ACCENT_TEXT).size(18.0));
                ui.label(small_dim(tr("You have the latest version.")));
                check = ui.button(tr("Check again")).clicked();
            }
            UpdateCheck::Failed => {
                ui.label(RichText::new(tr("Could not check for a new version.")).color(AMBER));
                check = ui.button(tr("Try again")).clicked();
            }
        });
        if check {
            start_update_check(app, ui.ctx());
        }
    });
}

fn folder(app: &mut SpoolyApp, ui: &mut Ui) {
    section_label(ui, &tr(".3mf projects folder"), None);
    ui.add_space(4.0);
    card(ui, None, |ui| {
        ui.label(small_dim(tr(
            "Spooly reads the filament of every project sliced in Bambu Studio or OrcaSlicer and saved in this folder.",
        )));
        ui.horizontal(|ui| match app.watched_folder() {
            Some(f) => {
                ui.label(RichText::new(icon::FOLDER).color(ACCENT_TEXT));
                ui.add(egui::Label::new(f.display().to_string()).truncate());
            }
            None => {
                ui.label(dim(tr("No folder chosen")));
            }
        });
        if let Some(e) = &app.folder_error {
            ui.label(RichText::new(e).color(AMBER));
        }
        ui.horizontal(|ui| {
            if ui.button(tr("Choose…")).clicked() {
                if let Some(f) = rfd::FileDialog::new().pick_folder() {
                    app.set_bambu_folder(f);
                }
            }
            if let Some(f) = app.watched_folder().map(|f| f.to_path_buf()) {
                if ui.button(tr("Show")).clicked() {
                    platform::reveal(&f);
                }
            }
        });
    });
}

fn cloud(app: &mut SpoolyApp, ui: &mut Ui) {
    section_label(ui, &tr("Bambu Cloud"), None);
    ui.add_space(4.0);
    card(ui, None, |ui| {
        if let Some(email) = app.store.settings.cloud_email.clone() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::CLOUD_CHECK).color(ACCENT_TEXT).size(18.0));
                ui.label(trf!("Connected as {}", email));
            });
            let status = match (app.sync_status(), app.store.settings.last_cloud_sync) {
                (Some(s), _) => s,
                (None, Some(d)) => trf!("Last sync {}", i18n::sync_description(d)),
                (None, None) => tr("Not synced yet"),
            };
            ui.label(small_dim(status));
            if let Some(e) = &app.sync_error {
                ui.label(RichText::new(e).color(AMBER));
            }
            history_import(app, ui);
            let mut auto = app.store.settings.auto_cloud_sync;
            if ui.checkbox(&mut auto, tr("Sync automatically (at launch and when the window comes back)")).changed() {
                app.store.settings.auto_cloud_sync = auto;
                app.store.settings_changed();
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!app.syncing, egui::Button::new(if app.syncing { tr("Syncing…") } else { tr("Sync now") })).clicked() {
                    app.sync_now();
                }
                if ui.button(tr("Disconnect")).clicked() {
                    app.disconnect_cloud();
                }
            });
            ui.label(small_dim(tr("The access token is kept in the system keychain; your password is never stored.")));
            return;
        }
        ui.label(small_dim(tr("Sign in with your Bambu Lab account to import every print, with its outcome, grams and cover.")));
        ui.add_space(4.0);
        let busy = app.login.busy;
        match app.login.step {
            LoginStep::Credentials => {
                let mut submit = false;
                egui::Grid::new("login").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label(dim(tr("Email")));
                    ui.add(egui::TextEdit::singleline(&mut app.login.email).desired_width(260.0));
                    ui.end_row();
                    ui.label(dim(tr("Password")));
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut app.login.password)
                            .password(true)
                            .id(egui::Id::unique(crate::app::PASSWORD_FIELD))
                            .desired_width(260.0),
                    );
                    submit |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    let ready = !busy && !app.login.email.trim().is_empty() && !app.login.password.is_empty();
                    if ui.add_enabled(ready, egui::Button::new(tr("Sign in"))).clicked() {
                        submit = true;
                    }
                    if busy {
                        ui.spinner();
                    }
                });
                if submit && !busy && !app.login.email.trim().is_empty() && !app.login.password.is_empty() {
                    app.login_submit();
                }
            }
            LoginStep::Code => {
                if let Some(n) = &app.login.notice {
                    ui.label(dim(n));
                }
                let mut submit = false;
                ui.horizontal(|ui| {
                    ui.label(dim(tr("Code")));
                    let r = ui.add(egui::TextEdit::singleline(&mut app.login.code).desired_width(100.0).char_limit(6));
                    submit |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy && app.login.code.trim().len() == 6, egui::Button::new(tr("Verify"))).clicked() {
                        submit = true;
                    }
                    if ui.add_enabled(!busy, egui::Button::new(tr("Send a new code"))).clicked() {
                        app.login_resend();
                    }
                    if ui.button(tr("Back")).clicked() {
                        app.login.step = LoginStep::Credentials;
                        app.login.error = None;
                    }
                    if busy {
                        ui.spinner();
                    }
                });
                if submit && !busy && app.login.code.trim().len() == 6 {
                    app.login_verify();
                }
            }
        }
        if let Some(e) = &app.login.error {
            ui.label(RichText::new(e).color(DANGER));
        }
    });
}

/// Which cloud prints are imported, and a way to change it.
fn history_import(app: &mut SpoolyApp, ui: &mut Ui) {
    if let Some(mut pick) = app.settings.import_edit {
        ui.add_space(4.0);
        import_picker(ui, &mut pick);
        app.settings.import_edit = Some(pick);
        ui.label(small_dim(tr("Prints already imported stay, whatever you choose.")));
        ui.horizontal(|ui| {
            if ui.button(tr("Apply")).clicked() {
                app.store.set_history_import(pick.to_setting());
                app.settings.import_edit = None;
                app.sync_now();
            }
            if ui.button(tr("Cancel")).clicked() {
                app.settings.import_edit = None;
            }
        });
        ui.add_space(4.0);
        return;
    }
    let text = match app.store.settings.history_import {
        HistoryImport::Everything => tr("Imports your whole print history."),
        HistoryImport::Since(d) => trf!("Imports the prints started since {}.", i18n::date_short(d)),
        HistoryImport::Nothing => tr("Does not import your print history."),
    };
    ui.horizontal(|ui| {
        ui.label(small_dim(text));
        if ui.add_enabled(!app.syncing, egui::Button::new(tr("Change…")).small()).clicked() {
            app.settings.import_edit = Some(ImportPick::from_setting(app.store.settings.history_import));
        }
    });
}

fn privacy(app: &mut SpoolyApp, ui: &mut Ui) {
    section_label(ui, &tr("Privacy"), None);
    ui.add_space(4.0);
    card(ui, None, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        for line in [
            tr("Everything Spooly knows is saved only in its folder on this computer, readable by your user account alone."),
            tr("No analytics, no ads, no crash reports, no Spooly server. Spooly connects only to Bambu Lab, when you sign in or sync, and to GitHub, to see if a new version is out."),
            tr("Your Bambu password is never saved; the access key lives in the system keychain until you disconnect."),
        ] {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(icon::SHIELD_CHECK).color(ACCENT_TEXT));
                ui.add(egui::Label::new(small_dim(line)).wrap());
            });
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(format!("{} {}", icon::FOLDER_OPEN, tr("Show the data folder"))).clicked() {
                platform::reveal(app.store.data_dir());
            }
            if ui.button(format!("{} {}", icon::HAND_WAVING, tr("Show the welcome again"))).clicked() {
                app.onboarding.restart();
                app.store.settings.onboarding_done = false;
                app.store.settings_changed();
            }
        });
    });
}

fn data(app: &mut SpoolyApp, ui: &mut Ui) {
    section_label(ui, &tr("Data and backup"), None);
    ui.add_space(4.0);
    card(ui, None, |ui| {
        ui.label(small_dim(tr("A backup holds the library, the history, the queue, the projects and the covers. Backups from the earlier macOS build work too.")));
        ui.horizontal_wrapped(|ui| {
            if ui.button(format!("{} {}", icon::FILE_ZIP, tr("Export backup…"))).clicked() {
                let name = format!("Spooly {}.zip", chrono::Local::now().format("%Y-%m-%d"));
                if let Some(path) = rfd::FileDialog::new().set_file_name(name).add_filter("ZIP", &["zip"]).save_file() {
                    match backup::export_zip(&app.store, &path) {
                        Ok(()) => platform::reveal(&path),
                        Err(e) => app.alert = Some(Alert::info(tr("Backup"), trf!("Could not save the backup: {}", e))),
                    }
                }
            }
            if ui.button(format!("{} {}", icon::ARROW_COUNTER_CLOCKWISE, tr("Restore backup…"))).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("ZIP", &["zip"]).pick_file() {
                    app.alert = Some(Alert {
                        title: tr("Restore this backup?"),
                        message: tr("Everything in Spooly is replaced by the backup. A copy of the current data is saved first."),
                        action: Some((tr("Restore"), Box::new(move |app: &mut SpoolyApp| restore(app, &path)))),
                        close_label: tr("Cancel"),
                    });
                }
            }
            if ui.button(format!("{} {}", icon::TABLE, tr("Export history as CSV…"))).clicked() {
                let name = format!("Spooly history {}.csv", chrono::Local::now().format("%Y-%m-%d"));
                if let Some(path) = rfd::FileDialog::new().set_file_name(name).add_filter("CSV", &["csv"]).save_file() {
                    let csv = backup::history_csv(&app.store, i18n::color_name);
                    if let Err(e) = std::fs::write(&path, csv) {
                        app.alert = Some(Alert::info(tr("History"), trf!("Could not save the file: {}", e)));
                    }
                }
            }
            if ui.button(format!("{} {}", icon::FOLDER_OPEN, tr("Show the data folder"))).clicked() {
                platform::reveal(app.store.data_dir());
            }
        });
    });
}

fn restore(app: &mut SpoolyApp, path: &std::path::Path) {
    let syncing = app.syncing;
    let message = match app.store.restore_backup(path, syncing) {
        Ok(copy) => trf!("Backup restored. The previous data was saved in {}.", copy.display()),
        Err(RestoreError::NotABackup) => tr("This file is not a Spooly backup."),
        Err(RestoreError::Damaged(n)) => trf!("The backup is damaged ({}): nothing was changed.", n),
        Err(RestoreError::SyncInProgress) => tr("Wait for the sync to finish, then try again."),
        Err(RestoreError::Io(m)) => trf!("Could not restore the backup: {}", m),
    };
    app.alert = Some(Alert::info(tr("Backup"), message));
}

fn tools(app: &mut SpoolyApp, ui: &mut Ui) {
    let label = format!("{} {}", if app.settings.show_tools { icon::CARET_DOWN } else { icon::CARET_RIGHT }, tr("Troubleshooting"));
    if ui.add(egui::Button::new(RichText::new(label).color(TEXT_DIM)).frame(false)).clicked() {
        app.settings.show_tools = !app.settings.show_tools;
    }
    if !app.settings.show_tools {
        return;
    }
    card(ui, None, |ui| {
        ui.label(strong(trf!("Deleted spools ({})", app.store.deleted_spools.len()), 13.5));
        let mut trash = app.store.deleted_spools.clone();
        trash.sort_by(|a, b| b.deletion_date.cmp(&a.deletion_date));
        for d in &trash {
            ui.horizontal(|ui| {
                color_dot(ui, &d.spool.color, 9.0);
                ui.label(small_dim(format!("{} · {}", widgets::spool_line(&d.spool), i18n::date_short(d.deletion_date))));
                if ui.small_button(tr("Restore")).clicked() {
                    app.store.restore_deleted_spool(d.id);
                }
            });
        }
        if !trash.is_empty() && ui.button(RichText::new(tr("Empty the trash")).color(DANGER)).clicked() {
            app.alert = Some(Alert {
                title: tr("Empty the trash?"),
                message: tr("The deleted spools are removed for good. Their prints stay in the history, without a spool."),
                action: Some((tr("Empty"), Box::new(|app: &mut SpoolyApp| app.store.empty_trash()))),
                close_label: tr("Cancel"),
            });
        }
        ui.separator();
        let orphans: Vec<_> = app.store.prints_from_deleted_spools().into_iter().cloned().collect();
        ui.label(strong(trf!("Prints left without a spool by a deletion ({})", orphans.len()), 13.5));
        let mut open = None;
        for e in orphans.iter().take(30) {
            ui.horizontal(|ui| {
                if ui.link(&e.object_name).clicked() {
                    open = Some(e.id);
                }
                ui.label(small_dim(format!("{} · {}", i18n::date_short(e.date), i18n::grams_1(e.charged_grams()))));
            });
        }
        if let Some(id) = open {
            app.open_print(id);
        }
        ui.separator();
        let bad: Vec<String> = app.store.unreadable_files.iter().chain(&app.store.partially_read_files).cloned().collect();
        ui.label(strong(tr("Files that could not be read"), 13.5));
        if bad.is_empty() {
            ui.label(small_dim(tr("None.")));
        }
        for f in bad {
            ui.label(small_dim(f));
        }
    });
}
