#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backend;
#[cfg(windows)]
mod readme_web;
mod recipe;
mod ui;
mod updates;

fn main() -> eframe::Result {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("Gitstore {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let icon = eframe::egui::IconData {
        rgba: include_bytes!("../assets/gitstore-64.rgba").to_vec(),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([800.0, 540.0])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "Gitstore",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
