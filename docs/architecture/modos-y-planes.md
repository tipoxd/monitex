# Modos de uso y planes

Requisito de producto: al entrar por primera vez, el usuario elige entre
**todo en uno** (su equipo/servidor) o **Monitex Cloud** (instancia gestionada
con planes). Este documento fija cómo se implementa esa elección y qué puede
hacer cada plan.

## 1. Asistente de bienvenida (F4)

```
[Bienvenida]
   │
   ├── "Todo en uno" ──► ¿Dónde corre el servidor?
   │                       ├── En este equipo (modo embebido, sin cuenta)
   │                       └── En mi servidor/VPS (URL + token)
   │
   └── "Monitex Cloud" ──► crear cuenta ──► plan gratuito por defecto
                            └── o iniciar sesión
```

- La elección se guarda en la app (no en el servidor) y se puede cambiar en
  Ajustes.
- En modo embebido no hay login: la app levanta `monitex-server` en
  `127.0.0.1:<puerto efímero>` con una SQLite local y le habla por HTTP.
- En modo servidor propio, la app guarda solo URL + token (token en el
  keyring del sistema cuando esté disponible; si no, archivo `0600`).

## 2. Modelo de cuentas

- Self-hosted: una `account` creada en el primer arranque (`name = "Local"`),
  plan `selfhosted` sin límites.
- Cloud: registro con email + contraseña; cuenta con plan asignado.
- `accounts.plan_code` es la fuente de verdad de los límites; `plans` es
  editable (seed + panel de administración futuro).

## 3. Planes (semilla inicial)

| Límite | `free` | `pro` | `business` | `selfhosted` |
|---|---|---|---|---|
| Proyectos | 1 | 10 | 50 | ∞ |
| Monitores (endpoints) | 5 | 100 | 500 | ∞ |
| Intervalo mínimo | 300 s | 60 s | 30 s | 30 s |
| Canales de notificación | 1 | 5 | 20 | ∞ |
| Retención de chequeos | 14 días | 90 días | 365 días | configurable |
| Status page pública | — | sí | sí | sí |
| Webhooks | — | sí | sí | sí |
| Usuarios por cuenta | 1 | 3 | 10 | ∞ |
| Recordatorios configurables | 1 h fijo | sí | sí | sí |
| Precio | 0 | a definir | a definir | 0 |

Los valores son datos, no código: se cambian en la tabla `plans` y la API los
expone en `GET /api/v1/plan`.

## 4. Enforcement de cuotas

Se valida **en el servidor**, en el caso de uso de escritura (no en la UI):

| Acción | Regla |
|---|---|
| `POST /projects` | `count(projects) < max_projects` → si no, `402 plan_limit` |
| `POST /monitors` | `count(monitors) < max_monitors` |
| `POST /monitors` | `interval_s >= plan.min_interval_s` |
| `POST /channels` | `count(channels) < max_channels` |
| Job de retención | respeta `plan.retention_days` |
| Feature gate | `features_json` (p. ej. `status_page`, `webhooks`) |

Errores de cuota con código `402` y cuerpo estandarizado:

```json
{ "error": "plan_limit", "limit": "max_monitors", "allowed": 5, "current": 5,
  "upgrade_url": "/settings/plan" }
```

La UI muestra "Plan gratuito: 5/5 endpoints" y un botón *Mejorar plan*. Si el
pago aún no existe (F8), el botón abre una lista de espera/contacto.

## 5. Facturación (F8, fuera de v1)

- Pasarela a elegir (Stripe o Paddle); el modelo ya soporta `price_cents` y
  `currency`.
- Estados de suscripción: `active`, `past_due`, `canceled`; `past_due` da 7
  días de gracia antes de degradar a `free`.
- Nunca se borran datos del usuario al bajar de plan: solo se bloquea la
  creación por encima del límite (los monitores sobrantes se pausan, no se
  borran).

## 6. Self-hosted no es "cloud gratis"

El binario self-hosted no llama a nuestros servidores, no requiere cuenta y no
tiene límites de negocio. Las cuotas de `selfhosted` solo protegen contra
errores de configuración (p. ej. intervalo < 30 s), no son un paywall.

## 7. Operación cloud

- Una instancia cloud = un `monitex-server` + SQLite (v1). Si crece, se
  cambia a Postgres (adaptador, ver ADR 0003) sin tocar dominio.
- Aislamiento: cada consulta filtra por `account_id`; los repositorios no
  aceptan consultas sin cuenta. Los tests de aislamiento son obligatorios.
- Límite de abuso global: rate limit por IP en login y por token en escrituras.
