# CLI del servidor (F1)

Objetivo: crear proyectos y monitores, ejecutar chequeos reales y ver su
histórico sin necesidad de UI ni API. La API HTTP llega en F3.

## Arranque

```bash
cargo build -p monitex-server
./target/debug/monitex-server --db ./monitex.db db init
```

La ruta de la BD se puede fijar con `--db` o con `MONITEX_DB`; el nivel de log
con `--log` o `MONITEX_LOG`.

## Flujo típico

```bash
# 1. Proyecto que agrupa tus APIs Laravel
monitex-server --db ./monitex.db projects add --name "APIs Laravel"
#   proyecto creado: #1 APIs Laravel (slug: apis-laravel)

# 2. Un endpoint con token Bearer y status esperado
monitex-server --db ./monitex.db monitors add \
  --project apis-laravel \
  --name api-pagos \
  --url https://api.ejemplo.com/api/health \
  --header "Authorization: Bearer <token>" \
  --expect 200 \
  --interval 60

# 3. Un TCP (por ejemplo Postgres de la LAN)
monitex-server --db ./monitex.db monitors add \
  --project apis-laravel --name db --kind tcp --url 192.168.100.31:5432

# 4. Chequear una vez (cron / prueba manual)
monitex-server --db ./monitex.db check

# 5. Ver estado y listar
monitex-server --db ./monitex.db monitors list
monitex-server --db ./monitex.db health
```

Salida de `check`:

```
OK     web-ejemplo              200 · 577 ms
FALLO  api-caida                no se pudo conectar · 1 ms
       ↳ incidente abierto (connect)

2 monitores · 1 OK · 1 con fallo
```

## Comandos

| Comando | Qué hace |
|---|---|
| `db init` | Crea la BD y aplica migraciones (idempotente) |
| `db plans` | Lista planes y límites (free/pro/business/selfhosted) |
| `projects add --name …` | Crea proyecto (slug automático) |
| `projects list` | Lista proyectos |
| `monitors add …` | Crea monitor (valida contra el plan) |
| `monitors list` | Lista con último resultado |
| `monitors enable/disable <id>` | Pausa o reactiva |
| `check [--monitor <id>]` | Un pase de chequeos y termina |
| `run` | Motor en bucle 24/7 (Ctrl-C para salir) |
| `health` | Cuenta, plan, cuotas y planes disponibles |

## Reglas de chequeo

- HTTP: cualquier 2xx/3xx es OK salvo que uses `--expect <status>`.
- `--keyword "texto"` exige que el body lo contenga (máx. 256 KiB leídos).
- TCP: `host:puerto` (soporta `[::1]:443`).
- Fallos consecutivos (`--retries-down`, defecto 3) abren incidente; éxitos
  consecutivos (`--retries-up`, defecto 2) lo resuelven y registran la
  duración. Un incidente abierto nunca se duplica.
- Los `heartbeat` se validan por API (F3): la CLI los ignora para no generar
  falsos positivos.

## Cron en el servidor

```cron
* * * * * /usr/local/bin/monitex-server --db /var/lib/monitex/monitex.db check >> /var/log/monitex-check.log 2>&1
```

Para el motor 24/7 es preferible `monitex-server run` bajo systemd
(`deploy/monitex.service`); el modo cron es útil para pruebas o hardware muy
limitado.

## Lo que aún no hace (F2/F3)

- Enviar alertas (Telegram/SMTP) — se registran incidentes, todavía no se
  notifican.
- API HTTP y cuentas reales.
- Rollups de uptime y retención automática.
