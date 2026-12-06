# Observabilidad de Monitex (Prometheus + Grafana)

Assets listos para importar que permiten ver y alertar sobre una instancia de
Monitex **sin tocar código Rust**. Las métricas son las que expone
`monitex-server` desde la versión 0.1.14 en `/metrics` (opt-in, listener
separado en loopback y token opcional).

## Contenido

| Archivo | Para qué sirve |
|---|---|
| [`grafana-dashboard.json`](grafana-dashboard.json) | Dashboard importable en Grafana (uid `monitex-overview`, datasource `DS_PROMETHEUS`). |
| [`alerts.yml`](alerts.yml) | Reglas de alerta de Prometheus (grupo `monitex`, 8 alertas). |
| `README.md` | Este documento: activación, scrape, importación y seguridad. |

Guía rápida: [`docs/guides/observabilidad-grafana.md`](../../docs/guides/observabilidad-grafana.md).
Catálogo completo de métricas y variables:
[`docs/guides/metricas.md`](../../docs/guides/metricas.md).

## 1. Activar `/metrics` en Monitex

El endpoint está **desactivado por defecto** y no comparte puerto con la API
pública. Variables relevantes (detalle completo en la guía de métricas):

| Variable | Por defecto | Descripción |
|---|---|---|
| `MONITEX_METRICS_ENABLED` | `false` | Activa el listener de métricas. |
| `MONITEX_METRICS_BIND` | `127.0.0.1:9100` | Dirección de escucha. |
| `MONITEX_METRICS_TOKEN_FILE` | — | Archivo con el token Bearer (alternativa a `MONITEX_METRICS_TOKEN`). |
| `MONITEX_METRICS_CACHE_MS` | `15000` | Refresco del snapshot del store. |

Ejemplo con systemd (servicio `monitex`, usuario `monitex`):

```bash
# Token: >= 16 caracteres; recomendado 32+ aleatorios.
sudo install -d -m 0750 -o root -g monitex /etc/monitex
openssl rand -hex 32 | sudo tee /etc/monitex/metrics.token > /dev/null
sudo chown root:monitex /etc/monitex/metrics.token
sudo chmod 0640 /etc/monitex/metrics.token

# Añade estas líneas a /etc/monitex/monitex.env
MONITEX_METRICS_ENABLED=true
MONITEX_METRICS_BIND=127.0.0.1:9100
MONITEX_METRICS_TOKEN_FILE=/etc/monitex/metrics.token
# MONITEX_METRICS_CACHE_MS=15000

sudo systemctl restart monitex
```

Sin token (solo válido si el bind es loopback, que además valida el `Host`):

```bash
MONITEX_METRICS_ENABLED=true
MONITEX_METRICS_BIND=127.0.0.1:9100
```

Si el bind **no** es loopback, el token es obligatorio y el servidor falla
cerrado al arrancar si falta. Esa configuración solo tiene sentido en Docker o
en una red privada de confianza; no la uses para publicar `/metrics`.

Verificación local:

```bash
curl -fsS http://127.0.0.1:9100/healthz
curl -fsS http://127.0.0.1:9100/readyz
curl -fsS -H "Authorization: Bearer $(cat /etc/monitex/metrics.token)" \
  http://127.0.0.1:9100/metrics | grep -E 'monitex_(build_info|monitors)'
```

Si usas systemd de usuario, el archivo de entorno es
`~/.config/monitex/monitex.env` y el token puede vivir en
`~/.config/monitex/metrics.token` (0600).

### Docker

`127.0.0.1` dentro del contenedor **no** es el `127.0.0.1` del host. Opciones:

- Poner Prometheus en la misma red de Docker y scrapear
  `monitex:9100` (con `MONITEX_METRICS_BIND=0.0.0.0:9100` y token).
- O scrapear desde el host usando la IP del contenedor, también con token.

Nunca publiques `-p 9100:9100` sin token ni controles de red.

