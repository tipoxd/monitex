-- Iconos (favicons) descargados una vez por monitor y servidos por la API.
CREATE TABLE IF NOT EXISTS monitor_icons (
    monitor_id INTEGER PRIMARY KEY REFERENCES monitors (id) ON DELETE CASCADE,
    png        BLOB    NOT NULL,
    fetched_at INTEGER NOT NULL
);
