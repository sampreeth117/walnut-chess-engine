#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assets;
mod audio;
mod engine;
mod storage;
mod theme;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Walnut Chess — Rust Bitboard Studio")
            .with_inner_size([1240.0, 740.0])
            .with_min_inner_size([920.0, 620.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Walnut Chess",
        options,
        Box::new(|cc| Ok(Box::new(app::WalnutChessApp::new(cc)))),
    )
}
