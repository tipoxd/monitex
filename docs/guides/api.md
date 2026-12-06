# API HTTP `/api/v1` (F3)

Objetivo: exponer el producto a la UI (F4) y a futuras apps, con
autenticación por token y cuotas por plan. Base por defecto:
`http://127.0.0.1:8787/api/v1` (`--bind` / `MONITEX_BIND`).

## Arranque

```bash
# 1. Crea el usuario con el que entrará la app
monitex-server --db ./monitex.db users add --email yo@ejemplo.com --password "una-clave-larga"

# 2. Servidor completo: motor + outbox + API
monitex-server --db ./monitex.db --bind 127.0.0.1:8787 run
```

`GET /api/v1/health` responde sin token; todo lo demás exige
`Authorization: Bearer <token>`.

## Flujo de autenticación

```bash
curl -s -X POST http://127.0.0.1:8787/api/v1/auth/login \
  -H 'content-type: application/json' \
  -d '{"email":"yo@ejemplo.com","password":"una-clave-larga"}'
# → { "token": "...", "expires_at": ..., "user": {...}, "account": {...} }
```

- Contraseñas con **argon2id**; tokens opacos de 32 bytes y en BD solo su
  **SHA-256**.
- Sesiones de **30 días**; `POST /auth/logout` revoca el token en el acto.
- Rate limit de login: 5 fallos/minuto por email → `429` + `Retry-After`
  (F5.2). Refresh tokens sigue pendiente.

## Endpoints

| Método | Ruta | Qué hace |
|---|---|---|
| GET | `/health` | Estado del servicio (público) |
| POST | `/auth/login` | Login → token |
| POST | `/auth/logout` | Revoca la sesión actual |
| GET | `/auth/me` | Usuario + cuenta |
| GET | `/plan` | Plan y consumo de cuotas |
| GET | `/summary` | Dashboard: plan, proyectos, monitores, incidentes |
| GET/POST | `/projects` | Listar / crear proyecto |
| GET/POST | `/monitors` | Listar (`?project_id`, `?enabled`) / crear monitor |
| PATCH/DELETE | `/monitors/{id}` | Editar (nombre, enabled, intervalos) / borrar |
| GET | `/monitors/{id}/checks?limit=` | Últimos chequeos (gráfica) |
| GET | `/monitors/{id}/incidents?limit=` | Incidentes del monitor |
| POST | `/monitors/{id}/channels` | Asociar canal (`{"channel_id":N}`) |
| GET | `/incidents?limit=` | Incidentes recientes de la cuenta |
| GET/POST | `/channels` | Listar / crear canal (secreto cifrado) |
| POST | `/channels/{id}/test` | Enviar prueba |

## Errores

Todos devuelven JSON con `error`, `message` y, si aplica, detalle de cuota:

```json
{
  "error": "plan_limit",
  "message": "límite del plan alcanzado: projects (1/1). Mejora de plan o usa self-hosted.",
  "limit": "projects",
  "allowed": 1,
  "current": 1
}
```

| HTTP | Código | Cuándo |
|---|---|---|
| 400 | `validation` | Datos inválidos (URL, intervalo, headers…) |
| 401 | `unauthorized` | Token ausente/vencido o credenciales malas |
| 402 | `plan_limit` | Cuota del plan agotada |
| 404 | `not_found` | Recurso inexistente o de otra cuenta |
| 409 | `conflict` | Slug duplicado, etc. |
| 502 | `bad_gateway` | Telegram/SMTP rechazó el envío |
| 500 | `internal` | Error inesperado (queda en el log) |

## Ejemplos

```bash
TOKEN=...   # del login

# Proyecto
curl -s -X POST http://127.0.0.1:8787/api/v1/projects \
  -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -d '{"name":"APIs Laravel"}'

# Monitor con token propio
curl -s -X POST http://127.0.0.1:8787/api/v1/monitors \
  -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -d '{"project_id":1,"name":"api-pagos","kind":"http",
       "target":"https://api.ejemplo.com/health",
       "headers":[["Authorization","Bearer ..."]],"interval_s":60}'

# Canal Telegram
curl -s -X POST http://127.0.0.1:8787/api/v1/channels \
  -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -d '{"name":"Telegram","config":{"type":"telegram","chat_id":"-1000000000000","silent":false},
       "secret":{"type":"telegram","bot_token":"123456:ABC..."}}'

# Probar y asociar
curl -s -X POST http://127.0.0.1:8787/api/v1/channels/1/test -H "Authorization: Bearer $TOKEN"
curl -s -X POST http://127.0.0.1:8787/api/v1/monitors/1/channels \
  -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"channel_id":1}'
```

## Privacidad de los datos

- La respuesta de un monitor **no** incluye los valores de `headers` (pueden
  ser tokens de tus APIs): solo `has_headers`.
- Los canales devuelven su configuración pública (`chat_id`, host SMTP…) y
  `has_secret`, nunca el token/contraseña.
- Toda consulta filtra por `account_id`; un recurso de otra cuenta responde
  404 (no 403).
