#![windows_subsystem = "windows"]
mod audio;
mod cue;
mod decoder;
mod dsd;
mod library;
mod order;
mod player;
mod sacd;
mod spectrum;
#[cfg(test)]
mod tests;
mod ui;
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::{Path, PathBuf};
const NAME: &str = "Omango-Hifiplayer";
fn ext(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn launch() -> anyhow::Result<()> {
    let _rt = decoder::Runtime::new()?;
    let mut args = std::env::args_os().skip(1);
    let mut data = None;
    while let Some(k) = args.next() {
        if k == "--data" {
            data = args.next().map(PathBuf::from)
        }
    }
    let dir = data.unwrap_or_else(|| {
        let app = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into()));
        let main = app.join("Omango");
        let old = app.join("Sonora");
        if !main.join("library.sqlite3").exists() && old.join("library.sqlite3").exists() {
            old
        } else {
            main
        }
    });
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("library.sqlite3");
    let db = library::init(&path)?;
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1230., 829.])
            .with_min_inner_size([1024., 680.])
            .with_icon(ui::icon()),
        ..Default::default()
    };
    eframe::run_native(
        NAME,
        opts,
        Box::new(move |cc| {
            ui::style(&cc.egui_ctx);
            let hwnd = match cc.window_handle()?.as_raw() {
                RawWindowHandle::Win32(w) => w.hwnd.get(),
                _ => 0,
            };
            Ok(Box::new(player::Player::new(path, db, hwnd)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
fn main() {
    if let Err(e) = launch() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(NAME)
            .set_description(format!("{e:#}"))
            .show();
    }
}
