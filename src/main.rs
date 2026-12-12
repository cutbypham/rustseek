#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod calculator;
mod clipboard;
mod commands;
mod hotkey;
mod icons;
mod indexer;
mod store;
mod updater;

use app::RaycastApp;
use eframe::egui;
use std::sync::Arc;

fn load_app_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/logo_48.rgba").to_vec(),
        width: 48,
        height: 48,
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rustseek")
            .with_icon(Arc::new(load_app_icon()))
            .with_inner_size([720.0, 460.0])
            .with_min_inner_size([540.0, 320.0])
            .with_decorations(false)
            .with_transparent(false)
            .with_always_on_top()
            .with_resizable(false),
        ..Default::default()
    };

    eframe::run_native(
        "Rustseek",
        options,
        Box::new(|cc| Ok(Box::new(RaycastApp::new(cc, "Win")))),
    )
}
