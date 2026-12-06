# ADR 0003 — SQLite como base de datos inicial

- **Estado**: aceptada
- **Fecha**: 2026-12-05
- **Contexto**: self-hosted de un solo nodo + cloud pequeño; se quiere
  "algo liviano y rápido" y que futuras apps puedan consumir los datos.

## Decisión

**SQLite** (modo WAL, `foreign_keys=ON`, `busy_timeout=5000`) a través de
`sqlx` con migraciones embebidas.

Motivos:

- Un solo archivo: backup = `sqlite3 .backup`; cero administración.
- Sin proceso servidor: encaja en un binario self-hosted y en un contenedor.
- Rendimiento de sobra: 100 monitores/60 s ≈ 2 inserciones/s.
- `sqlx` es async, tipado y verifica SQL en compilación (opcional).

## Consecuencias

- **Un solo escritor**: el modo cloud escala verticalmente; no hay varias
  réplicas montando el mismo archivo (nunca sobre NFS).
- **Postgres queda como adaptador futuro**: los repositorios viven detrás de
  traits en `core`; añadir `store-postgres` no cambia dominio, API ni UI.
- Las migraciones se escriben evitando sintaxis exclusiva de SQLite cuando sea
  razonable (tipos, `IF NOT EXISTS`, sin `AUTOINCREMENT` donde no haga falta).
- Las agregaciones (uptime, p50/p95) se calculan con rollups propios, no con
  funciones específicas de un motor.

## Alternativas descartadas

- **MySQL/MariaDB**: es un servidor completo; más RAM, más operación y no
  aporta nada a este volumen. (Se descarta la idea de "MySQL lite": eso es
  SQLite.)
- **Postgres desde ya**: obliga a operar un servicio en el VPS y complica la
  instalación self-hosted de un binario. Se adopta cuando haya necesidad real
  (varias instancias o analítica pesada).
- **DuckDB**: excelente para analítica, no para escrituras concurrentes de
  alta frecuencia.
