# Observabilidad del backend

Monitex expone métricas Prometheus **opcionales** para estudiar CPU, memoria,
chequeos, outbox y estado de la BD sin añadir un stack obligatorio.

## Diseño

```
monitex-server
├── motor (engine) ── metrics!() ──┐
├── outbox ────────── metrics!() ──┤
├── API pública ── middleware ─────┤── recorder global (metrics)
└── snapshot BD cada 15 s ─────────┘
                                   └── listener interno 127.0.0.1:9100
                                        ├── /metrics (Bearer opcional)
                                        ├── /healthz
                                        └── /readyz
```

- **Activación**: `MONITEX_METRICS_ENABLED=true` (por defecto desactivado).
- **Listener separado** del público: los scrapes no pasan por la autenticación
  de la API ni se cuentan en `monitex_http_*`.
- **Recorder**: `metrics 0.24` + `metrics-exporter-prometheus 0.18` (recorder
  construido a mano; el listener lo sirve axum). `metrics-process` publica
  `process_*` cada pocos segundos.
- **Snapshot**: el store calcula agregados (monitores por estado, incidentes,
  outbox, tamaño de BD/WAL) cada `MONITEX_METRICS_CACHE_MS`; el handler los
  vuelca a gauges antes de renderizar. Evita consultas SQL por scrape.
- **Engine/outbox**: contadores e histogramas con labels acotados (`kind`,
  `outcome`, `channel`).

## Seguridad

- Loopback por defecto; si el bind no es loopback y falta token, el servidor no
  arranca.
- Token ≥16 caracteres (recomendado 32+), comparación en tiempo constante
  (SHA-256 + `subtle`), `401` + `WWW-Authenticate: Bearer`.
- Sin token se valida `Host` loopback (anti-DNS-rebinding).
- Sin CORS, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`;
  `/metrics` solo GET/HEAD.
- Sin PII: no se etiquetan nombres, URLs, emails, IDs ni tokens. El método HTTP
  desconocido se agrupa como `other`.
- Pruebas reproducibles: `scripts/test-metrics-security.sh`.

## Métricas y uso

Catálogo y variables en [`docs/guides/metricas.md`](../guides/metricas.md).
Consultas útiles:

```promql
# uptime estimado a partir de chequeos
sum(rate(monitex_checks_total{outcome="success"}[1h]))
  / sum(rate(monitex_checks_total[1h]))

# presión del outbox
monitex_outbox_pending > 10 or monitex_outbox_oldest_age_seconds > 300

# memoria y CPU del proceso
process_resident_memory_bytes
rate(process_cpu_seconds_total[5m])
```

## Límites y siguientes pasos

- No hay retención/rollup automática de `check_results` todavía; medir
  `monitex_db_size_bytes`/`monitex_db_wal_bytes` y planificar purga + rollups.
- `/readyz` solo comprueba que existe snapshot; no valida el scheduler.
- Falta dashboard Grafana JSON y reglas de alerta empaquetadas.
- OTel (trazas) queda fuera hasta que exista más de un servicio.
