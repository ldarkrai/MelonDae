#![deny(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod advanced;
mod app;
mod canvas;
mod credentials;
mod diagnostics;
mod download;
mod gallery_browser;
mod gallery_panel;
mod gallery_thumbnails;
mod i18n;
mod image_chest;
mod jobs;
mod library;
mod playback;
mod presets;
mod project;
mod quality;
mod queue;
mod resources;
mod sharing;
mod theme;
mod thumbnails;

pub(crate) use app::Document;
use app::Editor;
use eframe::egui;
use melondae_core::APP_NAME;

const USER_AGENT: &str = concat!("Melondae/", env!("CARGO_PKG_VERSION"));

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1024.0, 600.0])
        .with_min_inner_size([640.0, 370.0])
        .with_drag_and_drop(true);
    if let Ok(image) = image::load_from_memory(include_bytes!("../../../assets/brand/melondae.png"))
    {
        let pixels = image.into_rgba8();
        let (width, height) = pixels.dimensions();
        viewport = viewport.with_icon(egui::IconData {
            rgba: pixels.into_raw(),
            width,
            height,
        });
    }
    eframe::run_native(
        APP_NAME,
        eframe::NativeOptions {
            renderer: eframe::Renderer::Glow,
            centered: true,
            viewport,
            ..Default::default()
        },
        Box::new(|creation| Ok(Box::new(Editor::new(&creation.egui_ctx)))),
    )
}
