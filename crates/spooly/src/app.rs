//! The app window: a sidebar listing the sections, the page on the right, the undo notice, and
//! the background work (cloud sync, sign-in, folder watching, imports).

use crate::i18n::{self, tr, tr_msg};
use crate::pages;
use crate::platform;
use crate::theme::{self, *};
use crate::trf;
use egui::{Color32, CornerRadius, RichText, Sense, Ui, Vec2};
use egui_phosphor::regular as icon;
use spooly_core::cloud::{self, CloudError, LoginResult, RemoteTask};
use spooly_core::importer::{self, FolderWatcher};
use spooly_core::settings::HistoryImport;
use spooly_core::store::{Store, StoreEvent, NOTICE_DURATION};
use spooly_core::undo::Notice;
use spooly_core::{Id, PrintHistoryEntry};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Printer,
    Library,
    History,
    Money,
    Queue,
    Settings,
}

impl Tab {
    const SIDEBAR: [Tab; 5] = [Tab::Printer, Tab::Library, Tab::History, Tab::Money, Tab::Queue];

    pub fn title(self) -> String {
        match self {
            Tab::Printer => tr("Printer"),
            Tab::Library => tr("Library"),
            Tab::History => tr("History"),
            Tab::Money => tr("Expenses"),
            Tab::Queue => tr("Queue"),
            Tab::Settings => tr("Settings"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Tab::Printer => icon::PRINTER,
            Tab::Library => icon::CYLINDER,
            Tab::History => icon::CLOCK_COUNTER_CLOCKWISE,
            Tab::Money => icon::CURRENCY_EUR,
            Tab::Queue => icon::LIST_BULLETS,
            Tab::Settings => icon::GEAR_SIX,
        }
    }
}

/// A message shown in a modal box, with an optional second action.
pub struct Alert {
    pub title: String,
    pub message: String,
    /// Label and action of a second button (the first one just closes).
    pub action: Option<(String, Box<dyn FnOnce(&mut SpoolyApp)>)>,
    pub close_label: String,
}

impl Alert {
    pub fn info(title: impl Into<String>, message: impl Into<String>) -> Alert {
        Alert { title: title.into(), message: message.into(), action: None, close_label: tr("OK") }
    }
}

pub enum LoginStep {
    Credentials,
    Code,
}

pub enum LoginReply {
    Login(Result<LoginResult, CloudError>),
    Code(Result<String, CloudError>),
    Resent,
}

pub struct LoginState {
    pub email: String,
    pub password: String,
    pub code: String,
    pub step: LoginStep,
    pub busy: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    receiver: Option<Receiver<LoginReply>>,
}

/// What the sync thread reports, in this order: the history page by page, then the covers.
enum SyncMsg {
    Page {
        tasks: Vec<RemoteTask>,
        total: Option<i64>,
    },
    /// Every page arrived: the sync counts as done even if covers are still coming.
    HistoryDone {
        total: Option<i64>,
    },
    CoversStarted(usize),
    Cover(String),
    Finished(Result<(), CloudError>),
}

/// How far the running sync got, for the status lines.
#[derive(Clone, Copy, Debug, Default)]
pub struct SyncProgress {
    /// True for the first sync (the whole history), false for an incremental one.
    pub full: bool,
    pub prints: usize,
    pub total: Option<i64>,
    /// Covers saved and to download, once the history is in.
    pub covers: Option<(usize, usize)>,
}

pub struct SpoolyApp {
    pub store: Store,
    pub tab: Tab,
    pub ctx: egui::Context,
    pub library: pages::library::State,
    pub history: pages::history::State,
    pub money: pages::money::State,
    pub queue: pages::queue::State,
    pub onboarding: pages::onboarding::State,
    pub settings: pages::settings::State,
    pub login: LoginState,
    pub alert: Option<Alert>,
    pub syncing: bool,
    pub sync_error: Option<String>,
    pub sync_progress: SyncProgress,
    pub folder_error: Option<String>,
    sync_rx: Option<Receiver<SyncMsg>>,
    last_auto_sync: Option<Instant>,
    was_focused: bool,
    watcher: Option<FolderWatcher>,
    folder_tx: Sender<Vec<PrintHistoryEntry>>,
    folder_rx: Receiver<Vec<PrintHistoryEntry>>,
    import_rx: Option<Receiver<Option<(Vec<PrintHistoryEntry>, String)>>>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    tray: Option<platform::tray::Tray>,
    quitting: bool,
    pub shots: Option<crate::devshot::Shots>,
}

/// Overwrites a secret before freeing it, so it does not linger in freed memory.
pub fn wipe(secret: &mut String) {
    // Zero bytes are valid UTF-8, so the string stays well formed.
    unsafe { secret.as_bytes_mut() }.fill(0);
    secret.clear();
}

/// Id of every password field: its undo history (which holds what was typed) is dropped with
/// `forget_password_field`.
pub const PASSWORD_FIELD: &str = "bambu-password";

pub fn forget_password_field(ctx: &egui::Context) {
    let id = egui::Id::unique(PASSWORD_FIELD);
    egui::text_edit::TextEditState::default().store(ctx, id);
}

pub fn cloud_error_text(e: &CloudError) -> String {
    match e {
        CloudError::Network(m) => trf!("Could not reach Bambu Cloud: {}", m),
        CloudError::InvalidResponse => tr("Unexpected response from the Bambu server."),
        CloudError::WrongCredentials => tr("Invalid email, password or code."),
        CloudError::SessionExpired => tr("Bambu session expired: disconnect and reconnect the account from Settings → Cloud."),
        CloudError::ServerError(s) => trf!("The Bambu server answered with an error ({}). Try again later.", s),
    }
}

impl SpoolyApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::setup(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let store = Store::open(spooly_core::store::default_data_dir());
        i18n::set_language(store.settings.language.as_deref());
        let (folder_tx, folder_rx) = channel();
        let email = store.settings.cloud_email.clone().unwrap_or_default();
        let mut app = SpoolyApp {
            store,
            tab: Tab::Printer,
            ctx: cc.egui_ctx.clone(),
            library: Default::default(),
            history: Default::default(),
            money: Default::default(),
            queue: Default::default(),
            onboarding: Default::default(),
            settings: Default::default(),
            login: LoginState {
                email,
                password: String::new(),
                code: String::new(),
                step: LoginStep::Credentials,
                busy: false,
                error: None,
                notice: None,
                receiver: None,
            },
            alert: None,
            syncing: false,
            sync_error: None,
            sync_progress: SyncProgress::default(),
            folder_error: None,
            sync_rx: None,
            last_auto_sync: None,
            was_focused: true,
            watcher: None,
            folder_tx,
            folder_rx,
            import_rx: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            tray: None,
            quitting: false,
            shots: crate::devshot::Shots::from_env(),
        };
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            let ctx = cc.egui_ctx.clone();
            app.tray = platform::tray::Tray::new([tr("Open Spooly"), tr("Sync now"), tr("Quit Spooly")], move || ctx.request_repaint());
        }
        if let Some(folder) = app.store.settings.bambu_folder.clone() {
            app.start_watching(PathBuf::from(folder));
        }
        app.sync_automatically();
        app
    }

    // MARK: - Folder watching and imports

    pub fn set_bambu_folder(&mut self, folder: PathBuf) {
        self.store.settings.bambu_folder = Some(folder.to_string_lossy().to_string());
        self.store.settings_changed();
        self.start_watching(folder);
    }

    fn start_watching(&mut self, folder: PathBuf) {
        let ctx = self.ctx.clone();
        let watcher = FolderWatcher::start(folder, self.folder_tx.clone(), move || ctx.request_repaint());
        self.folder_error = (!watcher.readable).then(|| tr("Cannot read the folder: choose it again."));
        self.watcher = Some(watcher);
    }

    pub fn watched_folder(&self) -> Option<&std::path::Path> {
        self.watcher.as_ref().map(|w| w.folder.as_path())
    }

    /// A single .3mf chosen by the user, read in the background.
    pub fn import_file(&mut self, path: PathBuf) {
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let _ = tx.send(importer::read_entries(&path).map(|e| (e, name)));
            ctx.request_repaint();
        });
        self.import_rx = Some(rx);
    }

    // MARK: - Cloud

    pub fn has_cloud_token(&self) -> bool {
        self.store.settings.cloud_email.is_some()
    }

    /// Automatic sync (launch, window focused again), at most once a minute.
    pub fn sync_automatically(&mut self) {
        // During the welcome, the sync waits for the user to choose what to import.
        if !self.store.settings.auto_cloud_sync || !self.store.settings.onboarding_done {
            return;
        }
        if self.last_auto_sync.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return;
        }
        self.sync_now();
    }

    pub fn sync_now(&mut self) {
        if self.syncing || self.store.settings.cloud_email.is_none() || self.store.settings.history_import == HistoryImport::Nothing {
            return;
        }
        let Some(token) = platform::read_token() else { return };
        self.last_auto_sync = Some(Instant::now());
        self.syncing = true;
        self.sync_error = None;
        let since = self.store.sync_since();
        self.sync_progress = SyncProgress { full: since.is_none(), ..Default::default() };
        let cached = self.store.cached_cover_task_ids();
        let covers = self.store.covers_dir();
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let client = cloud::Client::new();
            let send = |m: SyncMsg| {
                let _ = tx.send(m);
                ctx.request_repaint();
            };
            // The history first, a page at a time, so the prints show up within seconds; the
            // covers (the slow part) afterwards.
            let mut requests = vec![];
            let result = client.download_history(&token, since, 200, |tasks, total| {
                requests
                    .extend(tasks.iter().filter(|t| !cached.contains(&t.id)).filter_map(|t| Some((t.id.clone(), t.cover_url.clone()?))));
                send(SyncMsg::Page { tasks, total });
            });
            let total = match result {
                Ok(total) => total,
                Err(e) => return send(SyncMsg::Finished(Err(e))),
            };
            send(SyncMsg::HistoryDone { total });
            if !requests.is_empty() {
                send(SyncMsg::CoversStarted(requests.len()));
                client.download_covers(&requests, 8, |id, data| {
                    if Store::save_cover(id, &data, &covers) {
                        send(SyncMsg::Cover(id.to_string()));
                    }
                });
            }
            send(SyncMsg::Finished(Ok(())));
        });
        self.sync_rx = Some(rx);
    }

    fn run_login(&mut self, job: impl FnOnce(&cloud::Client) -> LoginReply + Send + 'static) {
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        self.login.busy = true;
        self.login.error = None;
        std::thread::spawn(move || {
            let _ = tx.send(job(&cloud::Client::new()));
            ctx.request_repaint();
        });
        self.login.receiver = Some(rx);
    }

    /// Sends the email and password to Bambu. The password leaves the field right away (whatever
    /// the answer, it has to be typed again) and is overwritten in memory once Bambu answered.
    pub fn login_submit(&mut self) {
        let email = self.login.email.trim().to_string();
        let mut password = std::mem::take(&mut self.login.password);
        forget_password_field(&self.ctx);
        self.run_login(move |c| {
            let reply = LoginReply::Login(c.login(&email, &password));
            wipe(&mut password);
            reply
        });
    }

    pub fn login_verify(&mut self) {
        let (email, code) = (self.login.email.trim().to_string(), self.login.code.trim().to_string());
        self.run_login(move |c| LoginReply::Code(c.verify_code(&email, &code)));
    }

    pub fn login_resend(&mut self) {
        let email = self.login.email.trim().to_string();
        self.run_login(move |c| {
            let _ = c.send_verification_code(&email);
            LoginReply::Resent
        });
    }

    fn connected(&mut self, token: String) {
        if let Err(e) = platform::save_token(&token) {
            self.login.error = Some(trf!("Could not save the token in the system keychain: {}", e));
            return;
        }
        self.store.settings.cloud_email = Some(self.login.email.trim().to_string());
        self.store.reset_cloud_sync_state();
        wipe(&mut self.login.password);
        forget_password_field(&self.ctx);
        self.login.code.clear();
        self.login.step = LoginStep::Credentials;
        self.last_auto_sync = None;
        // In the welcome, the sync starts once the user has chosen what to import.
        if self.store.settings.onboarding_done {
            self.sync_now();
        }
    }

    pub fn disconnect_cloud(&mut self) {
        platform::delete_token();
        self.store.settings.cloud_email = None;
        self.store.reset_cloud_sync_state();
        self.sync_error = None;
        // Whatever the running sync still sends is dropped.
        self.sync_rx = None;
        self.syncing = false;
    }

    /// The running sync, with how far it got: "Importing prints… 150 of 420".
    pub fn sync_status(&self) -> Option<String> {
        if !self.syncing {
            return None;
        }
        let p = self.sync_progress;
        Some(match (p.covers, p.total) {
            (Some((done, n)), _) => trf!("Downloading covers… {} of {}", done, n),
            (None, Some(total)) if p.full && p.prints > 0 => trf!("Importing prints… {} of {}", p.prints, total.max(p.prints as i64)),
            _ => tr("Syncing…"),
        })
    }

    // MARK: - Background results and notifications

    fn poll_background(&mut self) {
        let sync_msgs: Vec<SyncMsg> = self.sync_rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        let mut covers = vec![];
        for msg in sync_msgs {
            match msg {
                SyncMsg::Page { tasks, total } => {
                    self.sync_progress.prints += tasks.len();
                    self.sync_progress.total = total;
                    self.store.import_cloud_tasks(tasks);
                }
                SyncMsg::HistoryDone { total } => self.store.finish_cloud_sync(total),
                SyncMsg::CoversStarted(n) => self.sync_progress.covers = Some((0, n)),
                SyncMsg::Cover(id) => {
                    if let Some((done, _)) = &mut self.sync_progress.covers {
                        *done += 1;
                    }
                    covers.push(id);
                }
                SyncMsg::Finished(result) => {
                    self.sync_rx = None;
                    self.syncing = false;
                    if let Err(e) = result {
                        self.sync_error = Some(cloud_error_text(&e));
                    }
                }
            }
        }
        if !covers.is_empty() {
            self.store.attach_covers(&covers);
        }
        if let Some(rx) = &self.login.receiver {
            if let Ok(reply) = rx.try_recv() {
                self.login.receiver = None;
                self.login.busy = false;
                match reply {
                    LoginReply::Login(Ok(LoginResult::Success { token })) => self.connected(token),
                    LoginReply::Login(Ok(LoginResult::VerificationCodeRequired)) => {
                        self.login.step = LoginStep::Code;
                        self.login.notice = Some(tr("Check your email: Bambu sent you a 6-digit code."));
                    }
                    LoginReply::Code(Ok(token)) => self.connected(token),
                    LoginReply::Login(Err(e)) | LoginReply::Code(Err(e)) => self.login.error = Some(cloud_error_text(&e)),
                    LoginReply::Resent => self.login.notice = Some(tr("A new code is on its way.")),
                }
            }
        }
        while let Ok(entries) = self.folder_rx.try_recv() {
            self.store.register_local_prints(entries);
        }
        if let Some(rx) = &self.import_rx {
            if let Ok(result) = rx.try_recv() {
                self.import_rx = None;
                match result {
                    None => {
                        self.alert = Some(Alert::info(
                            tr("History"),
                            tr("This file has no slicing data: slice it in Bambu Studio and save it again."),
                        ))
                    }
                    Some((entries, name)) => {
                        let r = self.store.import_manual(entries, &name);
                        if r.cloud_matches.is_empty() {
                            self.alert =
                                Some(Alert::info(tr("History"), trf!("Imported {} filament entries from {}.", r.entry_count, name)));
                        } else {
                            let m = &r.cloud_matches[0];
                            let ids: Vec<Id> = r.cloud_matches.iter().map(|m| m.local_id).collect();
                            self.alert = Some(Alert {
                                title: tr("History"),
                                message: trf!(
                                    "This print looks like the cloud print \"{}\" of {}: it was left out of the spool count so it is not charged twice.",
                                    m.cloud_name,
                                    i18n::date_short(m.cloud_date)
                                ),
                                action: Some((tr("Count it anyway"), Box::new(move |app: &mut SpoolyApp| app.store.set_excluded_from_stock(&ids, false)))),
                                close_label: tr("Leave it excluded"),
                            });
                        }
                    }
                }
            }
        }
        for event in std::mem::take(&mut self.store.events) {
            let (title, body) = match event {
                StoreEvent::LowStock { spool, other_grams, other_count } => {
                    let title = if spool.is_empty() {
                        trf!("Spool #{} finished", spool.number)
                    } else {
                        trf!("Spool #{} almost finished", spool.number)
                    };
                    let brand = if spool.brand.is_empty() { String::new() } else { format!(" ({})", spool.brand) };
                    let mut body = trf!(
                        "{} – {}{}: {} left.",
                        spool.material,
                        i18n::color_name(&spool.color),
                        brand,
                        i18n::grams(spool.remaining_grams)
                    );
                    body.push(' ');
                    body.push_str(&if other_count > 0 {
                        trf!("There are {} more identical ones in the library ({}).", other_count, i18n::grams(other_grams))
                    } else {
                        tr("There are no other identical spools in the library.")
                    });
                    (title, body)
                }
                StoreEvent::CloudShrank { previous, now, stored } => (
                    tr("Bambu Cloud has fewer prints than before"),
                    trf!("It had {}, now {}. The {} prints saved in Spooly are all kept.", previous, now, stored),
                ),
                StoreEvent::LocalPrintsLost { before, after } => {
                    (tr("Prints missing after the sync"), trf!("Before {}, now {}. Use Undo or restore a backup.", before, after))
                }
            };
            platform::notify(title, body);
        }
    }

    pub fn show_window(&self) {
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    pub fn quit(&mut self) {
        self.quitting = true;
        self.store.flush();
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn open_print(&mut self, id: Id) {
        self.history.focus = Some(id);
        self.tab = Tab::History;
    }

    pub fn open_spool(&mut self, id: Id) {
        self.library.route = pages::library::Route::SpoolHistory(id);
        self.tab = Tab::Library;
    }

    // MARK: - Drawing

    fn sidebar(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, SIDEBAR_PANEL);
        let line = egui::Rect::from_min_max(egui::pos2(rect.right() - 1.0, rect.top()), rect.right_bottom());
        ui.painter().rect_filled(line, 0.0, Color32::from_black_alpha(140));
        // The title bar area: the window's buttons sit here and it moves the window.
        let title_bar = egui::Rect::from_min_size(rect.min, Vec2::new(rect.width(), TOOLBAR_HEIGHT));
        window_drag(ui, title_bar, "sidebar-drag");
        ui.add_space(TOOLBAR_HEIGHT + 4.0);
        let pending = self.store.queue.iter().filter(|q| !q.is_completed).count();
        for tab in Tab::SIDEBAR {
            let selected = self.tab == tab;
            let (row, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
            let inner = row.shrink2(Vec2::new(10.0, 1.0));
            if selected {
                ui.painter().rect_filled(inner, CornerRadius::same(8), Color32::from_white_alpha(26));
            } else if response.hovered() {
                ui.painter().rect_filled(inner, CornerRadius::same(8), Color32::from_white_alpha(10));
            }
            let glyph = egui::RichText::new(tab.icon()).size(15.0);
            let _ = glyph;
            ui.painter().text(
                inner.left_center() + Vec2::new(17.0, 0.0),
                egui::Align2::CENTER_CENTER,
                tab.icon(),
                regular(16.0),
                ACCENT_TEXT,
            );
            ui.painter().text(inner.left_center() + Vec2::new(34.0, 0.0), egui::Align2::LEFT_CENTER, tab.title(), regular(13.0), TEXT);
            if tab == Tab::Queue && pending > 0 {
                ui.painter().text(
                    inner.right_center() - Vec2::new(10.0, 0.0),
                    egui::Align2::RIGHT_CENTER,
                    pending.to_string(),
                    sf(12.0, Weight::Medium),
                    TEXT_DIM,
                );
            }
            if response.clicked() {
                self.tab = tab;
            }
        }
        // The printer and the sync state, always visible at the bottom.
        let bottom = ui.max_rect().bottom();
        let footer = egui::Rect::from_min_max(egui::pos2(rect.left(), bottom - 62.0), egui::pos2(rect.right() - 1.0, bottom));
        let footer_click = ui.interact(footer, egui::Id::unique("sidebar-footer"), Sense::click());
        if footer_click.clicked() {
            self.tab = Tab::Printer;
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(footer.shrink2(Vec2::new(14.0, 12.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (image, _) = ui.allocate_exact_size(Vec2::new(40.0, 36.0), Sense::hover());
                crate::widgets::paint_printer(ui, image, self.store.settings.printer_model.as_deref());
                let status = if let Some(s) = self.sync_status() {
                    s
                } else if let Some(last) = self.store.settings.last_cloud_sync {
                    trf!("Sync {}", i18n::sync_description(last))
                } else if self.has_cloud_token() && self.store.settings.history_import == HistoryImport::Nothing {
                    tr("History import off")
                } else if self.has_cloud_token() {
                    tr("Not synced yet")
                } else {
                    tr("Cloud not connected")
                };
                let text_width = (ui.available_width() - 38.0).max(40.0);
                ui.allocate_ui_with_layout(Vec2::new(text_width, 30.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(
                        egui::Label::new(egui::RichText::new(pages::printer::printer_name(&self.store)).font(semibold(12.0))).truncate(),
                    );
                    ui.add(egui::Label::new(egui::RichText::new(status).size(10.5).color(TEXT_DIM)).truncate());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let r = ui
                        .add(
                            egui::Button::new(egui::RichText::new(icon::GEAR_SIX).size(16.0).color(TEXT_DIM))
                                .frame(false)
                                .min_size(Vec2::splat(28.0)),
                        )
                        .on_hover_text(trf!("{} (⌘,)", tr("Settings")));
                    if r.clicked() {
                        self.tab = Tab::Settings;
                    }
                });
            });
        });
    }

    fn undo_toast(&mut self, ui: &mut Ui, page: egui::Rect) {
        let Some((notice, shown)) = self.store.notice.clone() else { return };
        if shown.elapsed() > NOTICE_DURATION {
            self.store.dismiss_notice();
            return;
        }
        self.ctx.request_repaint_after(NOTICE_DURATION.saturating_sub(shown.elapsed()));
        let (text, button, undo) = match &notice {
            Notice::Done(m) => (trf!("Done: {}", tr_msg(m)), tr("Undo"), true),
            Notice::Undone(m) => (trf!("Undone: {}", tr_msg(m)), tr("Redo"), false),
        };
        let area = egui::Area::new(egui::Id::unique("undo-toast"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -18.0))
            .constrain_to(page);
        area.show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(CARD_RAISED)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(14, 8))
                .stroke(egui::Stroke::new(1.0, Color32::from_white_alpha(18)))
                .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(120) })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon::ARROW_COUNTER_CLOCKWISE).color(ACCENT_TEXT));
                        ui.label(text);
                        if accent_button(ui, button).clicked() {
                            if undo {
                                self.store.undo()
                            } else {
                                self.store.redo()
                            }
                        }
                        if ui.add(egui::Button::new(RichText::new(icon::X).color(TEXT_DIM)).frame(false)).clicked() {
                            self.store.dismiss_notice();
                        }
                    });
                });
        });
    }

    fn alert_modal(&mut self, ctx: &egui::Context) {
        let Some(alert) = &self.alert else { return };
        let mut close = false;
        let mut run_action = false;
        egui::Modal::new(egui::Id::unique("alert")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label(strong(&alert.title, 16.0));
            ui.add_space(4.0);
            ui.label(&alert.message);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if let Some((label, _)) = &alert.action {
                    if accent_button(ui, label).clicked() {
                        run_action = true;
                    }
                }
                if ui.button(&alert.close_label).clicked() {
                    close = true;
                }
            });
        });
        if run_action {
            if let Some(Alert { action: Some((_, f)), .. }) = self.alert.take() {
                f(self);
            }
        } else if close {
            self.alert = None;
        }
    }

    fn data_warning(&mut self, ui: &mut Ui) {
        let files: Vec<String> = self.store.unreadable_files.iter().chain(&self.store.partially_read_files).cloned().collect();
        if files.is_empty() || self.settings.data_warning_dismissed {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::WARNING).color(AMBER));
            ui.label(
                RichText::new(trf!("Some data could not be read ({}): a copy was kept next to the file.", files.join(", "))).color(AMBER),
            );
            if ui.small_button(tr("Show")).clicked() {
                platform::reveal(self.store.data_dir());
            }
            if ui.small_button(icon::X).on_hover_text(tr("Close")).clicked() {
                self.settings.data_warning_dismissed = true;
            }
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        // Text fields keep their own undo.
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let redo = ctx.input_mut(|i| {
            i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z))
                || i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Y))
        });
        if redo {
            self.store.redo();
        } else if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Z))) {
            self.store.undo();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma))) {
            self.tab = Tab::Settings;
        }
    }
}

