# Prueba de carga de Monitex

Script reproducible para medir el backend sin tocar la base de datos real:
[`scripts/load-test.sh`](../../scripts/load-test.sh). Crea una BD temporal,
5 proyectos × 5 monitores (configurable), un servidor HTTP local como target y
un listener de métricas aislado.

```bash
cargo build --release -p monitex-server
scripts/load-test.sh
MONITEX_LOAD_PROJECTS=5 MONITEX_LOAD_MONITORS=5 MONITEX_LOAD_INTERVAL=60 scripts/load-test.sh
```

Requiere `python3`, `curl` y, para las muestras de CPU, `pidstat` (`sysstat`).

## Resultado medido (servidor de pruebas, 2026-12-06)

Escenario: **25 monitores HTTP a 60 s** (5 proyectos), SQLite temporal, 4 vCPU.

| Métrica | Resultado |
|---|---|
| CPU media | **0,10 %** de un núcleo |
| RSS | **~8 MB** |
| Hilos / fds | 9 / 24 |
| Retraso del scheduler | **~1 ms** |
| API `GET /summary` | **2,3 ms media · 2,5 ms p95** |
| Chequeos | 25/min (≈36.000/día) |

Estrés al mínimo del plan selfhosted (**30 s**): CPU **0,18 %**, RSS 8,3 MB,
WAL temporal ~3,4 MB antes del checkpoint. Sin errores de scheduler.

## Interpretación

- Para 5 usuarios × 5 monitores, SQLite no es el cuello de botella: el coste
  está en la red y los targets.
- La retención de 30 días deja la BD acotada; vigila `monitex_db_wal_bytes` y
  el espacio en disco (el WAL crece entre checkpoints).
- A partir de cientos de monitores o varias instancias, evalúa PostgreSQL; para
  decenas, SQLite + WAL + rollups es suficiente.

## Limitaciones de la simulación

- Usa 5 proyectos en una sola cuenta, no 5 cuentas: el filtro multi-tenant
  añade una condición por `account_id` y no cambia el orden de magnitud.
- Los targets son un HTTP local (latencia mínima); los targets reales añaden
  latencia de red y timeouts.
- No simula usuarios concurrentes navegando la UI; la latencia de API se mide
  con 30 peticiones secuenciales.