## 2. Scrape de Prometheus

Añade un job con nombre **`monitex`** (las alertas de disponibilidad usan
`up{job="monitex"}`) a `prometheus.yml`:

```yaml
global:
  scrape_interval: 15s
  evaluation_interval: 30s

scrape_configs:
  - job_name: monitex
    metrics_path: /metrics
    scrape_interval: 15s
    scrape_timeout: 10s
    static_configs:
      - targets: ["127.0.0.1:9100"]
    authorization:
      type: Bearer
      credentials_file: /etc/monitex/metrics.token
```

Si el listener no usa token, elimina el bloque `authorization`. El usuario de
Prometheus necesita permiso de lectura sobre el archivo del token.

Valida y recarga:

```bash
promtool check config /etc/prometheus/prometheus.yml
sudo systemctl reload prometheus   # o: curl -X POST http://127.0.0.1:9090/-/reload
```

Comprueba en **Status → Targets** que el job está `UP` y consulta
`up{job="monitex"}`. El scrape por defecto de 15 s encaja con
`MONITEX_METRICS_CACHE_MS=15000`; bajar el intervalo no aporta más resolución
al snapshot y gasta CPU.

## 3. Importar el dashboard

1. Grafana → **Dashboards → New → Import**.
2. Sube `deploy/observability/grafana-dashboard.json` (o pega su contenido).
3. En el desplegable de la variable `DS_PROMETHEUS`, elige tu datasource
   Prometheus.
4. **Import**.

El dashboard usa:

- `uid: monitex-overview` fijo: reimportar reemplaza el anterior.
- Variable de datasource `DS_PROMETHEUS` (tipo `prometheus`); cámbiala en
  **Settings → Variables** si tu datasource tiene otro nombre.
- Rango temporal **últimas 6 h** y refresco **30 s**.
- Filas: Resumen, Chequeos, Notificaciones, Base de datos y API.

Los paneles usan `$__rate_interval`, que Grafana calcula a partir del rango y
del intervalo de scrape; no lo sustituyas por una ventana fija salvo que sepas
lo que haces.

### Aprovisionamiento (opcional)

Copia el JSON a la ruta de dashboards de Grafana y declara un provider:

```yaml
# /etc/grafana/provisioning/dashboards/monitex.yml
apiVersion: 1
providers:
  - name: monitex
    orgId: 1
    folder: Monitex
    type: file
    disableDeletion: false
    updateIntervalSeconds: 30
    options:
      path: /var/lib/grafana/dashboards
```

La variable `DS_PROMETHEUS` se resuelve igualmente al abrir el dashboard; la
provisión no incluye datasources. Para fijar el datasource exacto, define la
variable con el nombre de tu datasource o ajusta el JSON.

## 4. Cargar las alertas

Añade el archivo a `rule_files` en `prometheus.yml`:

```yaml
rule_files:
  - /etc/prometheus/monitex-alerts.yml
```

Copia `alerts.yml` a esa ruta, valida y recarga:

```bash
promtool check rules /etc/prometheus/monitex-alerts.yml
curl -X POST http://127.0.0.1:9090/-/reload
```

Revisa **Status → Rules** (las 8 reglas del grupo `monitex`) y la página
**Alerts**. Las reglas no traen configuración de Alertmanager: enruta por las
etiquetas `severity` (`critical`/`warning`) y `component`.

| Alerta | Condición | `for` | Severidad |
|---|---|---|---|
| `MonitexMetricsDown` | `up{job="monitex"} == 0` | 5m | critical |
| `MonitexChecksFailing` | ratio de outcomes ≠ success > 0.5 con chequeos | 10m | critical |
| `MonitexNoSuccessfulChecks` | tasa de success == 0, con monitores habilitados y en agenda | 15m | critical |
| `MonitexOutboxBacklog` | pending > 10 **o** oldest age > 300 s | 10m | warning |
| `MonitexSchedulerDelay` | tick delay > 5 s | 5m | warning |
| `MonitexDatabaseGrowth` | `deriv(db_size[1h]) * 3600` > 100 MiB/h | 30m | warning |
| `MonitexHighMemory` | `process_resident_memory_bytes` > 512 MiB | 10m | warning |
| `MonitexNotificationsFailing` | ratio fallidos/total > 0.2 | 10m | warning |