/// The title bar area of a borderless-looking window: dragging it moves the window, a double
/// click zooms it, as in a native title bar.
fn window_drag(ui: &mut Ui, rect: egui::Rect, id: &str) {
    let r = ui.interact(rect, egui::Id::unique(id), Sense::click_and_drag());
    if r.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if r.double_clicked() {
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
}

impl eframe::App for SpoolyApp {
    /// Runs even while the window is hidden: background results, tray, notifications.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_background();
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some(tray) = &self.tray {
            for command in tray.poll() {
                match command {
                    platform::tray::TrayCommand::Open => self.show_window(),
                    platform::tray::TrayCommand::Sync => self.sync_now(),
                    platform::tray::TrayCommand::Quit => self.quit(),
                }
            }
        }
        // Closing the window keeps Spooly running in the menu bar / tray.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && self.tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if cfg!(target_os = "macos") {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.was_focused {
            self.sync_automatically();
        }
        self.was_focused = focused;
        if self.syncing || self.login.busy || self.import_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        // Folder watcher results arrive by themselves (it wakes the app), but make sure a hidden
        // window keeps polling now and then.
        ctx.request_repaint_after(Duration::from_secs(5));
        self.store.flush();
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        crate::devshot::Shots::tick(self, &ctx);
        if !self.store.settings.onboarding_done {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(PAGE)).show(ui, |ui| pages::onboarding::show(self, ui));
            self.alert_modal(&ctx);
            return;
        }
        self.shortcuts(&ctx);
        egui::Panel::left("sidebar")
            .exact_size(SIDEBAR_WIDTH)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR_PANEL))
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(PAGE)).show(ui, |ui| {
            let page = ui.max_rect();
            theme::paint_page_background(ui, page);
            let bar = egui::Rect::from_min_size(page.min, Vec2::new(page.width(), TOOLBAR_HEIGHT));
            window_drag(ui, bar, "toolbar-drag");
            ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, egui::Stroke::new(1.0, Color32::from_black_alpha(70)));
            theme::set_toolbar_rect(&ctx, bar);
            egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: TOOLBAR_HEIGHT as i8, bottom: 0 }).show(ui, |ui| {
                self.data_warning(ui);
                match self.tab {
                    Tab::Printer => pages::printer::show(self, ui),
                    Tab::Library => pages::library::show(self, ui),
                    Tab::History => pages::history::show(self, ui),
                    Tab::Money => pages::money::show(self, ui),
                    Tab::Queue => pages::queue::show(self, ui),
                    Tab::Settings => pages::settings::show(self, ui),
                }
            });
            self.undo_toast(ui, page);
        });
        self.alert_modal(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.store.flush();
    }
}
