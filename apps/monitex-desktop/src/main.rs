//! Punto de entrada de la aplicación de escritorio (Linux, Windows, macOS).
//!
//! F0: ventana mínima con la marca y el esbozo del asistente de bienvenida
//! (modo "todo en uno" vs "Monitex Cloud"). En F4 esto pasa a
//! `crates/monitex-ui` para compartir pantallas con Android/iOS.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cpui::{App, Options, Ui};
use monitex_core::{BRANDING, VERSION};

/// Modo de uso elegido en el asistente de bienvenida.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    /// El servidor corre en el mismo equipo o en uno propio: sin límites.
    #[default]
    Local,
    /// Se conecta a la instancia gestionada de Monitex (planes y cuotas).
    Cloud,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Mode::Local => "Todo en uno (mi equipo o mi servidor)",
            Mode::Cloud => "Conectarse a Monitex Cloud",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Mode::Local => {
                "El motor de chequeos y la base de datos viven en tu equipo. Sin cuotas ni suscripción."
            }
            Mode::Cloud => {
                "El servidor de Monitex hace los chequeos 24/7. Plan gratuito: 1 proyecto y 5 endpoints."
            }
        }
    }
}

#[derive(Debug, Default)]
struct MonitexApp {
    mode: Mode,
    accepted_terms: bool,
}

impl App for MonitexApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column().p(32).gap(14).children(|ui| {
            ui.heading(BRANDING.product_name);
            ui.text(BRANDING.tagline).muted();
            ui.text(format_args!("v{VERSION} · F0 · base del proyecto"))
                .muted();

            ui.row().p(0).gap(10).children(|ui| {
                if ui.button("Todo en uno").clicked() {
                    self.mode = Mode::Local;
                }
                if ui.button("Monitex Cloud").clicked() {
                    self.mode = Mode::Cloud;
                }
            });

            ui.text(self.mode.label());
            ui.text(self.mode.description()).muted();

            ui.checkbox(
                &mut self.accepted_terms,
                "Entiendo el plan gratuito: 1 proyecto y 5 endpoints",
            );

            if ui
                .button("Continuar")
                .primary()
                .disabled(!self.accepted_terms)
                .clicked()
            {
                // F4: crear cuenta local o iniciar sesión contra la API cloud.
            }
        });
    }
}

fn main() -> Result<(), cpui::Error> {
    cpui::run(
        Options::new(BRANDING.product_name).size(960, 640),
        MonitexApp::default(),
    )
}
