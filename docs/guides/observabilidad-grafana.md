# Observabilidad con Grafana y Prometheus

Esta guía explica cómo pasar de las métricas Prometheus que expone Monitex a un
dashboard y a alertas accionables, sin modificar código Rust. Los assets ya
están escritos en [`deploy/observability/`](../../deploy/observability/):
dashboard, reglas y README operativo.

Requisitos: Monitex **0.1.14+** con `/metrics` activo, un Prometheus que lo
scrapee y un Grafana con datasource Prometheus. Los umbrales son orientativos.

## Assets

| Asset | Qué es |
|---|---|
| [`grafana-dashboard.json`](../../deploy/observability/grafana-dashboard.json) | Dashboard `monitex-overview`: resumen, chequeos, notificaciones, BD y API. |
| [`alerts.yml`](../../deploy/observability/alerts.yml) | 8 reglas de alerta (`MonitexMetricsDown`, `MonitexChecksFailing`, etc.). |
| [`README.md`](../../deploy/observability/README.md) | Activación, scrape, importación, seguridad y limitaciones. |

## Puesta en marcha

1. **Activa `/metrics`** en `monitex-server` y verifica el listener:

   ```bash
   MONITEX_METRICS_ENABLED=true \
   MONITEX_METRICS_BIND=127.0.0.1:9100 \
   MONITEX_METRICS_TOKEN_FILE=/etc/monitex/metrics.token \
     monitex-server run

   curl -fsS http://127.0.0.1:9100/readyz
   curl -fsS -H "Authorization: Bearer $(cat /etc/monitex/metrics.token)" \
     http://127.0.0.1:9100/metrics | head
   ```

   Detalle de variables y token en
   [`metricas.md`](metricas.md) y en el
   [README de observabilidad](../../deploy/observability/README.md).

2. **Añade el job de scrape** (el nombre `monitex` importa para la alerta de
   disponibilidad):

   ```yaml
   scrape_configs:
     - job_name: monitex
       metrics_path: /metrics
       static_configs:
         - targets: ["127.0.0.1:9100"]
   ```

   Con token, añade `authorization` + `credentials_file`. Recarga Prometheus y
   comprueba `up{job="monitex"}` en **Status → Targets**.

3. **Importa el dashboard**: Grafana → **Dashboards → New → Import** → sube el
   JSON → elige el datasource en la variable `DS_PROMETHEUS` → **Import**. El
   `uid` es fijo (`monitex-overview`) y el rango por defecto es 6 h con refresco
   cada 30 s.

4. **Carga las alertas**: copia `alerts.yml` a la máquina de Prometheus,
   referéncialo en `rule_files` y valida:

   ```bash
   promtool check rules /etc/prometheus/monitex-alerts.yml
   curl -X POST http://127.0.0.1:9090/-/reload
   ```

   Revisa **Status → Rules**. El enrutado en Alertmanager se hace por
   `severity` (`critical`/`warning`) y `component`.

## Paneles

| Fila | Paneles | Para qué mirarlos |
|---|---|---|
| **Resumen** | Monitores up/down/total, incidentes abiertos, checks/s, outbox pendiente, RSS y CPU | Estado general y capacidad del proceso. Up en verde, down en rojo; el outbox amarillo a 10 y rojo a 50. |
| **Chequeos** | Tasa por outcome, duración p95 por `kind`, timeouts por `kind`, retraso del scheduler | Si caen los success o suben timeouts/connect, el problema suele ser red, DNS/TLS o targets. El scheduler > 5 s apunta a saturación o BD lenta. |
| **Notificaciones** | Envíos por `channel`/`outcome`, fallos por canal, latencia p95 | Un repunte de fallos por canal suele ser credenciales o conectividad con Telegram/SMTP/webhook. |
| **Base de datos** | Tamaño BD/WAL, crecimiento (`deriv[1h] × 3600`), antigüedad del outbox | Crecimiento positivo sostenido = falta retención/purga; WAL grande = checkpoints retrasados. |
| **API** | Requests/s por endpoint y estado, latencia p95 por endpoint, peticiones en vuelo | Endpoints lentos o `5xx`; in-flight que no baja puede indicar bloqueo. |

Consultas clave que usan los paneles:

