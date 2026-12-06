# Retención de `check_results` y rollups

Monitex guarda un chequeo por monitor e intervalo en `check_results`. Sin
mantenimiento esa tabla crece sin límite (30 monitores cada 60 s son ~43 200
filas/día). El servidor ejecuta una tarea de mantenimiento en segundo plano que:

1. **Agrega** los chequeos en `rollups` horarios y diarios.
2. **Purga** los chequeos crudos más viejos que la retención configurada.
3. **Purga** los rollups que ya superaron su propia retención.
4. Hace `PRAGMA wal_checkpoint(TRUNCATE)` para devolver el espacio del WAL.

Construir los rollups **antes** de purgar es deliberado: el detalle de los
chequeos que se van a borrar queda agregado antes de desaparecer.

## Variables de entorno

| Variable | Por defecto | Mínimo | Descripción |
|---|---|---|---|
| `MONITEX_RETENTION_DAYS` | `30` | `1` | Días de `check_results` que se conservan. |
| `MONITEX_MAINTENANCE_INTERVAL_SECS` | `3600` | `60` | Segundos entre pasadas de mantenimiento. |

El parseo es **estricto**: si una variable tiene un valor no numérico o por
debajo del mínimo, `monitex-server run` **no arranca** y muestra un error claro
en lugar de caer en silencio al valor por defecto. Por ejemplo:

```text
configuración de mantenimiento: MONITEX_RETENTION_DAYS inválido: «treinta»
(usa un entero en días ≥ 1, p. ej. 30)
```

```bash
# Retención de 14 días y una pasada por hora (valores por defecto)
monitex-server --db /var/lib/monitex/monitex.db run

# Retención de 90 días, pasadas cada 6 horas
MONITEX_RETENTION_DAYS=90 \
MONITEX_MAINTENANCE_INTERVAL_SECS=21600 \
  monitex-server --db /var/lib/monitex/monitex.db run
```

La primera pasada se ejecuta **al arrancar** (tras el bootstrap) y luego una
cada intervalo. El reporte se registra con `tracing::info!`; si una pasada
falla se registra un `tracing::warn!` y el servidor sigue funcionando (se
reintenta en el siguiente intervalo).

## CLI: una pasada suelta

```bash
# Aplica una pasada (rollups + purga) con la retención indicada
monitex-server --db ./monitex.db db maintain

# Retención explícita y simulación sin tocar la BD
monitex-server --db ./monitex.db db maintain --retention-days 14 --dry-run

# `--db` también se puede dar por entorno
MONITEX_DB=/var/lib/monitex/monitex.db \
  monitex-server db maintain --retention-days 30
```

`db maintain` respeta `--db` / `MONITEX_DB` y `MONITEX_RETENTION_DAYS` (el flag
`--retention-days` tiene prioridad). Salida típica:

```text
mantenimiento · retención 30 día(s)
check_results: 1234 fila(s) borradas · quedan 45678
rollups: 96 fila(s) escritas/actualizadas
base de datos: 12.3 MiB · WAL: 0 B
```

Con `--dry-run` no se escribe ni se borra nada; el reporte indica lo que se
haría y `quedan` es el conteo actual de la tabla:

```text
mantenimiento (dry-run, sin cambios) · retención 30 día(s)
check_results: 1234 fila(s) a borrar · quedan 46912
rollups: 96 fila(s) a escribir
base de datos: 12.3 MiB · WAL: 0 B
```

El dry-run **lee y agrega** los chequeos para poder informar los rollups que
escribiría, pero no modifica la base de datos (ni siquiera hace checkpoint).

## Qué se guarda en `rollups`

La tabla ya existía en el esquema inicial y hasta ahora estaba sin usar:

| Columna | Contenido |
|---|---|
| `monitor_id` | Monitor al que pertenece el bucket. |
| `bucket_start` | Inicio del bucket en milisegundos UNIX **UTC**. |
| `granularity` | `hour` o `day`. |
| `checks_up` | Chequeos OK del bucket. |
| `checks_down` | Chequeos fallidos del bucket. |
| `latency_p50` | p50 de la latencia de los chequeos **OK** (`NULL` si no hubo). |
| `latency_p95` | p95 de la latencia de los chequeos **OK** (`NULL` si no hubo). |

Detalles:

- Bucket `hour`: inicio de la hora UTC (p. ej. `10:00:00.000Z`).
- Bucket `day`: medianoche UTC (p. ej. `00:00:00.000Z`).
- p50/p95 se calculan en Rust con rango más cercano (misma regla que las
  estadísticas de la UI); SQLite no tiene `percentile`.
- Solo cuentan las latencias de chequeos OK: un bucket sin ningún OK deja
  `latency_p50`/`latency_p95` en `NULL`, pero conserva `checks_up`/`checks_down`.
- La clave primaria `(monitor_id, bucket_start, granularity)` evita duplicados:
  cada pasada hace `INSERT ... ON CONFLICT DO UPDATE` y es **idempotente**.
- Si un bucket ya no está completo en crudo porque una pasada anterior purgó
  parte de sus chequeos, **no se pisa** el rollup completo con conteos
  parciales (`ON CONFLICT DO NOTHING`).

