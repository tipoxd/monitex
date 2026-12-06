# Documentación técnica de Monitex

Aquí vive el **cómo** del proyecto: arquitectura, modelo de datos, guías y
runbooks. Se versiona junto al código y se revisa en cada PR.

El **por qué / para qué / estado** vive en el vault de Obsidian
(`Monitex/`), no aquí. Regla completa en `CONTRIBUTING.md`.

## Índice

| Documento | Para qué sirve |
|---|---|
| [architecture/overview.md](architecture/overview.md) | Piezas del sistema, modos de uso y flujo de datos |
| [architecture/data-model.md](architecture/data-model.md) | Tablas, índices, multi-tenant y retención |
| [architecture/engine.md](architecture/engine.md) | Scheduler, probes y máquina de estados de incidentes |
| [architecture/notifications.md](architecture/notifications.md) | Canales, outbox, secretos y plantillas |
| [architecture/modos-y-planes.md](architecture/modos-y-planes.md) | Self-hosted vs cloud, planes y cuotas |
| [architecture/security.md](architecture/security.md) | Autenticación, aislamiento y secretos |
| [architecture/observability.md](architecture/observability.md) | Métricas Prometheus: diseño, exposición y seguridad |
| [guides/metricas.md](guides/metricas.md) | Activar /metrics, scrape de Prometheus y pruebas |
| [guides/retencion.md](guides/retencion.md) | Purga de chequeos, rollups horarios/diarios y WAL |
| [guides/reportes.md](guides/reportes.md) | Reporte diario nativo: CLI, API y pantalla Reportes |
| [guides/import-export.md](guides/import-export.md) | Exportar/importar proyectos y monitores en JSON universal |
| [guides/observabilidad-grafana.md](guides/observabilidad-grafana.md) | Dashboard Grafana y reglas de alerta listas para importar |
| [adr/](adr/) | Decisiones de arquitectura (inmutables) |
| [guides/getting-started.md](guides/getting-started.md) | Levantar el proyecto desde cero |
| [guides/uso-cli.md](guides/uso-cli.md) | Crear proyectos/monitores y chequear desde la CLI |
| [guides/api.md](guides/api.md) | API `/api/v1`, auth por token y cuotas |
| [guides/ui.md](guides/ui.md) | App de escritorio CPUI: pantallas y uso |
| [guides/empaquetado.md](guides/empaquetado.md) | Tar.gz/.deb, glibc y pendientes (AppImage/Windows/Android) |
| [guides/development.md](guides/development.md) | Flujo de trabajo, estilo y checklist de PR |
| [guides/deployment.md](guides/deployment.md) | VPS, systemd, docker y UI remota |
| [guides/renombrar.md](guides/renombrar.md) | Cambiar nombre y logo del producto |
| [runbooks/telegram.md](runbooks/telegram.md) | Crear bot, obtener chat_id y probar alertas |
| [runbooks/backup-restore.md](runbooks/backup-restore.md) | Copias de seguridad y restauración |
| [runbooks/rotar-secretos.md](runbooks/rotar-secretos.md) | Rotar master key y credenciales |
| [runbooks/load-testing.md](runbooks/load-testing.md) | Prueba de carga aislada y resultados |
| [runbooks/github-branch-protection.md](runbooks/github-branch-protection.md) | Reglas de protección de `main`, errores comunes y aplicación |

## Convenciones

- Español para documentación de producto y decisiones; inglés para nombres de
  código, tipos y mensajes de commit.
- Cada documento empieza con un párrafo que dice **qué problema resuelve**.
- Los diagramas son ASCII (se leen en cualquier editor y en el diff).
- Si un documento describe algo que aún no existe, se marca `(F1)`, `(F2)`…
  con la fase del roadmap a la que pertenece.
