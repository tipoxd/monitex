//! Incrusta icono y metadatos en el `.exe` de Windows.
//!
//! En Linux/macOS el build script no hace nada. El icono de la ventana se
//! asigna además en `src/main.rs` con `Options::icon`.

fn main() {
    #[cfg(windows)]
    {
        let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("../../assets/branding/icon.ico");
        resource.set("ProductName", "Monitex");
        resource.set("FileDescription", "Monitex — panel de uptime");
        resource.set("CompanyName", "Monitex");
        resource.set("LegalCopyright", "Copyright (c) 2026 Glicht");
        resource.set("OriginalFilename", "monitex.exe");
        resource.set("FileVersion", &version);
        resource.set("ProductVersion", &version);
        resource
            .compile()
            .expect("no se pudo incrustar el icono en el .exe de Monitex");
    }
}
