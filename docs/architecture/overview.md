# Visión general de la arquitectura

Monitex vigila endpoints (APIs Laravel, páginas, proyectos) y avisa cuando
algo se cae. Este documento explica las piezas, cómo se hablan y por qué.

## 1. Dos modos de uso

La app pregunta al arrancar cómo se quiere usar (ver
[modos-y-planes.md](modos-y-planes.md)):

| Modo | Motor de chequeos | Datos | Límites |
|---|---|---|---|
| **Todo en uno** (self-hosted) | En tu equipo o VPS | Tu SQLite | Ninguno (tu hardware) |
| **Monitex Cloud** | Servidores de Monitex | SQLite de la instancia cloud | Plan contratado |

Ambos modos usan **el mismo servidor** (`monitex-server`) y **la misma app**
(`monitex-desktop` / móvil). La única diferencia es a qué API apunta la app.

## 2. Componentes

```
                 monitex-server (binario, headless, 24/7)
        ┌────────────────────────────────────────────────────┐
        │  monitex-api (axum)                                │
        │    /api/v1/...  JSON + auth por token              │
        │    (futuro) /status/:slug  página pública          │
        ├────────────────────────────────────────────────────┤
        │  monitex-engine (tokio)                            │
        │    scheduler → probes → evaluador de incidentes     │
        ├────────────────────────────────────────────────────┤
        │  monitex-notify    telegram | smtp | webhook       │
        │    outbox persistente con reintentos                │
        ├────────────────────────────────────────────────────┤
        │  monitex-store     SQLite (WAL) + migraciones      │
        └────────────────────────────────────────────────────┘
                       ▲
                       │ HTTP/JSON (token)
        ┌──────────────┴───────────────┐
        │  monitex-client (cliente tipado)  │
        │  monitex-ui (pantallas CPUI)      │
        └──────────────┬───────────────┘
              ┌────────┴────────┐
        monitex-desktop    monitex-mobile
        (Linux/Win/macOS)  (Android/iOS)
```

Regla de dependencias (hexagonal, ver [ADR 0001](../adr/0001-workspace-y-hexagonal.md)):

```
core  ←  engine  ←  server
  ↑         ↑
store     notify
  ↑
api ← client ← ui ← apps
```

`monitex-core` no conoce nada de infraestructura. El resto son adaptadores.

## 3. Flujo de un chequeo

1. El **scheduler** mantiene un heap de "próximo chequeo" por monitor (con
   jitter para no golpear todo a la vez) y un semáforo de concurrencia.
2. El **probe** hace la petición (HTTP/TCP/heartbeat), mide latencia y
   clasifica el resultado (`Ok`, `Timeout`, `DnsError`, `TlsError`,
   `BadStatus`, `BodyMismatch`, `ConnectError`).
3. El **evaluador** aplica la máquina de estados (`retries_down` /
   `retries_up`) y decide si abre/resuelve un incidente.
4. Se escribe `check_results`; los rollups se agregan por hora/día.
5. Si hay transición, se encola una notificación en el **outbox**; un worker
   la entrega con reintentos y respeta los límites de Telegram.
6. La **API** sirve estado y series temporales a la app.

Detalle: [engine.md](engine.md) y [notifications.md](notifications.md).

## 4. Por qué servidor + clientes

Un teléfono no es un vigilante: iOS y Android suspenden apps en segundo plano.
Si los chequeos vivieran en el móvil, las caídas de madrugada no se detectarían.
Por eso el motor vive en el servidor y la app es el panel (ver
[ADR 0004](../adr/0004-modos-self-hosted-y-cloud.md)).

## 5. UI: CPUI (Rust) para escritorio y móvil

Toda la UI es Rust con [CPUI](https://cpui.io): mismo código de pantallas para
Linux, Windows y macOS (soportados) y Android/iOS (experimental en CPUI 0.1.x).
La UI se aísla en `monitex-ui` para poder cambiarla sin tocar el motor
(ver [ADR 0002](../adr/0002-cpui-como-ui.md)).

CPUI se vendoriza en `vendor/cpui` con un parche mínimo de portapapeles (su
ventana X11 era `InputOnly` sin mapear y KWin/Wayland rechazaba el paste); se
aplica con `[patch.crates-io]`. Ver `vendor/cpui/README.md`.

## 6. Estado actual

| Fase | Alcance | Estado |
|---|---|---|
| F0 | Base del repo, marca, docs, ventana mínima | ✅ 2026-12-05 |
| F1 | Dominio + SQLite + motor + probes + CLI | ✅ 2026-12-05 |
| F2 | Telegram + SMTP + outbox | ✅ 2026-12-06 |
| F3 | API + auth + cuentas/planes | ✅ 2026-12-06 |
| F4 | UI de escritorio completa | ✅ 2026-12-06 |
| F5 | Empaquetado, deploy y runbooks | pendiente |
| F6 | Android | pendiente |
| F7 | iOS | pendiente |
| F8 | Status page, métricas, webhooks | pendiente |

Roadmap detallado: Obsidian `Monitex/03-Plan/Roadmap.md`.
