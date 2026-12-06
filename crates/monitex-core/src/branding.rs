//! Marca del producto generada en tiempo de compilación desde `branding.toml`.
//!
//! No editar a mano: los valores salen de `crates/monitex-core/build.rs`.
//! Para rebautizar el producto, ver `docs/guides/renombrar.md`.

include!(concat!(env!("OUT_DIR"), "/branding_gen.rs"));