### Ventanas de cálculo y retención de rollups

| Granularidad | Se calcula desde | Se conserva |
|---|---|---|
| `hour` | Últimos **7 días** de `check_results` | **30 días** |
| `day` | Últimos **365 días** de `check_results` | **365 días** |

Los chequeos de entre 7 y 30 días solo quedan agregados por día (el detalle
horario es para las gráficas recientes). Los rollups horarios se acumulan día a
día; por eso se conservan 30 días aunque cada pasada solo recalcule 7.

> **Limitación:** si configuras `MONITEX_RETENTION_DAYS` > 365, los chequeos
> crudos de más de 365 días se purgan sin generar rollup diario (la ventana
> diaria es de 365 días y la retención de rollups diarios también). Para
> conservar histórico más allá de un año, exporta los rollups antes del primer
> purge de esa edad.

## Retención de `check_results`

En cada pasada se borran los chequeos con
`checked_at < now - MONITEX_RETENTION_DAYS × 86 400 000 ms`. El orden es:

1. Construir/actualizar rollups con los chequeos que aún existen.
2. Borrar los chequeos por debajo del corte.
3. Borrar rollups horarios de más de 30 días y diarios de más de 365 días.
4. Checkpoint del WAL.

Ejemplo con retención de 30 días: en la primera pasada los chequeos de los
últimos 7 días generan rollups `hour` y `day`; los de 8–30 días generan solo
rollups `day`; después se borran los de más de 30 días. En pasadas posteriores
los rollups viejos se conservan y solo se recalculan los buckets jóvenes.

El servidor y la CLI pueden ejecutarse a la vez: SQLite en modo WAL permite
lecturas concurrentes y el mantenimiento usa transacciones cortas por monitor.
Aun así, para el **primer purge** es recomendable hacer backup y probar con
`--dry-run` (ver abajo).

## WAL y checkpoint

SQLite en modo WAL escribe primero en `monitex.db-wal` y lo integra en el
archivo principal con checkpoints. Tras escribir rollups y purgar, cada pasada
hace:

```sql
PRAGMA wal_checkpoint(TRUNCATE);
```

Esto integra el WAL en `monitex.db` y **trunca** el archivo `-wal` (normalmente
a 0 bytes). El reporte (`db_size_bytes`, `wal_size_bytes`) se lee después del
checkpoint con los tamaños reales en disco; en una BD en memoria ambos son `0`.

Notas:

- El checkpoint es una operación corta, pero puede devolver `busy` si otro
  lector mantiene una transacción abierta; no es un error fatal y se reintenta
  en la pasada siguiente.
- El mantenimiento no mantiene transacciones largas: consulta los chequeos de
  un monitor acotados por ventana y escribe sus rollups en una transacción
  breve, así el motor de chequeos puede seguir insertando.
- La primera pasada sobre una BD grande puede tardar más porque recalcula los
  últimos 7/365 días de crudo. Hazla en una ventana de mantenimiento o antes de
  exponer el servidor.

## Backup antes del primer purge

La purga es **irreversible**. Antes de la primera pasada en producción:

1. Haz un backup consistente (no copies el `.db` con `cp` en caliente):

   ```bash
   MONITEX_DB=/var/lib/monitex/monitex.db \
   MONITEX_BACKUP_DIR=/backup/monitex \
     scripts/backup.sh
   ```

   El script usa la API de backup de SQLite, verifica `PRAGMA integrity_check`
   y no necesita el CLI `sqlite3`. Guarda además `secrets.key` y el
   `monitex.env` (sin la clave maestra el backup no sirve para los canales).
   Ver [backup y restauración](../runbooks/backup-restore.md).

2. Simula la pasada y revisa cuántos chequeos se borrarían:

   ```bash
   monitex-server --db ./monitex.db db maintain --retention-days 30 --dry-run
   ```

3. Si el número es razonable, aplica de verdad:

   ```bash
   monitex-server --db ./monitex.db db maintain --retention-days 30
   ```

4. Arranca el servidor con `MONITEX_RETENTION_DAYS` igual al valor elegido para
   que la tarea periódica use la misma retención.

## Comprobación rápida

```bash
# Estado de la BD
monitex-server --db ./monitex.db health

# Rollups de un monitor (requiere el CLI sqlite3)
sqlite3 ./monitex.db \
  "SELECT granularity, datetime(bucket_start/1000, 'unixepoch') AS bucket,
          checks_up, checks_down, latency_p50, latency_p95
     FROM rollups WHERE monitor_id = 1
    ORDER BY bucket_start DESC LIMIT 10;"
```

## Tests

El mantenimiento está cubierto en `crates/monitex-store/src/maintenance.rs`:

```bash
cargo test -p monitex-store maintenance
```

Cubren construcción de rollups `hour`/`day` con conteos y p50/p95, buckets sin
OK (`NULL`), purga y dry-run, idempotencia de la segunda pasada, protección del
bucket parcialmente purgado, purga de rollups vencidos, BD sin chequeos,
retención grande que no borra y rechazo de retención `0`.
