# Changelog

Formato: [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y
[SemVer](https://semver.org/lang/es/).

## [Unreleased]

### Añadido (F2 — alertas reales)

- Canales `telegram` y `email` (SMTP con STARTTLS/implícito/sin TLS), con
  validación de configuración y secretos cifrados con XChaCha20-Poly1305.
- `monitex-notify`: cifrado de secretos (clave maestra en env o `secrets.key`
  0600), adaptadores Telegram (maneja 429 `retry_after`) y SMTP (`lettre`).
- Outbox persistente con backoff (30 s → 30 min, máx. 10 intentos), descarte
  de errores permanentes y worker que envía en segundo plano.
- Recordatorios de caída cada 60 minutos mientras el incidente sigue abierto.
- Renderizado de mensajes de alerta (caída, recuperación, recordatorio,
  prueba) en `monitex-core`.
- CLI: `channels add-telegram/add-email/list/test/link/enable/disable`,
  `outbox drain/list`; `check` y `run` procesan la cola.
- 74 tests en total; e2e verificado con un mock de la Bot API de Telegram.

### Añadido (F1 — motor de chequeos)

- `monitex-core`: dominio completo (IDs tipados, monitores, planes, incidentes,
  uptime, reloj inyectable, puertos `Store`).
- `monitex-store`: adaptador SQLite con migraciones embebidas, modelo
  multi-tenant y planes semilla.
- `monitex-engine`: probes HTTP/TCP, máquina de incidentes, scheduler con
  jitter y concurrencia limitada, modo `check` y `run`.
- `monitex-server`: CLI (`db`, `projects`, `monitors`, `check`, `run`,
  `health`) con validación contra el plan.
- 38 tests (dominio, store, probes y motor) y salida e2e verificada contra
  `https://example.com` y un monitor caído.

### Añadido (F0 — base del proyecto)

- Workspace Cargo (edición 2024, Rust 1.89+) con `monitex-core` y
  `monitex-desktop`.
- Marca centralizada en `branding.toml` y generada en build time
  (`monitex_core::BRANDING`).
- Ventana mínima con CPUI: esbozo del asistente "todo en uno" vs
  "Monitex Cloud".
- Documentación: arquitectura, modelo de datos, motor, notificaciones, planes,
  seguridad, 4 ADRs, guías y runbooks.
- Plantillas de colaboración: CI, PR/issue templates, dependabot,
  CONTRIBUTING, SECURITY, código de conducta.
- Despliegue: unidad systemd, Dockerfile y docker-compose (binario de servidor
  a partir de F3).

### Notas

- Nombre y logo provisionales: ver `docs/guides/renombrar.md`.
