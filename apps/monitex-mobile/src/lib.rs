//! Entrada Android de Monitex.
//!
//! CPUI usa una `NativeActivity` (`winit` con `android-native-activity`) y llama
//! a `android_main` desde la librería nativa. En el resto de plataformas este
//! crate compila vacío (se empaqueta como `cdylib`).

#![allow(unsafe_code)] // símbolo exportado para la NativeActivity

#[cfg(target_os = "android")]
mod android {
    use cpui::{AndroidApp, Options, Theme};
    use monitex_ui::MonitexApp;

    /// Punto de entrada de la actividad Android.
    #[allow(improper_ctypes_definitions)] // `AndroidApp` viene de winit/android-activity
    #[unsafe(no_mangle)]
    pub extern "C" fn android_main(app: AndroidApp) {
        // En un teléfono, 14 px lógicos se queda pequeño: subimos tipografía y
        // controles a una escala más cercana a una app nativa (17 px).
        let scale = 16.5;
        let options = Options::new("Monitex").themes(
            Theme::light().with_font_size(scale),
            Theme::dark().with_font_size(scale),
        );
        if let Err(error) = cpui::run(app, options, MonitexApp::new()) {
            eprintln!("monitex: {error}");
        }
    }
}
