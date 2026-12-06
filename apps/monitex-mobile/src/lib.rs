//! Entrada Android de Monitex.
//!
//! CPUI usa una `NativeActivity` (`winit` con `android-native-activity`) y llama
//! a `android_main` desde la librería nativa. En el resto de plataformas este
//! crate compila vacío (se empaqueta como `cdylib`).

#![allow(unsafe_code)] // símbolo exportado para la NativeActivity

#[cfg(target_os = "android")]
mod android {
    use cpui::{AndroidApp, Options};
    use monitex_ui::MonitexApp;

    /// Punto de entrada de la actividad Android.
    #[allow(improper_ctypes_definitions)] // `AndroidApp` viene de winit/android-activity
    #[unsafe(no_mangle)]
    pub extern "C" fn android_main(app: AndroidApp) {
        let options = Options::new("Monitex");
        if let Err(error) = cpui::run(app, options, MonitexApp::new()) {
            eprintln!("monitex: {error}");
        }
    }
}
