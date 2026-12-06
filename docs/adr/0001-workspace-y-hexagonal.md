# ADR 0001 — Workspace Cargo con arquitectura hexagonal ligera

- **Estado**: aceptada
- **Fecha**: 2026-12-05
- **Contexto**: F0, proyecto nuevo con posibilidad de colaboradores futuros.

## Contexto

Monitex mezcla tres cosas que cambian a ritmos distintos: reglas de negocio
(cuándo algo está caído), infraestructura (SQLite, HTTP, Telegram, SMTP) y
entrega (CLI, servidor, apps nativas). En un solo crate, cambiar el motor de
base de datos o la UI obliga a tocar todo y los tests se vuelven lentos.

## Decisión

Un **workspace Cargo virtual** con crates pequeños y una regla de
dependencias de una sola dirección:

```
monitex-core      dominio + marca (sin IO, sin async)
monitex-engine    scheduler, probes, incidentes (usa core)
monitex-store     SQLite + migraciones (implementa traits de core)
monitex-notify    Telegram/SMTP/webhook (implementa traits de core)
monitex-api       axum (usa engine + store)
monitex-client    cliente HTTP tipado (usa DTOs de core)
monitex-ui        pantallas CPUI (usa client)
apps/*            binarios y entradas de plataforma
```

Reglas:

1. `core` no depende de nada externo salvo `serde`/`thiserror` (y `toml` en
   build). Nada de `tokio`, `reqwest`, `sqlx` ni `cpui`.
2. Los puertos son traits definidos en `core` (`MonitorRepo`, `Notifier`,
   `Clock`); los adaptadores los implementan.
3. `api` no accede a SQLite directamente: pasa por `engine`/`store`.
4. La UI no conoce la BD: solo habla con `client`.

## Consecuencias

- Tests del dominio en milisegundos, sin red ni BD.
- Cambiar SQLite por Postgres = nuevo adaptador en `store`, sin tocar `core`.
- Si CPUI falla en móvil, se cambia `ui` sin tocar motor ni API.
- Coste: más `Cargo.toml`s y un poco de ceremonia. Se mitiga no creando
  crates hasta que hagan falta (F0 solo tiene `core` y `desktop`).

## Alternativas descartadas

- **Un solo crate**: rápido al principio, insostenible a partir de F3.
- **Microservicios**: sobreingeniería para un producto self-hosted de un
  binario.
- **Hexagonal completa con inversión de dependencias vía `dyn` en todos
  lados**: más ceremonia que valor; aquí los traits son pocos y estables.
