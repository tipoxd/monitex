# Modelo de datos (SQLite)

Objetivo: guardar lo mínimo para responder rápido "¿está caído?", "¿desde
cuándo?" y "¿cuánto uptime tuvo en 30 días?", sin crecer sin control.

SQLite con `journal_mode=WAL`, `foreign_keys=ON`, `busy_timeout=5000`.
Migraciones embebidas con `sqlx::migrate!` (el binario se auto-migra al
arrancar). Ver [ADR 0003](../adr/0003-sqlite-primero.md).

## Multi-tenant desde el día 1

Aunque el modo self-hosted tenga una sola cuenta, **toda fila de negocio lleva
`account_id`** y los repositorios lo reciben como parámetro obligatorio. Es la
única forma de que el modo cloud (varias cuentas en la misma instancia) no
requiera una migración dolorosa. Tests de aislamiento en `monitex-store` lo
verifican.

## Tablas

### Cuentas y usuarios

| Tabla | Columnas | Notas |
|---|---|---|
| `accounts` | `id`, `name`, `slug`, `plan_code`, `created_at` | Un self-hosted tiene una sola |
| `users` | `id`, `account_id`, `email`, `password_hash`, `role`, `created_at` | `role`: `owner` (v1 solo owner) |
| `sessions` | `id`, `user_id`, `token_hash`, `created_at`, `expires_at` | Token opaco, guardado hasheado |
| `plans` | `code`, `name`, `max_projects`, `max_monitors`, `min_interval_s`, `max_channels`, `retention_days`, `features_json`, `price_cents`, `currency`, `is_public` | Semilla editable; ver [modos-y-planes.md](modos-y-planes.md) |

### Monitorización

| Tabla | Columnas | Notas |
|---|---|---|
| `projects` | `id`, `account_id`, `name`, `slug`, `color`, `created_at` | Agrupa "APIs Laravel", webs, etc. |
| `monitors` | `id`, `account_id`, `project_id`, `name`, `kind`, `target`, `method`, `headers_json`, `expected_status`, `keyword`, `interval_s`, `timeout_ms`, `retries_down`, `retries_up`, `enabled`, `created_at`, `updated_at` | `kind`: `http` \| `tcp` \| `heartbeat` |
| `check_results` | `id`, `monitor_id`, `checked_at`, `ok`, `latency_ms`, `status_code`, `error_kind`, `tls_days` | Retención cruda 14 días |
| `rollups` | `monitor_id`, `bucket_start`, `granularity` (`hour`\|`day`), `checks_up`, `checks_down`, `latency_p50`, `latency_p95` | 13 meses |
| `incidents` | `id`, `account_id`, `monitor_id`, `started_at`, `resolved_at`, `cause`, `acknowledged_at` | Máximo 1 abierto por monitor (índice único parcial) |
| `incident_events` | `id`, `incident_id`, `kind`, `message`, `created_at` | Bitácora (abierto, recordatorio, resuelto, ack) |

### Notificaciones

| Tabla | Columnas | Notas |
|---|---|---|
| `channels` | `id`, `account_id`, `name`, `kind`, `config_json`, `secret_enc`, `enabled` | `kind`: `telegram` \| `email` \| `webhook` |
| `monitor_channels` | `monitor_id`, `channel_id` | N:M con `PRIMARY KEY (monitor_id, channel_id)` |
| `notification_outbox` | `id`, `account_id`, `incident_event_id`, `channel_id`, `payload_json`, `attempts`, `next_attempt_at`, `sent_at`, `last_error`, `status` | `status`: `pending` \| `sent` \| `failed` |

### Sistema

| Tabla | Columnas | Notas |
|---|---|---|
| `settings` | `key`, `value` | Ajustes globales (retención, idioma por defecto) |
| `schema_meta` | `key`, `value` | Lo gestiona `sqlx` (`_sqlx_migrations`) |

## Índices mínimos

```sql
CREATE INDEX idx_monitors_account        ON monitors(account_id, enabled);
CREATE UNIQUE INDEX idx_incident_abierto ON incidents(monitor_id) WHERE resolved_at IS NULL;
CREATE INDEX idx_results_monitor_time    ON check_results(monitor_id, checked_at DESC);
CREATE INDEX idx_rollups_monitor_bucket  ON rollups(monitor_id, bucket_start DESC);
CREATE INDEX idx_outbox_pendientes       ON notification_outbox(status, next_attempt_at);
CREATE UNIQUE INDEX idx_users_email      ON users(email);
CREATE UNIQUE INDEX idx_projects_slug    ON projects(account_id, slug);
```

## Retención y tamaño

Ejemplo: 30 monitores cada 60 s ≈ 43 200 filas/día ≈ 3 MB/día. Con 14 días de
crudo son ~40 MB; el resto son rollups (despreciable). Un job diario:

1. agrega el día anterior a `rollups`,
2. borra `check_results` con `checked_at < now - 14d`,
3. borra `rollups` con `bucket_start < now - 13 meses`,
4. purga outbox `sent`/`failed` con más de 30 días.

La retención configurable por plan se aplica aquí (nunca se borra antes de
`retention_days`, nunca se guarda más de lo permitido salvo en self-hosted).

## Reglas de integridad

- `monitors.project_id` debe pertenecer a la misma `account_id` (validado en
  la capa de aplicación + `FOREIGN KEY`).
- `expected_status` en `100..=599`; `interval_s >= 30`; `timeout_ms` entre
  `1000` y `60000`; `retries_down`/`retries_up` entre 1 y 10.
- Fechas en UTC, enteros `i64` (unix epoch millis) para evitar librerías de
  fechas en la BD; la conversión a local ocurre solo en la UI.
