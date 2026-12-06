# Changelog

Formato: [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y
[SemVer](https://semver.org/lang/es/).

## [Unreleased]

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
