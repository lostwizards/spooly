# Spooly

Spooly keeps track of the filament spools for a Bambu Lab 3D printer: how much filament each spool
has left, which spool every print used, and what the prints cost. It runs natively on **macOS** and
**Windows** and is written entirely in Rust.

- **Library**: your spools, grouped by material, with identical spools stacked. Add a spool, weigh
  it, mark one as preferred, archive or delete it.
- **History**: every print, read from Bambu Cloud and from the `.3mf` projects you slice. Each
  print is charged to a matching spool automatically. You can correct the outcome, the grams, the
  filament or the spool by hand.
- **Expenses**: spending month by month, the cost per print and per kilo, the most expensive
  models, a breakdown by material, and projects that group several prints together.
- **Queue**: a list of what to print next, with notes and links.
- **Alerts**: a system notification when a spool runs low.
- **Undo**: every change can be undone (⌘Z / Ctrl+Z).

The app is in English and Italian and follows the system language. You can change it in Settings.

## Install

Download the latest version from the
[Releases page](https://github.com/lostwizards/spooly/releases/latest).

### macOS

1. Download **Spooly-macOS.zip**. It runs on Apple Silicon and Intel Macs with macOS 11 or later.
2. Open the zip and drag **Spooly.app** into your **Applications** folder.
3. Open Spooly. Because the app is not notarized by Apple, macOS blocks it the first time and says
   it cannot verify the developer. Click **Done**, then go to **System Settings → Privacy &
   Security**, scroll down to the message about Spooly and click **Open Anyway**. You only have to
   do this once.

   If you prefer the Terminal, this does the same thing:

   ```sh
   xattr -dr com.apple.quarantine /Applications/Spooly.app
   ```

4. If you sign in to Bambu Cloud, macOS may ask whether Spooly can use the keychain. Click
   **Always Allow**: that is where Spooly keeps the Bambu access token.

### Windows

1. Download **Spooly-Windows.zip**. It runs on 64-bit Windows 10 and 11.
2. Extract **Spooly.exe** to a folder of your choice, for example
   `%LOCALAPPDATA%\Programs\Spooly`. Nothing else needs installing.
3. Open Spooly.exe. Because the app is not signed, Windows SmartScreen may show "Windows
   protected your PC". Click **More info**, then **Run anyway**.
4. To find Spooly in the Start menu, right-click Spooly.exe and choose **Pin to Start**. To start
   it with Windows, turn on **Open Spooly at login** in Settings.

### Updating

**Settings → Updates** tells you when a new version is out. Download it and replace the old app (macOS) or Spooly.exe (Windows). Your data is kept
in a separate folder (see [Your data](#your-data)), so nothing is lost.

## Where the data comes from

- **Bambu Cloud** (optional): sign in with your Bambu Lab account in Settings. Spooly then imports
  your print history, with outcomes, grams used and cover images. Your password is never stored;
  only the access token is kept, in the macOS Keychain or the Windows Credential Manager.
- **.3mf folder**: choose the folder where you save projects sliced in Bambu Studio or OrcaSlicer.
  Spooly reads the filament used by each plate.

Spooly is not affiliated with Bambu Lab. It uses the same web endpoints as Bambu's own apps.

## Your data

Everything is stored as JSON files on your computer:

| System  | Folder                                    |
|---------|-------------------------------------------|
| macOS   | `~/Library/Application Support/Spooly`    |
| Windows | `%APPDATA%\Spooly`                        |

To move your data, use **Settings → Data and backup**. Export a ZIP on one computer and restore it on
the other. Before a restore, Spooly saves a copy of the current data. **Settings → Data and backup**
also exports the history as CSV.

## Building from source

You need a recent stable Rust toolchain from [rustup](https://rustup.rs).

```sh
cargo run --release
```

To run the tests:

```sh
cargo test --workspace
```

### macOS app bundle

```sh
scripts/bundle-macos.sh
```

This creates `dist/Spooly.app`, signed ad hoc. Builds that are not notarized have to be allowed the
first time, as described in [Install](#macos).

### Windows

`cargo build --release` produces `target\release\spooly.exe`, with its icon embedded. It runs
without a console window.

### Development

- `SPOOLY_DATA_DIR=/some/folder` makes the app use another data folder, so you can test against a
  copy of your data.
- `SPOOLY_SCREENSHOTS=/some/folder` shows each page in turn, saves a PNG of it in that folder, then
  quits.

## Layout

- `crates/spooly-core`: everything without a user interface.
  - the data model, storage, undo and backups
  - the `.3mf` reader, the Bambu Cloud client and the statistics
  - the core has its own unit tests
- `crates/spooly`: the desktop app, built with [egui](https://github.com/emilk/egui) / eframe.
  - Closing the window keeps Spooly running in the menu bar (macOS) or the system tray (Windows), so
    syncing and alerts keep working.

## License

MIT. See [LICENSE](LICENSE).
