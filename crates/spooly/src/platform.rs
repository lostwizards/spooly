//! Operating-system services: notifications, the cloud token in the system credential store,
//! launch at login, revealing files, and the menu bar / system tray icon.

use std::path::Path;

/// Shown by the system notification center. Sent from a thread: on some systems it blocks.
pub fn notify(title: String, body: String) {
    std::thread::spawn(move || {
        let _ = notify_rust::Notification::new().appname("Spooly").summary(&title).body(&body).show();
    });
}

const KEYRING_SERVICE: &str = "Spooly";
const KEYRING_ACCOUNT: &str = "bambu_cloud_token";

/// The Bambu Cloud token lives in the system credential store (macOS Keychain, Windows
/// Credential Manager), never in the data folder.
pub fn read_token() -> Option<String> {
    keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT).ok()?.get_password().ok().filter(|t| !t.is_empty())
}

pub fn save_token(token: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT).map_err(|e| e.to_string())?;
    entry.set_password(token).map_err(|e| e.to_string())
}

pub fn delete_token() {
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT) {
        let _ = entry.delete_credential();
    }
}

fn auto_launch() -> Option<auto_launch::AutoLaunch> {
    let exe = std::env::current_exe().ok()?;
    let mut path = exe.to_string_lossy().to_string();
    // Inside a macOS bundle, register the .app itself.
    if let Some(pos) = path.find(".app/Contents/MacOS/") {
        path.truncate(pos + 4);
    }
    auto_launch::AutoLaunchBuilder::new().set_app_name("Spooly").set_app_path(&path).build().ok()
}

pub fn set_launch_at_login(enabled: bool) -> Result<(), String> {
    let launcher = auto_launch().ok_or("launch at login is not available")?;
    let result = if enabled { launcher.enable() } else { launcher.disable() };
    result.map_err(|e| e.to_string())
}

/// Opens a folder in Finder / Explorer.
pub fn reveal(path: &Path) {
    let _ = open::that_detached(path);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod tray {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

    pub enum TrayCommand {
        Open,
        Sync,
        Quit,
    }

    pub struct Tray {
        _icon: TrayIcon,
        open: MenuItem,
        sync: MenuItem,
        quit: MenuItem,
        receiver: std::sync::mpsc::Receiver<TrayCommandRaw>,
    }

    pub enum TrayCommandRaw {
        Menu(tray_icon::menu::MenuId),
        Click,
    }

    /// The Swift app's menu bar icon (the filament coil), black on transparent: a template image
    /// on macOS, which the system tints for light and dark menu bars.
    fn glyph() -> Icon {
        let image = image::load_from_memory(include_bytes!("../../../assets/menubar-icon.png")).expect("valid icon").into_rgba8();
        let (w, h) = image.dimensions();
        Icon::from_rgba(image.into_raw(), w, h).expect("valid icon")
    }

    /// The app icon at tray size.
    #[cfg(not(target_os = "macos"))]
    fn app_icon(size: u32) -> Icon {
        let image = image::load_from_memory(include_bytes!("../../../assets/icon-256.png"))
            .map(|i| i.resize_exact(size, size, image::imageops::FilterType::Lanczos3).to_rgba8());
        match image {
            Ok(i) => Icon::from_rgba(i.into_raw(), size, size).expect("valid icon"),
            Err(_) => glyph(),
        }
    }

    impl Tray {
        pub fn new(labels: [String; 3], wake: impl Fn() + Send + Sync + 'static) -> Option<Tray> {
            let menu = Menu::new();
            let open = MenuItem::new(&labels[0], true, None);
            let sync = MenuItem::new(&labels[1], true, None);
            let quit = MenuItem::new(&labels[2], true, None);
            menu.append_items(&[&open, &sync, &PredefinedMenuItem::separator(), &quit]).ok()?;
            let builder = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("Spooly");
            // macOS: a monochrome template the menu bar tints. Windows: the colour app icon.
            #[cfg(target_os = "macos")]
            let builder = builder.with_icon_templated(glyph()).with_menu_on_left_click(true);
            #[cfg(not(target_os = "macos"))]
            let builder = builder.with_icon(app_icon(32)).with_menu_on_left_click(false);
            let icon = builder.build().ok()?;
            let (tx, rx) = std::sync::mpsc::channel();
            let wake = std::sync::Arc::new(wake);
            let (tx2, wake2) = (tx.clone(), wake.clone());
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
                let _ = tx.send(TrayCommandRaw::Menu(e.id));
                wake();
            })));
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                if let TrayIconEvent::DoubleClick { .. } = e {
                    let _ = tx2.send(TrayCommandRaw::Click);
                    wake2();
                }
            }));
            Some(Tray { _icon: icon, open, sync, quit, receiver: rx })
        }

        pub fn poll(&self) -> Vec<TrayCommand> {
            let mut out = vec![];
            while let Ok(raw) = self.receiver.try_recv() {
                match raw {
                    TrayCommandRaw::Click => out.push(TrayCommand::Open),
                    TrayCommandRaw::Menu(id) => {
                        if id == *self.open.id() {
                            out.push(TrayCommand::Open)
                        } else if id == *self.sync.id() {
                            out.push(TrayCommand::Sync)
                        } else if id == *self.quit.id() {
                            out.push(TrayCommand::Quit)
                        }
                    }
                }
            }
            out
        }
    }
}
