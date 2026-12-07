//! Incrusta icono y metadatos en el `.exe` del servidor de Windows.
//!
//! En Linux/macOS el build script no hace nada (el servidor es headless).

fn main() {
    #[cfg(windows)]
    {
        let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("../../assets/branding/icon.ico");
        resource.set("ProductName", "Monitex Server");
        resource.set("FileDescription", "Monitex Server — motor y API de uptime");
        resource.set("CompanyName", "Monitex");
        resource.set("LegalCopyright", "Copyright (c) 2026 Glicht");
        resource.set("OriginalFilename", "monitex-server.exe");
        resource.set("FileVersion", &version);
        resource.set("ProductVersion", &version);
        resource
            .compile()
            .expect("no se pudo incrustar el icono en el .exe del servidor");
    }
}
