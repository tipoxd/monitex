# Métricas Prometheus

Monitex puede exponer métricas en formato Prometheus desde un listener
**separado** de la API pública (`/api/v1`). Está **desactivado por defecto**.

## Variables de entorno

| Variable | Por defecto | Descripción |
|---|---|---|
| `MONITEX_METRICS_ENABLED` | `false` | Activa el listener de métricas (`true`/`false`). |
| `MONITEX_METRICS_BIND` | `127.0.0.1:9100` | Dirección de escucha (`IP:puerto`). |
| `MONITEX_METRICS_TOKEN` | — | Token de `Authorization: Bearer`. |
| `MONITEX_METRICS_TOKEN_FILE` | — | Archivo con el token (alternativa al anterior). |
| `MONITEX_METRICS_CACHE_MS` | `15000` | Cada cuántos ms se refresca el snapshot del store. |

`MONITEX_METRICS_TOKEN` y `MONITEX_METRICS_TOKEN_FILE` son excluyentes: define
solo uno (el archivo se recorta de espacios y saltos de línea). El token debe
tener **≥16 caracteres** (recomendado 32+ aleatorios); uno más corto impide
arrancar el listener.

Sin token, el listener solo debe escuchar en **loopback** y además valida el
`Host` (solo `localhost`, `127.0.0.0/8` o `::1`) para evitar DNS rebinding.

```bash
# Configuración típica: loopback, sin token (solo accesible desde la máquina)
MONITEX_METRICS_ENABLED=true \
MONITEX_METRICS_BIND=127.0.0.1:9100 \
  monitex-server --db ./monitex.db run

# Si el bind no es loopback el token es obligatorio; si falta, el servidor
# no arranca con un error claro.
MONITEX_METRICS_ENABLED=true \
MONITEX_METRICS_BIND=0.0.0.0:9100 \
MONITEX_METRICS_TOKEN="$(openssl rand -hex 32)" \
  monitex-server --db ./monitex.db run
```

## Endpoints

| Ruta | Métodos | Auth | Qué hace |
|---|---|---|---|
| `/metrics` | GET, HEAD | Bearer si hay token | Exposition de Prometheus. |
| `/healthz` | GET | no | Liveness: siempre `200 ok`. |
| `/readyz` | GET | no | Readiness: `200` cuando ya hay snapshot; `503` al arrancar. |

`/metrics` responde con `text/plain; version=0.0.4; charset=utf-8`,
`Cache-Control: no-store` y `X-Content-Type-Options: nosniff`. Si el token está
configurado y falta o no coincide, devuelve `401` con `WWW-Authenticate:
Bearer`. La comparación se hace en tiempo constante sobre el SHA-256 de ambos
tokens.

## Prueba local

```bash
curl -s http://127.0.0.1:9100/metrics | head
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:9100/healthz
curl -s -H "Authorization: Bearer $MONITEX_METRICS_TOKEN" \
  http://127.0.0.1:9100/metrics | grep monitex_build_info
```

## Scrape de Prometheus

```yaml
scrape_configs:
  - job_name: monitex
    metrics_path: /metrics
    static_configs:
      - targets: ["127.0.0.1:9100"]
```

Con token:

```yaml
scrape_configs:
  - job_name: monitex
    metrics_path: /metrics
    authorization:
      type: Bearer
      credentials_file: /etc/monitex/metrics.token
    static_configs:
      - targets: ["127.0.0.1:9100"]
```

## Aviso de seguridad

- El listener de métricas **no** usa la sesión/API de usuario: su control es el
  token Bearer y/o el bind loopback.
- **No publiques** este puerto fuera del host (ni en Docker con `-p`) salvo que
  configures token y lo protejas con la red/proxy adecuados.
- En Docker, `127.0.0.1` dentro del contenedor no es accesible desde el host:
  o scrapea desde la red del contenedor, o usa `0.0.0.0` **con token**.
- No expongas `/metrics` a Internet: revela volumen de monitores, incidentes y
  tamaño de la BD.
- Las métricas **nunca** incluyen nombres de monitores, URLs, emails, tokens ni
  IDs; `method` desconocido se agrupa como `other` para evitar cardinalidad
  ilimitada.

## Pruebas de seguridad

```bash
cargo build -p monitex-server
scripts/test-metrics-security.sh
```

Comprueba desactivado por defecto, loopback, token, métodos, cabeceras,
rechazo de `Host` no-loopback, ausencia de PII/cardinalidad y fallo cerrado si
el bind no es loopback y falta token.

## Métricas

| Métrica | Tipo | Etiquetas | Origen |
|---|---|---|---|
| `monitex_build_info` | gauge | `version` | Versión del binario. |
| `monitex_monitors` | gauge | `status` (`total`, `enabled`, `up`, `down`) | Snapshot del store. |
| `monitex_incidents_open` | gauge | — | Incidentes abiertos. |
| `monitex_outbox_pending` | gauge | — | Notificaciones pendientes. |
| `monitex_outbox_oldest_age_seconds` | gauge | — | Antigüedad de la pendiente más antigua. |
| `monitex_db_size_bytes` | gauge | — | Tamaño del archivo SQLite. |
| `monitex_db_wal_bytes` | gauge | — | Tamaño del WAL. |
| `monitex_http_requests_total` | counter | `endpoint`, `method`, `status` | API pública. |
| `monitex_http_request_duration_seconds` | histogram | `endpoint`, `method`, `status` | API pública. |
| `monitex_http_requests_in_flight` | gauge | `endpoint`, `method` | API pública. |
| `monitex_checks_total` | counter | `kind`, `outcome` | Chequeos por tipo y resultado. |
| `monitex_check_duration_seconds` | histogram | `kind` | Duración de chequeos. |
| `monitex_checks_inflight` | gauge | `kind` | Chequeos en curso. |
| `monitex_check_timeouts_total` | counter | `kind` | Timeouts del probe. |
| `monitex_scheduler_tick_delay_seconds` | gauge | — | Retraso del scheduler. |
| `monitex_scheduler_missed_ticks_total` | counter | — | Ticks con >5 s de retraso. |
| `monitex_scheduler_monitors` | gauge | — | Monitores en agenda. |
| `monitex_notifications_total` | counter | `channel`, `outcome` | Envíos por canal. |
| `monitex_notifications_failed_total` | counter | `channel` | Fallos de envío. |
| `monitex_notification_duration_seconds` | histogram | `channel` | Duración de envíos. |
| `process_*` | varios | — | CPU, RSS, fds y threads del proceso. |

`endpoint` es la ruta plantilla (`/api/v1/monitors/{id}`) o `unmatched`; `status`
es el código HTTP exacto. Los histogramas tienen buckets propios: chequeos de
`0.05` a `60` s, HTTP de `0.005` a `10` s y notificaciones de `0.1` a `30` s.
