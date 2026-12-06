//! Diagnóstico: lee el portapapeles por CPUI (Ctrl+V usa el mismo camino).

use cpui::{Context, Offscreen, Theme};

struct Probe {
    text: Option<String>,
}

impl cpui::App for Probe {
    fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
        if self.text.is_none() {
            self.text = ui.clipboard_text();
        }
        ui.text("probe");
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut probe = Probe { text: None };
    let mut target = Offscreen::new(20.0, 20.0, 1.0)?;
    let mut context = Context::new(Theme::dark());
    context.frame(&mut target, &mut probe);
    println!("clipboard: {:?}", probe.text);
    Ok(())
}