```promql
# checks por segundo y outcome
sum by (outcome) (rate(monitex_checks_total[$__rate_interval]))

# p95 de duración de chequeos por kind
histogram_quantile(0.95,
  sum by (le, kind) (rate(monitex_check_duration_seconds_bucket[$__rate_interval])))

# presión del outbox
monitex_outbox_pending > 10 or monitex_outbox_oldest_age_seconds > 300

# crecimiento de la BD en bytes/hora
deriv(monitex_db_size_bytes[1h]) * 3600
```

Los paneles no muestran nombres de monitores ni URLs: las labels son acotadas
(`status`, `kind`, `outcome`, `channel`, `endpoint`, `method`).

## Alertas

| Alerta | Qué significa | Primer paso |
|---|---|---|
| `MonitexMetricsDown` | Prometheus no scrapea `job="monitex"` desde 5 min. | Proceso vivo, `MONITEX_METRICS_ENABLED`, bind y token. |
| `MonitexChecksFailing` | > 50 % de chequeos no-success durante 10 min. | Conectividad, DNS/TLS, timeouts y targets. |
| `MonitexNoSuccessfulChecks` | Cero éxito durante 15 min con monitores habilitados en agenda. | Scheduler, BD y red; mira `monitex_checks_total` y delay. |
| `MonitexOutboxBacklog` | > 10 pendientes o la más antigua > 300 s durante 10 min. | Canales, credenciales y worker del outbox. |
| `MonitexSchedulerDelay` | Tick del scheduler > 5 s durante 5 min. | Carga del host, chequeos lentos, contención SQLite. |
| `MonitexDatabaseGrowth` | Crecimiento > 100 MiB/h durante 30 min (umbral orientativo). | Retención de `check_results`, purgas, rollups y WAL. |
| `MonitexHighMemory` | RSS > 512 MiB durante 10 min (umbral orientativo). | Nº de monitores, retención y posible fuga. |
| `MonitexNotificationsFailing` | > 20 % de envíos fallidos durante 10 min. | Credenciales/conectividad del canal y errores en logs. |

## Umbrales y personalización

- **Dashboard**: los umbrales visuales están en `fieldConfig.thresholds` de cada
  panel (p. ej. outbox 10/50, scheduler 1/5 s, oldest age 300/900 s).
- **Alertas**: los umbrales están en `expr` y los `for` en cada regla; el
  archivo incluye comentarios para el crecimiento de BD y la memoria.
- Ajusta según tu tamaño de instancia y tolerancia. No hay un umbral universal:
  10 notificaciones pendientes en un despliegue pequeño es distinto que en uno
  con cientos de monitores.
- Si renombras el job de scrape, actualiza `MonitexMetricsDown`
  (`up{job="monitex"}`). El resto de reglas no filtran por job.
- Si añades una label nueva en el futuro (por ejemplo, otro `kind`), los
  paneles con `sum by` la grafican igual; revisa leyendas y descripciones.

## Seguridad

- `/metrics` es opt-in y vive en un listener separado de la API.
- Preferencia por loopback; si el bind no es loopback, el token Bearer es
  obligatorio y el servidor falla cerrado si falta.
- No publiques el puerto de métricas a Internet: revela volumen de monitores,
  incidentes, outbox y tamaño de BD (sin PII, pero es información operativa).
- Guarda el token en archivo `0640`/`0600` y referéncialo con
  `credentials_file`; no lo escribas en `prometheus.yml` ni en Git.
- No añadas labels con datos personales al scrape.

## Limitaciones

- El dashboard está pensado para **una instancia** de Monitex por datasource.
  Con varias instancias, los gauges agregados pueden duplicarse.
- `histogram_quantile` es una estimación por buckets; con poco tráfico el p95
  puede ser ruidoso.
- `deriv(...[1h])` necesita al menos dos muestras en una hora: tras arrancar la
  instancia puede tardar en tener datos.
- Los assets se validaron estructuralmente; no se probaron contra una instancia
  real de Grafana/Prometheus en este cambio. Valida las reglas con
  `promtool check rules` antes de producción.
- No se incluye configuración de Alertmanager ni retención de Prometheus.

## Ver también

- [README de observabilidad](../../deploy/observability/README.md)
- [Métricas Prometheus](metricas.md)
- [Diseño de observabilidad](../architecture/observability.md)
- [ADR 0005 — Métricas opt-in](../adr/0005-observabilidad-prometheus.md)
