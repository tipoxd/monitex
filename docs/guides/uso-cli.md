# CLI del servidor (F1 + F2)

Objetivo: crear proyectos, monitores y canales, ejecutar chequeos reales y
enviar alertas sin necesidad de UI ni API. La API HTTP llega en F3.

## Arranque

```bash
cargo build -p monitex-server
./target/debug/monitex-server --db ./monitex.db db init
```

Ruta de la BD: `--db` o `MONITEX_DB`. Log: `--log` o `MONITEX_LOG`. Clave
maestra: `MONITEX_SECRET_KEY` (base64) o `--secret-key` / archivo
`secrets.key` junto a la BD (se genera sola con permisos `0600`).

## Flujo típico

```bash
# 1. Proyecto que agrupa tus APIs Laravel
monitex-server --db ./monitex.db projects add --name "APIs Laravel"

# 2. Un endpoint con token Bearer y status esperado
monitex-server --db ./monitex.db monitors add \
  --project apis-laravel \
  --name api-pagos \
  --url https://api.ejemplo.com/api/health \
  --header "Authorization: Bearer <token>" \
  --expect 200 \
  --interval 60

# 3. Canal de Telegram
monitex-server --db ./monitex.db channels add-telegram \
  --name "Telegram alertas" \
  --chat-id "-1001234567890" \
  --token "123456:ABC-DEF..."

# 4. Asociar canal al monitor y probar que llega
monitex-server --db ./monitex.db channels link 1 1
monitex-server --db ./monitex.db channels test 1

# 5. Chequear una vez (cron / prueba manual)
monitex-server --db ./monitex.db check

# 6. Ver estado
monitex-server --db ./monitex.db monitors list
monitex-server --db ./monitex.db channels list
monitex-server --db ./monitex.db outbox list
monitex-server --db ./monitex.db health
```

Salida de `check` (con alerta enviada):

```
OK     web-ejemplo              200 · 577 ms
FALLO  api-caida                no se pudo conectar · 1 ms
       ↳ incidente abierto (connect)

2 monitores · 1 OK · 1 con fallo
notificaciones enviadas: 1
```

## Comandos

| Comando | Qué hace |
|---|---|
| `db init` | Crea la BD y aplica migraciones (idempotente) |
| `db plans` | Lista planes y límites |
| `projects add/list` | Proyectos (slug automático) |
| `monitors add/list/enable/disable` | Monitores y su último resultado |
| `channels add-telegram` | Canal Telegram (token cifrado en BD) |
| `channels add-email` | Canal SMTP (contraseña cifrada en BD) |
| `channels list/test/link/enable/disable` | Gestión y prueba de canales |
| `outbox drain` | Envía ahora las notificaciones pendientes |
| `outbox list [--status]` | Inspecciona la cola (sent/failed/pending) |
| `users add/list/set-password` | Usuarios de la API (login) |
| `accounts show/set-plan` | Cuenta, plan y consumo; cambiar plan |
| `check [--monitor <id>]` | Un pase de chequeos + envío de pendientes |
| `run` | Motor 24/7 + outbox + API HTTP (`--bind`, defecto 127.0.0.1:8787) |
| `health` | Cuenta, plan, cuotas y planes disponibles |

## Canales

### Telegram

- Token de @BotFather y `chat_id` (para grupos es negativo; `allow_hyphen`
  está permitido en la CLI).
- `--silent` envía sin sonido.
- Variable `MONITEX_TELEGRAM_API_BASE` para proxy/mock en desarrollo
  (por defecto `https://api.telegram.org`).
- Límite de 4096 caracteres por mensaje; se trunca con `…`.

### Email (SMTP)

```bash
monitex-server --db ./monitex.db channels add-email \
  --name "Correo" \
  --host smtp.ejemplo.com --port 587 --tls starttls \
  --from "Monitex <alertas@ejemplo.com>" \
  --to "yo@ejemplo.com" \
  --username "alertas@ejemplo.com"
# La contraseña se pasa por MONITEX_SMTP_PASSWORD o --password
```

- `--tls starttls` (587), `implicit` (465) o `none` (solo LAN).
- Relay sin auth: `--username ""` y sin contraseña.

## Outbox y reintentos

- Cada alerta se persiste **antes** de enviarse (no se pierde si el proceso
  cae o la red falla).
- Backoff: 30 s → 1 min → 5 min → 15 min → 30 min (máx. 10 intentos).
- `retry_after` de Telegram manda sobre el backoff.
- Errores permanentes (token inválido, canal pausado) descartan el aviso y
  quedan visibles en `outbox list --status failed`.
- **Recordatorios**: mientras un incidente sigue abierto se reenvía un aviso
  cada 60 minutos (configurable en el motor).

## Reglas de chequeo

- HTTP: cualquier 2xx/3xx es OK salvo `--expect <status>`.
- `--keyword "texto"` exige que el body lo contenga (máx. 256 KiB leídos).
- TCP: `host:puerto` (soporta `[::1]:443`).
- `--retries-down` fallos consecutivos abren incidente; `--retries-up` éxitos
  lo resuelven. Nunca se duplica un incidente abierto.
- Los `heartbeat` se validan por API (F3): la CLI los ignora.

## Cron en el servidor

```cron
* * * * * /usr/local/bin/monitex-server --db /var/lib/monitex/monitex.db check >> /var/log/monitex-check.log 2>&1
```

Para 24/7 con alertas inmediatas es preferible `monitex-server run` bajo
systemd (`deploy/monitex.service`).

## Servir la API

```bash
monitex-server --db ./monitex.db users add --email yo@ejemplo.com --password "una-clave-larga"
monitex-server --db ./monitex.db --bind 127.0.0.1:8787 run
```

La API completa (endpoints, auth, errores y ejemplos `curl`) está en
[api.md](api.md).

## Lo que aún no hace (F4/F8)

- UI de escritorio (F4).
- Webhooks, status page pública, métricas y facturación (F8).
- Rate limit de login y refresh tokens (hardening).
