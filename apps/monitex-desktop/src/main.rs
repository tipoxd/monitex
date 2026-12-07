//! Punto de entrada de la aplicación de escritorio (Linux, Windows, macOS).
//!
//! La UI vive en `monitex-ui` (compartida con el futuro móvil); aquí solo se
//! abre la ventana con CPUI.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cpui::Options;
use monitex_core::BRANDING;
use monitex_ui::MonitexApp;

fn main() -> Result<(), cpui::Error> {
    let mut options = Options::new(BRANDING.product_name).size(1100, 760);
    // Icono de ventana/taskbar (Windows/Linux); en macOS lo pone el bundle.
    if let Ok(icon) =
        cpui::Bitmap::from_png(include_bytes!("../../../assets/branding/icons/256x256.png"))
    {
        options = options.icon(icon);
    }
    // Útil para capturas y pruebas: MONITEX_WINDOW_POS="x,y".
    if let Ok(value) = std::env::var("MONITEX_WINDOW_POS")
        && let Some((x, y)) = value.split_once(',')
        && let (Ok(x), Ok(y)) = (x.trim().parse::<f32>(), y.trim().parse::<f32>())
    {
        options = options.position(x, y);
    }
    cpui::run(options, MonitexApp::new())
}
