# Guía de desarrollo y colaboración

## Flujo de trabajo

1. Abre un issue (bug/feature) o comenta el existente.
2. Rama desde `main`: `feat/monitor-tcp`, `fix/outbox-reintentos`,
   `docs/planes`, `refactor/scheduler`.
3. Commits pequeños en **Conventional Commits**, en inglés:
   `feat(engine): add tcp probe`, `fix(store): dedupe open incidents`.
4. PR contra `main` con la plantilla; la CI debe estar verde.
5. Revisión de al menos otra persona si la hay; si no, autorrevisión del diff
   (`git diff main...`) y del checklist.

## Reglas de código

- `rustfmt` y `clippy -D warnings` son obligatorios.
- Identificadores en inglés; comentarios y documentación en español.
- Cada crate tiene un doc comment de una línea explicando su responsabilidad.
- Errores: `thiserror` en crates de librería; `anyhow` solo en binarios.
- Nada de `unwrap()`/`expect()` en código de producción salvo invariantes
  documentadas (se permite en tests).
- Fechas: `i64` unix millis en el límite de la BD; convertir solo en la UI.
- Dinero/precios: enteros en céntimos, nunca `f64`.
- Secretos: jamás en logs, jamás en `Debug` derivado (implementar a mano).

## Dónde va cada cosa

| Quieres añadir… | Toca |
|---|---|
| Un tipo o regla del dominio | `monitex-core` (+ tests unitarios) |
| Un tipo de chequeo (ICMP, DNS…) | `core::MonitorKind` + probe en `engine` + tests |
| Un canal de notificación | adaptador en `monitex-notify` + plantilla ES/EN + test |
| Un endpoint | `monitex-api` + DTO en `client` + doc |
| Una pantalla | `crates/monitex-ui` (nunca en `apps/*`) |
| Un ajuste de marca | `branding.toml` + `assets/branding/` |
| Una decisión de arquitectura | `docs/adr/NNNN-*.md` (nunca editar un ADR aceptado) |

## Tests

- Dominio y reglas: unitarios en el mismo archivo (`#[cfg(test)]`).
- Infraestructura: integración con SQLite en `tempfile` y probes falsos.
- API: `axum::Router` en memoria (sin abrir puerto).
- Nunca tests que dependan de Internet.
- Reloj y azar siempre inyectados.

## Documentación

- `docs/` = el *cómo* (técnico, versionado, se revisa en PR).
- Obsidian `Monitex/` = el *por qué*, contexto, estado y bitácora.
- Si cambias comportamiento: actualiza el doc afectado en el mismo PR.
- Si tomas una decisión con alternativas reales: añade un ADR.

## Checklist de PR

- [ ] `just ci` en verde (fmt, clippy, tests)
- [ ] Tests nuevos para el comportamiento nuevo
- [ ] `docs/` actualizado si aplica
- [ ] ADR si hay decisión de arquitectura
- [ ] Sin secretos, claves ni `.env` en el diff
- [ ] Cambio explicado para alguien que no conoce el proyecto

## Seguridad

- No se versionan secretos; usa `MONITEX_SECRET_KEY` o `secrets.key` local.
- Vulnerabilidades: ver `SECURITY.md` (reporte privado).
- Antes de exponer una instancia a Internet: revisar
  `docs/architecture/security.md`.
