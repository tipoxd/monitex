//! Genera `branding_gen.rs` a partir de `branding.toml` (raíz del workspace).
//!
//! Un único archivo de marca evita que el nombre, el logo o el identificador
//! queden desperdigados por el código: ver `docs/guides/renombrar.md`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crates/monitex-core debe estar dentro del workspace");
    let branding_path = workspace_root.join("branding.toml");

    println!("cargo:rerun-if-changed={}", branding_path.display());

    let raw = fs::read_to_string(&branding_path).unwrap_or_else(|error| {
        panic!(
            "no se pudo leer {}: {error}. ¿Estás compilando desde el workspace de Monitex?",
            branding_path.display()
        )
    });

    let doc: toml::Value =
        toml::from_str(&raw).unwrap_or_else(|error| panic!("branding.toml inválido: {error}"));

    let value = |section: &str, key: &str| -> String {
        doc.get(section)
            .and_then(|table| table.get(key))
            .and_then(toml::Value::as_str)
            .unwrap_or_else(|| panic!("branding.toml: falta la clave [{section}].{key}"))
            .to_owned()
    };
    // Literal de Rust (con comillas y escapes) listo para el código generado.
    let quoted = |section: &str, key: &str| format!("{:?}", value(section, key));

    let accent_hex = value("branding", "accent");
    let accent_rgb = parse_hex_color(&accent_hex)
        .unwrap_or_else(|error| panic!("branding.toml: [branding].accent inválido: {error}"));
    let accent_hex_literal = format!("{:?}", accent_hex);
    let accent_rgb_literal = format!("{:?}", accent_rgb);

    let code = format!(
        r#"// @generado por crates/monitex-core/build.rs desde branding.toml — no editar.

/// Marca del producto leída de `branding.toml` en tiempo de compilación.
#[derive(Debug, Clone, Copy)]
pub struct Branding {{
    /// Nombre visible del producto (título de ventana, About, correos).
    pub product_name: &'static str,
    /// Identificador corto en minúsculas (paquetes, URLs, slugs).
    pub product_slug: &'static str,
    /// Frase corta que describe el producto.
    pub tagline: &'static str,
    /// Descripción larga para metadatos de instaladores.
    pub description: &'static str,
    /// Identificador reverse-DNS para macOS/iOS (`dev.monitex.app`).
    pub identifier: &'static str,
    /// Sitio web del proyecto.
    pub website: &'static str,
    /// Repositorio de código.
    pub repository: &'static str,
    /// Autor o mantenedor principal.
    pub author: &'static str,
    /// Contacto del mantenedor.
    pub author_email: &'static str,
    /// Licencia SPDX.
    pub license: &'static str,
    /// Línea de copyright.
    pub copyright: &'static str,
    /// Color de acento tal como se declaró en branding.toml.
    pub accent_hex: &'static str,
    /// Color de acento listo para pintar (r, g, b).
    pub accent_rgb: (u8, u8, u8),
    /// Versión del producto.
    pub version: &'static str,
}}

/// Instancia única de la marca, disponible en toda la aplicación.
pub const BRANDING: Branding = Branding {{
    product_name: {name},
    product_slug: {slug},
    tagline: {tagline},
    description: {description},
    identifier: {identifier},
    website: {website},
    repository: {repository},
    author: {author},
    author_email: {author_email},
    license: {license},
    copyright: {copyright},
    accent_hex: {accent_hex},
    accent_rgb: {accent_rgb},
    version: env!("CARGO_PKG_VERSION"),
}};
"#,
        name = quoted("product", "name"),
        slug = quoted("product", "slug"),
        tagline = quoted("product", "tagline"),
        description = quoted("product", "description"),
        identifier = quoted("product", "identifier"),
        website = quoted("product", "website"),
        repository = quoted("product", "repository"),
        author = quoted("product", "author"),
        author_email = quoted("product", "author_email"),
        license = quoted("product", "license"),
        copyright = quoted("product", "copyright"),
        accent_hex = accent_hex_literal,
        accent_rgb = accent_rgb_literal,
    );

    let out_dir = env::var("OUT_DIR").expect("OUT_DIR");
    let out_path = Path::new(&out_dir).join("branding_gen.rs");
    fs::write(&out_path, code)
        .unwrap_or_else(|error| panic!("no se pudo escribir {}: {error}", out_path.display()));
}

/// Convierte `#RRGGBB` (o `RRGGBB`) a una tupla RGB.
fn parse_hex_color(input: &str) -> Result<(u8, u8, u8), String> {
    let hex = input.strip_prefix('#').unwrap_or(input);
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("se esperaba #RRGGBB, recibido {input:?}"));
    }
    let channel = |range: std::ops::Range<usize>| -> Result<u8, String> {
        u8::from_str_radix(&hex[range], 16).map_err(|error| error.to_string())
    };
    Ok((channel(0..2)?, channel(2..4)?, channel(4..6)?))
}
