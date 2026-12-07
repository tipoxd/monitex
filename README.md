# Monitex

[![CI](https://github.com/tipoxd/monitex/actions/workflows/ci.yml/badge.svg)](https://github.com/tipoxd/monitex/actions/workflows/ci.yml)
[![Release](https://github.com/tipoxd/monitex/actions/workflows/release.yml/badge.svg)](https://github.com/tipoxd/monitex/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**Tu panel de uptime: self-hosted o en la nube.** Vigila APIs (Laravel,
Node…), páginas web y proyectos, y avisa por Telegram o email cuando algo se
cae.

> **Estado: F5 (servidor desplegado en pruebas + paquetes Linux).** El nombre y el logo son provisionales y
> se cambian en `branding.toml` + `assets/branding/` (ver
> [docs/guides/renombrar.md](docs/guides/renombrar.md)).

| Escritorio | Móvil |
|---|---|
| ![Dashboard de Monitex](docs/assets/f4-dashboard.png) | ![Dashboard de Monitex en móvil](docs/assets/mobile-dashboard.png) |

## Qué hace (y qué hará)

| Fase | Alcance |
|---|---|
| **F0** ✅ | Estructura, marca, documentación, ventana mínima con CPUI |
| **F1** ✅ | Dominio, SQLite, motor de chequeos HTTP/TCP y CLI del servidor |
| **F2** ✅ | Alertas Telegram + SMTP, secretos cifrados y outbox con reintentos |
| **F3** ✅ | API HTTP `/api/v1`, login por token, cuotas por plan |
| **F4** ✅ | UI de escritorio CPUI: login, dashboard, detalle, canales y formularios |
| **F5** ✅ | Servidor en systemd (pruebas LAN) + tar.gz y .deb del servidor; UI empaquetada pendiente de CI Ubuntu |
| **F2** | Alertas Telegram + SMTP con outbox y reintentos |
| **F3** | API `/api/v1`, autenticación, cuentas y planes |
| **F4** | UI de escritorio completa (Linux primero) |
| **F5** | Empaquetado (.deb/AppImage/NSIS/MSI/dmg), systemd y docker |
| **F6** | Android |
| **F7** | iOS |
| **F8** | Status page pública, métricas, webhooks, facturación |

## Dos modos, la misma app

Al entrar, la app te pregunta cómo usarla:

- **Todo en uno**: el servidor y la base de datos corren en tu equipo o VPS.
  Sin cuentas ni cuotas.
- **Monitex Cloud**: te conectas a la instancia gestionada. El plan gratuito
  incluye 1 proyecto y 5 endpoints; hay planes superiores
  ([detalle](docs/architecture/modos-y-planes.md)).

En ambos casos la app es nativa, ligera y la misma en Linux, Windows, macOS
(y Android/iOS cuando CPUI lo permita).

## Stack

- **Rust** (edición 2024) + **CPUI** para la UI nativa (render en CPU, ~2 MB
  de binario, ~27 MB de RAM).
- **Tokio** para el motor de chequeos, **axum** para la API.
- **SQLite** (WAL) con `sqlx` y migraciones embebidas — Postgres llegará como
  adaptador, no como reescritura (ver [ADR 0003](docs/adr/0003-sqlite-primero.md)).
- **Telegram** (Bot API) y **SMTP** (`lettre`) como canales de alerta.

## Empezar a desarrollar

```bash
# Requisitos: Rust 1.89+ (rustup)
git clone <repo> monitex && cd monitex
cargo run -p monitex-desktop
```

```bash
# Servidor: proyectos, monitores y chequeos reales (F1)
cargo run -p monitex-server -- --db ./monitex.db projects add --name "APIs Laravel"
cargo run -p monitex-server -- --db ./monitex.db monitors add \
  --project apis-laravel --name web --url https://example.com
cargo run -p monitex-server -- --db ./monitex.db check
```

Las alertas se configuran por canal (Telegram o SMTP) y se asocian a monitores:

```bash
cargo run -p monitex-server -- --db ./monitex.db channels add-telegram \
  --name "Telegram alertas" --chat-id "-1001234567890" --token "123456:ABC..."
cargo run -p monitex-server -- --db ./monitex.db channels link 1 1
cargo run -p monitex-server -- --db ./monitex.db channels test 1
```

Servidor de pruebas: `http://192.168.100.31:8787` (LAN, systemd de usuario).
Paquetes: `dist/monitex-linux-0.1.0-x86_64.tar.gz` y
`dist/monitex-server_0.1.0_amd64.deb`. Detalle:
[empaquetado](docs/guides/empaquetado.md).

Actualizaciones: la app avisa y se actualiza desde GitHub Releases
(ver [actualizaciones](docs/guides/actualizaciones.md)). Guías:
[empezar](docs/guides/getting-started.md) ·
[CLI del servidor](docs/guides/uso-cli.md) · [API HTTP](docs/guides/api.md) ·
[App de escritorio](docs/guides/ui.md).

### App de escritorio

```bash
cargo run -p monitex-server -- --db ./monitex.db run   # API + motor
cargo run -p monitex-desktop                            # app CPUI
```

La app guarda el token en `~/.config/monitex/session.json` (0600). Capturas y
detalle de pantallas: [guía de UI](docs/guides/ui.md).

### API en 2 comandos

```bash
cargo run -p monitex-server -- --db ./monitex.db users add --email yo@ejemplo.com --password "una-clave-larga"
cargo run -p monitex-server -- --db ./monitex.db --bind 127.0.0.1:8787 run
# login: POST http://127.0.0.1:8787/api/v1/auth/login
```

## Distribución

```bash
scripts/package-linux.sh          # tar.gz (y .deb en Debian/Ubuntu con --deb)
scripts/package-appimage.sh       # AppImage del escritorio
scripts/package-android.sh        # APK (arm64) para Android, experimental
```

En CI, `.github/workflows/release.yml` genera y publica al empujar un tag `v*`:
`.deb` (servidor y escritorio), `tar.gz`, `AppImage` y ZIP/instalador de
Windows. Ver [empaquetado](docs/guides/empaquetado.md).

## Estructura

```
crates/monitex-core       dominio puro + marca generada desde branding.toml
apps/monitex-desktop      app de escritorio (CPUI)
docs/                     arquitectura, ADRs, guías, runbooks
deploy/                   systemd, docker-compose, Dockerfile
assets/branding/          logo y (F5) iconos de instalador
branding.toml             ← nombre, tagline, colores, identificador
```

Regla de oro: `docs/` es el *cómo* (técnico); el vault de Obsidian `Monitex/`
es el *por qué* y el estado del proyecto.

## Decisiones

- [ADR 0001 — Workspace y hexagonal](docs/adr/0001-workspace-y-hexagonal.md)
- [ADR 0002 — CPUI como UI](docs/adr/0002-cpui-como-ui.md)
- [ADR 0003 — SQLite primero](docs/adr/0003-sqlite-primero.md)
- [ADR 0004 — Servidor + clientes, self-hosted y cloud](docs/adr/0004-modos-self-hosted-y-cloud.md)

## Licencia

[Apache-2.0](LICENSE). El código de CPUI también es Apache-2.0.
