# ADR 0005 — Métricas Prometheus opt-in en listener separado

- **Estado**: aceptada (2026-12-06)
- **Contexto**: Monitex es un uptime monitor self-hosted (Rust/axum/SQLite) con
  decenas de monitores por instancia. Necesitamos medir consumo y salud del
  backend sin obligar al operador a montar Prometheus/Grafana ni exponer más
  superficie de la API.

## Decisión

1. Exponer `/metrics` en formato Prometheus **solo si** el operador activa
   `MONITEX_METRICS_ENABLED=true`.
2. Usar un **listener HTTP separado** (`127.0.0.1:9100` por defecto), no la API
   pública `/api/v1`.
3. Si el bind no es loopback, exigir un **token Bearer** (`MONITEX_METRICS_TOKEN`
   o `MONITEX_METRICS_TOKEN_FILE`) y fallar cerrado al arrancar si falta.
4. Sin token, aceptar solo `Host` de loopback (`localhost`, `127.0.0.0/8`,
   `::1`) para mitigar DNS rebinding.
5. Etiquetas de **cardinalidad acotada**: nunca nombres de monitores, URLs,
   emails, IDs ni tokens. Los métodos HTTP desconocidos se agrupan como `other`.
6. Usar `metrics` + `metrics-exporter-prometheus` + `metrics-process`; no
   empaquetar Prometheus/Grafana ni introducir OpenTelemetry por ahora.

## Consecuencias

- **Buenas**: un solo binario, sin dependencias obligatorias, el operador decide
  si scrapea; el endpoint queda aislado de la API y de su middleware de auth.
- **Malas**: hay que mantener un catálogo de métricas y una segunda superficie
  que proteger; un scrape muy frecuente consume CPU de render.
- **Alternativas descartadas**: montar `/metrics` en la API pública (riesgo de
  exposición y ruido en métricas HTTP), Netdata embebido (RAM y auth por
  defecto), OTel completo (sobreingeniería para un servicio).
- **Pendiente**: retención/rollups de `check_results`, dashboards Grafana y
  reglas de alerta; reevaluar OTel si aparece un segundo servicio.
