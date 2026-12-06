# Reporte diario de Monitex

El reporte diario resume, por monitor y día natural **UTC**, cuántos chequeos
fueron correctos y cuántos fallaron, el uptime resultante y la latencia p50/p95
de los chequeos OK. Está disponible por CLI (`db report`) y por la API
autenticada (`GET /api/v1/reports/daily`); la pantalla de Reportes de la UI usa
ese mismo endpoint.

## Cómo se calcula

El reporte cubre los últimos `days` días UTC **incluyendo hoy**:

- `today = floor(now / 86 400 000) * 86 400 000` (medianoche UTC de hoy).
- La ventana empieza en `cutoff = today - (days - 1) * 86 400 000`.

La fuente depende del día:

| Día | Fuente | Por qué |
|---|---|---|
| Días anteriores a hoy | `rollups` con `granularity = 'day'` | Es el agregado permanente; sobrevive a la purga de `check_results`. |
| Hoy | `check_results` crudos con `checked_at >= today` | El día aún no está cerrado; se agrega al vuelo. |

Reglas de agregación:

- `checks_up` / `checks_down` cuentan chequeos OK y fallidos del día.
- `uptime_percent = checks_up / (checks_up + checks_down) * 100`. Si el día no
  tiene chequeos, es `None` (la fila no suele existir: los monitores sin datos
  en un día se omiten).
- `latency_p50_ms` / `latency_p95_ms` salen **solo de chequeos OK**, con rango
  más cercano (`ceil(n * p)`), la misma regla que los rollups y las
  estadísticas del monitor. Si no hubo ningún OK, son `None`.
- El día en curso **no** se lee de `rollups`: así no se duplica con los
  rollups parciales que el mantenimiento pueda haber escrito hoy.
- Se filtra siempre por `account_id` a través de `monitors` (multi-tenant): un
  usuario solo ve monitores de su cuenta.
- Orden: `day_start` descendente (hoy primero) y, dentro del día, nombre de
  proyecto y de monitor.

## CLI: `db report`

```bash
# Últimos 30 días (por defecto) de la cuenta self-hosted local
monitex-server --db ./monitex.db db report

# Ventana explícita
monitex-server --db ./monitex.db db report --days 7

# JSON listo para scripts/dashboards (mismo contrato que la API)
monitex-server --db ./monitex.db db report --days 30 --json
```

- `--days` acepta `1..=365` (por defecto `30`). Fuera de rango la CLI termina
  con un error claro; no hace falta recordar límites.
- Usa `store.bootstrap()` para resolver la cuenta self-hosted local.
- La tabla muestra: fecha UTC (`YYYY-MM-DD`), proyecto, monitor, uptime `%`,
  `up`, `down` y latencias p50/p95 en ms (`-` cuando no hay OK).
- Sin datos imprime un mensaje explicando que los días cerrados dependen de los
  rollups y el día en curso de los chequeos crudos.
- Con `--json` se imprime siempre `DailyReportResponse` (aunque `rows` esté
  vacío), para que un consumidor no tenga que distinguir formatos.

Salida típica:

```text
reporte diario · 7 día(s) · cuenta #1 Local
FECHA UTC  PROYECTO             MONITOR                UPTIME     UP   DOWN      P50      P95
2026-12-06 APIs Laravel         api-pagos              99.31%    143      1    118 ms   402 ms
2026-12-06 APIs Laravel         web                    100.00%   144      0     42 ms    81 ms
2026-12-05 APIs Laravel         api-pagos              99.86%    287      4    120 ms   455 ms
```

## Endpoint

```http
GET /api/v1/reports/daily?days=30
Authorization: Bearer <token>
```

- `days` es opcional: por defecto `30` y se recorta a `1..=365` (p. ej.
  `days=0` → `1`, `days=9999` → `365`).
- Sin token: `401 unauthorized`.
- La respuesta refleja **días reales solicitados** tras el recorte:

```json
{
  "days": 30,
  "rows": [
    {
      "monitor_id": 1,
      "monitor_name": "api-pagos",
      "project_name": "APIs Laravel",
      "day_start": 1796515200000,
      "checks_up": 143,
      "checks_down": 1,
      "uptime_percent": 99.30555555555556,
      "latency_p50_ms": 118,
      "latency_p95_ms": 402
    }
  ]
}
```

Desde `monitex-client`:

```rust
let report = client.daily_report(30).await?;
for row in &report.rows {
    println!("{} {} {:?}%", row.project_name, row.monitor_name, row.uptime_percent);
}
```

## Interpretación de columnas

| Columna | Significado |
|---|---|
| `day_start` | Medianoche UTC del día, en milisegundos desde epoch. La UI lo formatea como fecha. |
| `checks_up` | Chequeos OK del día. |
| `checks_down` | Chequeos fallidos del día. |
| `uptime_percent` | Porcentaje de chequeos OK sobre el total; `null` si el total es 0. |
| `latency_p50_ms` | Mediana de la latencia de los chequeos OK (ms); `null` sin OK. |
| `latency_p95_ms` | Percentil 95 de la latencia de los chequeos OK (ms); `null` sin OK. |

El uptime es **por número de chequeos**, no por tiempo ponderado: un monitor
con intervalo de 60 s y otro de 5 min con la misma proporción de fallos muestran
el mismo `uptime_percent`. Es la métrica que ya usan el detalle del monitor y
los rollups.

## Relación con rollups y retención

- `db maintain` (y la tarea periódica del servidor) reconstruye los rollups
  `hour`/`day` **antes** de purgar `check_results`.
- Los días cerrados del reporte salen de los rollups diarios, cuya retención
  es de **365 días**. Los chequeos crudos se conservan según
  `MONITEX_RETENTION_DAYS` (30 por defecto).
- Por eso un día antiguo puede seguir apareciendo aunque su detalle crudo ya
  se haya purgado… siempre que el mantenimiento se haya ejecutado al menos una
  vez mientras esos chequeos existían.
- Hoy siempre se lee en crudo: si la retención purgó parte del día (p. ej. una
  retención muy agresiva), el reporte de hoy solo verá lo que quede.
- Si nunca se ejecutó el mantenimiento, los días anteriores a hoy no tendrán
  rollups y solo aparecerá el día en curso.

Ver también [retención](retencion.md).

## Capturas

![Reporte diario en escritorio](../assets/reportes.png)

![Reporte diario en móvil](../assets/reportes-mobile.png)
