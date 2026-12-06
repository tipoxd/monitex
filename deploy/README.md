# Ejemplos de despliegue

Ejemplos listos para copiar/adaptar. No sustituyen una prueba en staging.

| Plataforma | Ejemplo | Notas |
|---|---|---|
| Linux (Ubuntu/Debian) | [`linux/`](linux/README.md) | systemd + Caddy (TLS automático) o nginx + certbot; SQLite WAL. |
| Windows Server + IIS | [`windows-iis/`](windows-iis/README.md) | IIS + ARR + URL Rewrite + NSSM; backend en `127.0.0.1:8787`. |
| Observabilidad | [`observability/`](observability/README.md) | Prometheus, Grafana y alertas. |

Regla común: el backend escucha **solo en loopback**; el proxy (Caddy, nginx o
IIS) termina TLS y publica el dominio. Nunca abras `8787` ni `9100` a Internet.
