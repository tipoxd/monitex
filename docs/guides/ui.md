# UI de escritorio (F4)

Objetivo: panel nativo en CPUI que hable con la API `/api/v1`. Es la misma UI
que se usará en móvil (F6/F7): vive en `monitex-ui`, no en la app de escritorio.

![Dashboard](../assets/f4-dashboard.png)

## Arranque

```bash
# 1. Servidor con datos (ver uso-cli.md / api.md)
cargo run -p monitex-server -- --db ./monitex.db users add --email yo@ejemplo.com --password "una-clave-larga"
cargo run -p monitex-server -- --db ./monitex.db run

# 2. App de escritorio
cargo run -p monitex-desktop
```

En la pantalla de login: servidor (`http://127.0.0.1:8787`), email y contraseña.
La app guarda la sesión en `~/.config/monitex/session.json` con permisos `0600`
(solo servidor, token y email); en el siguiente arranque entra directa al panel.
`Salir` revoca el token en el servidor y borra el archivo local.

## Pantallas

| Pantalla | Qué muestra |
|---|---|
| **Login** | Servidor + credenciales; error visible; spinner mientras entra |
| **Dashboard** | Plan y cuotas, monitores con semáforo/latencia/último chequeo, incidentes recientes, botones Actualizar/Canales/Salir |
| **Detalle** | Estado, configuración, pausar/activar, gráfica de latencia, incidentes y lista de chequeos |
| **Canales** | Canales configurados, tipo, secreto cifrado y botón **Probar** (envía mensaje real) |

![Detalle de monitor](../assets/f4-detalle.png)

- El dashboard se refresca solo cada 30 s (y a mano con *Actualizar*).
- La UI nunca bloquea: las peticiones van por un hilo con runtime Tokio y
  despiertan la ventana con el `Waker` de CPUI (`src/worker.rs`).
- Estados: `OK`, `CAÍDO`, `sin datos`, `pausado`; errores como banner rojo.
- Token inválido/vencido → vuelve al login automáticamente.

## Herramientas de desarrollo

```bash
# Abrir una pantalla concreta al cargar (solo builds debug)
MONITEX_DEV_SCREEN=detail cargo run -p monitex-desktop
MONITEX_DEV_SCREEN=channels cargo run -p monitex-desktop

# Capturas deterministas sin ventana (render offscreen de CPUI)
MONITEX_SHOT=/tmp/ui.png cargo run -p monitex-ui --example screenshot
MONITEX_DEV_SCREEN=detail MONITEX_SHOT=/tmp/detail.png \
  cargo run -p monitex-ui --example screenshot
```

`MONITEX_WINDOW_POS="x,y"` permite pedir una posición inicial (el compositor
puede ignorarla).

## Limitaciones actuales (F4.1)

- Crear/editar/borrar monitores y canales todavía se hace por CLI/API.
- Sin formulario de alta de proyectos ni selector de tema/idioma.
- La app de escritorio aún no tiene paquete `.deb`/AppImage (F5).
- Móvil pendiente de F6/F7 (la UI ya está separada para reutilizarse).

## Notas de CPUI

- Versión pinneada (`cpui = "=0.1.3"`, `docs/adr/0002`).
- Widgets propios en `crates/monitex-ui/src/widgets.rs` para amortiguar cambios
  de API de CPUI.
- La UI no conoce la BD: solo `monitex-client` y los DTOs de
  `monitex-core::api_types`.
