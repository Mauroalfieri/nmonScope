//! Icona dell'applicazione (monogramma «nS»), incorporata nell'eseguibile.
//! I sorgenti sono in assets/icon/ (SVG + PNG esportati).

use eframe::egui;

/// Icona della finestra / barra delle applicazioni.
const PNG_256: &[u8] = include_bytes!("../assets/icon/png/nmonscope-256.png");
/// Logo mostrato nell'intestazione (nitido anche su schermi ad alta densità).
const PNG_128: &[u8] = include_bytes!("../assets/icon/png/nmonscope-128.png");

pub fn window_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(PNG_256).ok()
}

pub fn logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let d = eframe::icon_data::from_png_bytes(PNG_128).ok()?;
    let img = egui::ColorImage::from_rgba_unmultiplied([d.width as usize, d.height as usize], &d.rgba);
    Some(ctx.load_texture("nmonscope-logo", img, egui::TextureOptions::LINEAR))
}
