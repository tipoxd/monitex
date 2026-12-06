# Empezar a desarrollar

## Requisitos

- **Rust 1.89+** vía [rustup](https://rustup.rs) (`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`).
- **Linux**: runtime X11/Wayland, `fontconfig` y `zenity`/`kdialog` (diálogos
  de archivo, opcional). En Ubuntu/Debian:
  `sudo apt install build-essential pkg-config libx11-6 libx11-xcb1 libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 fontconfig`.
- **Windows**: Visual Studio Build Tools (C++), Rust MSVC.
- **macOS**: Xcode Command Line Tools.
- `just` (opcional, atajos): `cargo install just`.

## Primer arranque

```bash
git clone <repo> monitex && cd monitex
cargo run -p monitex-desktop      # equivalente a: just desktop
```

La primera compilación tarda varios minutos (CPUI trae winit, softbuffer,
accesskit...). Después son segundos.

## Comandos

| Comando | Qué hace |
|---|---|
| `cargo run -p monitex-desktop` | Abre la app de escritorio |
| `cargo test --workspace` | Tests de todo el workspace |
| `cargo clippy --workspace --all-targets -- -D warnings` | Lints (la CI falla con warnings) |
| `cargo fmt --all` | Formato |
| `just ci` | fmt + lint + test |

## Estructura (resumen)

| Ruta | Qué hay |
|---|---|
| `crates/monitex-core` | Dominio puro, marca generada desde `branding.toml` |
| `crates/*` (resto) | Adaptadores y UI — se crean a partir de F1 (ver `Cargo.toml`) |
| `apps/monitex-desktop` | Binario de escritorio con CPUI |
| `docs/` | Arquitectura, ADRs, guías, runbooks |
| `deploy/` | systemd, docker-compose, Dockerfile |
| `assets/branding/` | Logo y (F5) iconos de instalador |

## Ver la documentación

- Arquitectura: `docs/architecture/overview.md`
- Decisiones: `docs/adr/`
- Contexto y roadmap: vault de Obsidian `Monitex/`
