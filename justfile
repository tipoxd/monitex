# Atajos de desarrollo. Requiere `just` (https://github.com/casey/just);
# si no lo tienes, cada receta muestra el comando cargo equivalente.
set shell := ["bash", "-c"]

default:
    @just --list

# Ver el proyecto: cargo run -p monitex-desktop
desktop:
    cargo run -p monitex-desktop

# Formatear: cargo fmt --all
fmt:
    cargo fmt --all

# Lints estrictos: cargo clippy --workspace --all-targets -- -D warnings
lint:
    cargo clippy --workspace --all-targets -- -D warnings

# Tests: cargo test --workspace
test:
    cargo test --workspace

# Compilación completa: cargo check --workspace --all-targets
check:
    cargo check --workspace --all-targets

# Todo lo que exige la CI
ci: fmt lint test
