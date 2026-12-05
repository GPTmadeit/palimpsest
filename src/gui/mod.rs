//! `palimpsest gui`: the desktop window.

mod app;
mod galaxy;
mod model;
mod printer;

use eframe::egui;
use std::path::PathBuf;

pub fn run(files: Vec<PathBuf>) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("palimpsest")
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([900.0, 600.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("palimpsest", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, files)))))
        .map_err(|e| anyhow::anyhow!("couldn't open a window ({e}). On a machine without a display, use the command line: `palimpsest FILE.pdf`, or `palimpsest --help`"))
}
