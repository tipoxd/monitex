//! Capturas deterministas de la UI sin abrir ventana (render offscreen de CPUI).
//!
//! Uso: `MONITEX_SHOT=/tmp/ui.png MONITEX_DEV_SCREEN=detail MONITEX_SHOT_SIZE=420x900 cargo run -p monitex-ui --example screenshot`
//!
//! Necesita un servidor con sesión válida en `~/.config/monitex/session.json`
//! (salvo para la pantalla de login).

use std::time::{Duration, Instant};

use cpui::{Context, Offscreen, Theme};
use monitex_ui::MonitexApp;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::var("MONITEX_SHOT").unwrap_or_else(|_| "/tmp/monitex-ui.png".to_owned());
    let (width, height) = std::env::var("MONITEX_SHOT_SIZE")
        .ok()
        .and_then(|size| {
            let (width, height) = size.split_once('x')?;
            Some((width.parse::<f32>().ok()?, height.parse::<f32>().ok()?))
        })
        .unwrap_or((1100.0, 760.0));
    let mut app = MonitexApp::new();
    let mut target = Offscreen::new(width, height, 1.0)?;
    // Para capturar el tema claro sin esperar el fundido de CPUI.
    let initial_theme = if std::env::var_os("MONITEX_SHOT_LIGHT").is_some() {
        Theme::light()
    } else {
        Theme::dark()
    };
    let mut context = Context::new(initial_theme);
    if let Ok(size) = std::env::var("MONITEX_SHOT_FONT_SIZE")
        && let Ok(size) = size.parse::<f32>()
    {
        context.set_themes(
            Theme::light().with_font_size(size),
            Theme::dark().with_font_size(size),
        );
    }

    let first_frame_only = std::env::var_os("MONITEX_SHOT_FIRST_FRAME").is_some();
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let output = context.frame(&mut target, &mut app);
        let _ = output.repaint;
        if first_frame_only || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    let snapshot = target.snapshot();
    let mut bytes = Vec::with_capacity((snapshot.width * snapshot.height * 4) as usize);
    for pixel in &snapshot.pixels {
        let alpha = (pixel >> 24) as u8;
        let red = (pixel >> 16) as u8;
        let green = (pixel >> 8) as u8;
        let blue = *pixel as u8;
        bytes.extend_from_slice(&[red, green, blue, alpha]);
    }
    let file = std::fs::File::create(&path)?;
    let mut encoder = png::Encoder::new(file, snapshot.width, snapshot.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&bytes)?;
    println!(
        "captura guardada en {path} ({}x{})",
        snapshot.width, snapshot.height
    );
    Ok(())
}
