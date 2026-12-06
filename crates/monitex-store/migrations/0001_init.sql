-- ============================================================================
-- Monitex · esquema inicial (F1)
-- Ver docs/architecture/data-model.md para el porqué de cada tabla.
--
-- Reglas:
--   * Toda fila de negocio lleva `account_id` (multi-tenant desde el día 1).
--   * Fechas: milisegundos UNIX (INTEGER). Booleanos: INTEGER 0/1.
--   * Un solo incidente abierto por monitor (índice parcial único).
-- ============================================================================

CREATE TABLE plans (
    code            TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    max_projects    INTEGER NOT NULL,   -- -1 = ilimitado
    max_monitors    INTEGER NOT NULL,   -- -1 = ilimitado
    min_interval_s  INTEGER NOT NULL,
    max_channels    INTEGER NOT NULL,   -- -1 = ilimitado
    retention_days  INTEGER NOT NULL,   -- -1 = configurable
    features_json   TEXT NOT NULL DEFAULT '[]',
    price_cents     INTEGER NOT NULL DEFAULT 0,
    currency        TEXT NOT NULL DEFAULT 'USD',
    is_public       INTEGER NOT NULL DEFAULT 1
);

INSERT INTO plans
    (code, name, max_projects, max_monitors, min_interval_s, max_channels,
     retention_days, features_json, price_cents, currency, is_public)
VALUES
    ('free',       'Gratis',      1,  5,   300, 1,  14,  '[]', 0, 'USD', 1),
    ('pro',        'Pro',         10, 100, 60,  5,  90,  '["status_page","webhooks"]', 0, 'USD', 1),
    ('business',   'Business',    50, 500, 30,  20, 365, '["status_page","webhooks"]', 0, 'USD', 1),
    ('selfhosted', 'Self-hosted', -1, -1,  30,  -1, -1,  '["status_page","webhooks"]', 0, 'USD', 0);

CREATE TABLE accounts (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL,
    slug        TEXT NOT NULL UNIQUE,
    plan_code   TEXT NOT NULL REFERENCES plans(code),
    created_at  INTEGER NOT NULL
);

CREATE TABLE users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    email         TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role          TEXT NOT NULL DEFAULT 'owner',
    created_at    INTEGER NOT NULL
);

CREATE TABLE sessions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash  TEXT NOT NULL UNIQUE,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL
);

CREATE TABLE projects (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    slug        TEXT NOT NULL,
    color       TEXT,
    created_at  INTEGER NOT NULL,
    UNIQUE (account_id, slug)
);

CREATE TABLE monitors (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id      INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    project_id      INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    kind            TEXT NOT NULL,             -- http | tcp | heartbeat
    target          TEXT NOT NULL,
    method          TEXT NOT NULL DEFAULT 'GET',
    headers_json    TEXT NOT NULL DEFAULT '[]',
    expected_status INTEGER,
    keyword         TEXT,
    interval_s      INTEGER NOT NULL,
    timeout_ms      INTEGER NOT NULL,
    retries_down    INTEGER NOT NULL DEFAULT 3,
    retries_up      INTEGER NOT NULL DEFAULT 2,
    enabled         INTEGER NOT NULL DEFAULT 1,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

CREATE INDEX idx_monitors_account ON monitors(account_id, enabled);
CREATE INDEX idx_monitors_project ON monitors(project_id);

CREATE TABLE check_results (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    monitor_id  INTEGER NOT NULL REFERENCES monitors(id) ON DELETE CASCADE,
    checked_at  INTEGER NOT NULL,
    ok          INTEGER NOT NULL,
    latency_ms  INTEGER NOT NULL,
    status_code INTEGER,
    error_kind  TEXT,
    tls_days    INTEGER
);

CREATE INDEX idx_results_monitor_time ON check_results(monitor_id, checked_at DESC);

CREATE TABLE rollups (
    monitor_id   INTEGER NOT NULL REFERENCES monitors(id) ON DELETE CASCADE,
    bucket_start INTEGER NOT NULL,
    granularity  TEXT NOT NULL,               -- hour | day
    checks_up    INTEGER NOT NULL,
    checks_down  INTEGER NOT NULL,
    latency_p50  INTEGER,
    latency_p95  INTEGER,
    PRIMARY KEY (monitor_id, bucket_start, granularity)
);

CREATE TABLE incidents (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id      INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    monitor_id      INTEGER NOT NULL REFERENCES monitors(id) ON DELETE CASCADE,
    started_at      INTEGER NOT NULL,
    resolved_at     INTEGER,
    cause           TEXT,
    acknowledged_at INTEGER
);

CREATE UNIQUE INDEX idx_incident_abierto
    ON incidents(monitor_id) WHERE resolved_at IS NULL;
CREATE INDEX idx_incidents_monitor ON incidents(monitor_id, started_at DESC);

CREATE TABLE incident_events (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    incident_id INTEGER NOT NULL REFERENCES incidents(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    message     TEXT,
    created_at  INTEGER NOT NULL
);

CREATE TABLE channels (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL,                 -- telegram | email | webhook
    config_json TEXT NOT NULL DEFAULT '{}',
    secret_enc  BLOB,
    enabled     INTEGER NOT NULL DEFAULT 1,
    created_at  INTEGER NOT NULL
);

CREATE TABLE monitor_channels (
    monitor_id INTEGER NOT NULL REFERENCES monitors(id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    PRIMARY KEY (monitor_id, channel_id)
);

CREATE TABLE notification_outbox (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id        INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    incident_event_id INTEGER NOT NULL REFERENCES incident_events(id) ON DELETE CASCADE,
    channel_id        INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    payload_json      TEXT NOT NULL,
    attempts          INTEGER NOT NULL DEFAULT 0,
    next_attempt_at   INTEGER NOT NULL,
    sent_at           INTEGER,
    last_error        TEXT,
    status            TEXT NOT NULL DEFAULT 'pending'
);

CREATE INDEX idx_outbox_pendientes ON notification_outbox(status, next_attempt_at);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
