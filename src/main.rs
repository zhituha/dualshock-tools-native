#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;

use app::DualSenseApp;

fn main() -> eframe::Result<()> {
    let _ = env_logger::try_init();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([980.0, 720.0])
            .with_min_inner_size([800.0, 560.0])
            .with_title("DualShock Tools"),
        ..Default::default()
    };
    eframe::run_native(
        "DualShock Tools",
        options,
        Box::new(|cc| Ok(Box::new(DualSenseApp::new(cc)))),
    )
}
