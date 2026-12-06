//! # monitex-core
//!
//! Núcleo del dominio de Monitex: tipos, reglas de negocio y marca.
//!
//! Reglas de este crate (se revisan en PR):
//!
//! - **Sin IO**: nada de `tokio`, `sqlx`, `reqwest`, `cpui`. Es lógica pura y
//!   testeable en milisegundos.
//! - **Reloj y azar inyectados**: los casos de uso reciben un trait [`Clock`]
//!   para que los tests sean deterministas.
//! - **Sin secretos**: este crate no conoce credenciales; viven cifradas en la
//!   capa de almacenamiento.
//!
//! La estructura de crates y el porqué están en `docs/architecture/overview.md`
//! y `docs/adr/0001-workspace-y-hexagonal.md`.

pub mod branding;

pub use branding::BRANDING;

/// Versión semver del producto (la del workspace).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branding_esta_completa() {
        assert!(!BRANDING.product_name.trim().is_empty());
        assert_eq!(BRANDING.product_slug, BRANDING.product_slug.to_lowercase());
        assert!(BRANDING.identifier.contains('.'));
        assert!(BRANDING.version.starts_with('0'));
    }

    #[test]
    fn color_de_acento_es_valido() {
        let (r, g, b) = BRANDING.accent_rgb;
        assert_ne!((r, g, b), (0, 0, 0));
    }
}
