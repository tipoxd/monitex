# Runbook: Telegram

Objetivo: tener un bot y un `chat_id` funcionando, y saber qué hacer cuando
Telegram devuelve error.

## 1. Crear el bot

1. En Telegram, habla con **@BotFather** → `/newbot`.
2. Nombre visible (puede ser el del producto) y usuario terminado en `bot`
   (`monitex_alertas_bot`).
3. Guarda el token (`123456:ABC-DEF...`). **No lo pegues en issues ni en
   capturas.**

## 2. Obtener el chat_id

1. Envía un mensaje al bot (`/start`).
2. `curl "https://api.telegram.org/bot<TOKEN>/getUpdates"` → busca
   `"chat":{"id":123456789}`.
3. Para un grupo: añade el bot al grupo, envía un mensaje y mira
   `chat.id` (negativo, p. ej. `-1001234567890`).
4. Topics de foro: además del `chat_id`, guardar `message_thread_id`.

## 2b. Proxy o mock (desarrollo)

`MONITEX_TELEGRAM_API_BASE=http://127.0.0.1:18575` apunta el adaptador a un
servidor local que imite `POST /bot<TOKEN>/sendMessage`. Útil para probar el
pipeline completo sin bot real (así se validó F2).

## 3. Probar el envío

```bash
curl -s "https://api.telegram.org/bot<TOKEN>/sendMessage" \
  -d chat_id=<CHAT_ID> -d text="Prueba de Monitex ✅"
```

Alternativa desde la app: Canales → Telegram → **Enviar prueba** (implementa lo
mismo y muestra el error real).

## 4. Seguridad

- El token es una credencial completa del bot: se guarda cifrado
  (`secret_enc`), nunca se devuelve en la API.
- Si se filtra: BotFather → `/revoke` y actualizar el canal.
- El bot solo puede enviar a chats donde el usuario lo haya iniciado; no puede
  leer conversaciones ajenas.

## 5. Errores frecuentes

| Síntoma | Causa | Solución |
|---|---|---|
| `400 chat not found` | El usuario no inició el bot o chat_id mal | Enviar `/start` al bot; verificar id |
| `401 unauthorized` | Token revocado/mal copiado | Regenerar token y actualizar canal |
| `429 Too Many Requests` | Rate limit (30 msg/s global, 1 msg/s por chat) | El outbox respeta `retry_after`; no forzar reintentos |
| `403 bot was blocked` | El usuario bloqueó el bot | Pedirle desbloquear; el canal queda `failed` |
| Mensaje sin formato | HTML/Markdown mal escapado | Usar el renderizador de plantillas, no concatenar |

## 6. Límites

- 4096 caracteres por mensaje; el renderizador trunca con `…`.
- Un bot no puede iniciar conversación: el usuario siempre escribe primero.
