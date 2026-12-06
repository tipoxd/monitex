# Notificaciones

Objetivo: que un aviso de caída llegue **una vez, a tiempo y por el canal
correcto**, y que un fallo de red no lo haga desaparecer.

**Estado:** implementado en F2 (Telegram y SMTP; webhook en F8).

## 1. Canales v1

| Canal | Config (no secreta) | Secreto cifrado | Extra |
|---|---|---|---|
| Telegram | `chat_id`, `parse_mode`, `silent` | `bot_token` | Soporta grupos y topics |
| Email (SMTP) | `host`, `port`, `tls` (`starttls`\|`implicit`\|`none`), `from`, `to[]` | `username`, `password` | Una cuenta SMTP por canal |
| Webhook (F8) | `url`, `method`, `headers` | `secret` (firma HMAC) | JSON estable y documentado |

Plan futuro (sin tocar el dominio, solo añadir adaptadores): Discord, Slack,
ntfy, Pushover, PagerDuty.

## 2. Cifrado de secretos

- Los campos secretos **no** se guardan en `config_json`: van en `secret_enc`.
- Cifrado `XChaCha20-Poly1305` con nonce aleatorio por registro.
- Clave maestra (`MONITEX_SECRET_KEY`, 32 bytes base64) desde
  variable de entorno o `secrets.key` con permisos `0600`; nunca en la BD.
- Al rotar la clave, un job re-cifra todos los registros (ver runbook).
- La API jamás devuelve secretos: solo `has_secret: true` y una pista
  (`bot_username`, `from`).

## 3. Outbox y reintentos

Toda notificación nace como fila en `notification_outbox` dentro de la misma
transacción que el incidente. Un worker (cada 2 s) toma pendientes:

```
intento 1  →  30 s
intento 2  →  1 min
intento 3  →  5 min
intento 4  →  15 min
intentos 5-10 → 30 min
después      → status=failed + alerta en la UI (canal "roto")
```

- Telegram `429` trae `retry_after`: se reprograma exactamente ese tiempo.
- Errores permanentes (chat no encontrado, credenciales inválidas) → `failed`
  inmediato y aviso en la UI; no se reintentan para siempre.
- El `payload_json` guarda el mensaje ya renderizado: un reintento no depende
  del estado actual de la BD.

## 4. Idempotencia

- Clave natural: `(incident_event_id, channel_id)`. Un mismo evento no se
  envía dos veces al mismo canal aunque el worker se reinicie.
- Telegram: se envía con `disable_notification` si el canal es "silent".
- `MONITEX_TELEGRAM_API_BASE` permite apuntar a un proxy o mock (tests/dev).
- Los recordatorios generan un evento nuevo (no repiten el original).

## 5. Contenido de los mensajes

Se renderizan en el idioma del `account` (o del monitor, F8) con plantillas
versionadas (`monitex-notify/src/templates/{es,en}.toml`).

Ejemplo (Telegram, caído):

```
🔴 Monitex · caída detectada
Proyecto: APIs Laravel
Monitor: api-pagos (https://api.ejemplo.com/health)
Estado: 503 Service Unavailable
Desde: 2026-12-06 03:12 (UTC-4)
Intentos: 3 · Última latencia OK: 182 ms
```

Ejemplo (resuelto):

```
🟢 Recuperado · 7 min 42 s de caída
Monitor: api-pagos (https://api.ejemplo.com/health)
Causa probable: 503 · Latencia actual: 195 ms
```

Límites: Telegram 4096 caracteres por mensaje (se trunca con `…`), asunto de
email ≤ 78 caracteres.

## 6. Botón "Enviar prueba"

`POST /api/v1/channels/:id/test` encola un evento sintético y devuelve el id
del outbox. La UI hace polling corto y muestra el resultado real (enviado /
error de credenciales / timeout). Es el primer botón que debe existir en la
pantalla de canales: sin él, el usuario no confía en las alertas.

## 7. SMTP: notas prácticas

- `lettre` con `starttls` (587), `implicit` (465) o `none` (solo LAN).
- Timeout de conexión 10 s; el envío no bloquea al resto del outbox.
- Si el servidor SMTP rechaza por spam, el log guarda la respuesta SMTP
  (sin credenciales) para diagnóstico.
- Recomendación para el usuario: usar un dominio propio con SPF/DKIM; si no,
  usar un relay transaccional. Documentado en `docs/runbooks/telegram.md` y
  `docs/guides/deployment.md`.
