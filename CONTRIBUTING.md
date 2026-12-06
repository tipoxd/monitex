# Cómo contribuir

Gracias por querer aportar. Este proyecto aspira a tener colaboradores, así
que las reglas son explícitas.

## Antes de escribir código

1. Lee [docs/architecture/overview.md](docs/architecture/overview.md) (10 min)
   y la [guía de desarrollo](docs/guides/development.md).
2. Abre un issue describiendo el problema o la feature. Para cambios grandes,
   espera confirmación antes de invertir tiempo.
3. Para decisiones de arquitectura, propón un ADR en el PR (formato en
   `docs/adr/`).

## Flujo

- Ramas: `feat/...`, `fix/...`, `docs/...`, `refactor/...`.
- Commits: [Conventional Commits](https://www.conventionalcommits.org/) en
  inglés (`fix(engine): confirm before opening incident`).
- PR pequeño y enfocado; se revisa con la plantilla.
- La CI (fmt + clippy + tests) debe estar verde.

## Estilo

- `cargo fmt` y `clippy -D warnings` obligatorios.
- Identificadores de código en inglés; comentarios y docs en español.
- Sin `unwrap()` en código de producción.
- Sin secretos en el repo: usa variables de entorno o `secrets.key` local.
- Documentación actualizada en el mismo PR que el cambio.

## Tests

- Comportamiento nuevo → test nuevo.
- Dominio: unitarios rápidos; infraestructura: SQLite temporal y probes
  falsos; nunca tests que dependan de Internet.

## Licencia de las contribuciones

Al enviar un PR aceptas que tu contribución se licencie bajo Apache-2.0, la
misma licencia del proyecto. No se aceptan contribuciones con licencias
incompatibles.

## Código de conducta

Al participar aceptas el [Código de Conducta](CODE_OF_CONDUCT.md).