Los umbrales están comentados en `alerts.yml` para ajustarlos sin cambiar la
estructura. Si tu job de scrape no se llama `monitex`, edita
`MonitexMetricsDown` o renombra el job.

## 5. Seguridad

- **No expongas `/metrics` a Internet.** Revela volumen de monitores,
  incidentes, outbox y tamaño de la BD, aunque no contenga datos personales.
- Preferencia por **loopback** (`127.0.0.1:9100`) y scrape local. Si necesitas
  red, usa token Bearer y una red/proxy privados.
- Token ≥ 16 caracteres (recomendado 32+ aleatorios), en archivo con permisos
  restrictivos (`0640 root:monitex` o `0600` del usuario del servicio). Nunca lo
  versiones ni lo pongas en `prometheus.yml`: usa `credentials_file`.
- Las métricas no incluyen nombres de monitores, URLs, emails, IDs ni tokens;
  `method` desconocido se agrupa como `other`. No añadas labels con datos
  personales en Prometheus (por ejemplo, reescribiendo `instance` con emails).
- Revisa quién puede leer el token: Prometheus debe poder hacerlo, el resto no.
- Si usas Docker, no publiques el puerto de métricas en el host sin token.

## 6. Limitaciones y supuestos

- **Una instancia por dashboard**: los gauges de inventario y outbox se agregan
  con `sum()`/`max()`. Con varias instancias Monitex en el mismo Prometheus,
  los rates se suman correctamente pero los gauges pueden duplicarse si cada
  instancia tiene su propia BD. Usa un datasource/Prometheus por instancia si
  corres varias.
- **Labels asumidos** (contrato de la 0.1.14): `status` =
  `total|enabled|up|down`, `kind` = `http|tcp`, `outcome` =
  `success|timeout|connect|dns|tls|invalid_target|unsupported|failure`,
  `channel` = `telegram|email|webhook`, `endpoint` = ruta plantilla o
  `unmatched`, `method` = método HTTP en mayúsculas o `other`. Valores nuevos
  se siguen graficando con `sum by`, pero leyendas y descripciones pueden
  quedar desactualizadas.
- **`histogram_quantile`** es una estimación por buckets: con poco tráfico el
  p95 puede ser ruidoso o no existir; contrasta con tasas y timeouts.
- **`deriv(...[1h]) * 3600`** necesita al menos dos muestras en una hora. Tras
  arrancar una instancia nueva, el panel y la alerta de crecimiento pueden
  tardar en tener datos.
- **Retención**: el dashboard mira 6 h; Prometheus debe retener al menos ese
  periodo.
- **No se empaquetan** Prometheus, Grafana ni Alertmanager: son assets para
  copiar/importar. El archivo `alerts.yml` no incluye rutas de Alertmanager.
- **Validación**: el JSON y el YAML se validaron estructuralmente, pero estos
  assets no se probaron contra una instancia real de Grafana/Prometheus en este
  cambio. Valida con `promtool check rules` y revisa los paneles al importarlos.
- **Coste**: `endpoint` es una ruta plantilla acotada, pero un catálogo de API
  grande sigue generando series. Vigila la cardinalidad si añades endpoints.

## Enlaces

- Guía breve: [`docs/guides/observabilidad-grafana.md`](../../docs/guides/observabilidad-grafana.md)
- Métricas y seguridad: [`docs/guides/metricas.md`](../../docs/guides/metricas.md)
- Diseño y decisiones: [`docs/architecture/observability.md`](../../docs/architecture/observability.md)
