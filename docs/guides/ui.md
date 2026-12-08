# UI de escritorio (F4)

Objetivo: panel nativo en CPUI que hable con la API `/api/v1`. Es la misma UI
que se usará en móvil (F6/F7): vive en `monitex-ui`, no en la app de escritorio.

| Escritorio | Móvil |
|---|---|
| ![Dashboard](../assets/f4-dashboard.png) | ![Dashboard móvil](../assets/mobile-dashboard.png) |

## Tema claro/oscuro

El botón de tema de la cabecera del dashboard permite **Sistema**, **Claro** u
**Oscuro**. La preferencia se guarda en `preferences.json`, junto a
`session.json`, y se aplica al arrancar. Si no hay preferencia guardada, la app
sigue el tema del sistema operativo.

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
| **Dashboard** | Plan y cuotas; monitores **agrupados por proyecto en secciones colapsables** con contador; incidentes recientes; iconos en todas las acciones |
| **Detalle** | Estado, configuración, pausar/activar, gráfica de latencia, incidentes y lista de chequeos |
| **Canales** | Canales configurados, tipo, secreto cifrado, **Probar**, activar/pausar y borrar |
| **Formularios** | Nuevo proyecto, nuevo/editar monitor (con canales de alerta), nuevo canal (Telegram/email) |

![Detalle de monitor](../assets/f4-detalle.png)

- El dashboard se refresca solo cada 30 s (y a mano con *Actualizar*).
- **Cabecera responsive**: en móvil solo se muestra la acción primaria
  **Monitor** y un menú **Más** (Actualizar, Canales, Nuevo proyecto, Cuenta,
  Salir); el plan/contador va bajo el título. En escritorio quedan visibles
  Actualizar/Canales/Monitor y el resto en **Más**. Los iconos solo llevan
  tooltip y los elementos de menú tienen etiqueta textual; los objetivos
  táctiles no se solapan (mínimo WCAG 2.2 de 24 px, recomendado 44 px).
- **Dashboard**: se puede alternar **Lista / Cuadrícula** (botón junto a
  «Monitores por proyecto»); la cuadrícula usa 3 columnas en escritorio y 2 en
  móvil, con tarjetas compactas que conservan el asa de arrastre y el botón
  Detalle. La lista ocupa todo el alto disponible y hace scroll; buscador
  por nombre/URL, filtro por proyecto y “solo con fallos”. Al filtrar se
  expanden automáticamente las secciones con coincidencias.
- **Android**: tipografía y controles escalados (16.5 px lógicos), cabecera
  móvil compacta y menús táctiles; la app sigue el tema del sistema por defecto.

- **Detalle de monitor**: uptime 24 h/7 d/30 d, latencia media/mín/máx,
  chequeos 24 h, incidentes 30 d, gráfica de latencia con resumen textual y
  tabla de chequeos con etiquetas. En móvil las tarjetas pasan a 2 columnas.
- **Accesibilidad**: los estados se comunican con texto (no solo color), la
  gráfica lleva resumen numérico alternativo, cabeceras de tabla y objetivos de
  botón con tooltips cuando son solo icono.
- **Carga**: mientras llegan los datos se muestran *skeletons* con pulso
  (tarjetas de monitor, filas de canal y cuerpo del detalle) en vez de un
  spinner suelto; los botones con acción en curso mantienen su spinner.
- **Cuenta** (icono de ajustes en la cabecera): email/estado de 2FA, cambio de
  contraseña con código por email o app 2FA, alta/baja de 2FA TOTP y cierre de
  sesión. Al configurar 2FA se muestra un **QR** (y el secreto/URI como
  alternativa) para escanearlo con la cámara del móvil. El login incluye “¿Olvidaste tu contraseña?” con flujo por código o
  2FA.
- **Responsive**: en ventanas de menos de 620 px (móvil) el login ocupa el
  ancho disponible, el dashboard usa dos filas de cabecera y botones
  solo-icono, las tarjetas de monitor ocultan la columna de latencia y los
  formularios apilan sus campos numéricos.
- Cada proyecto es una cabecera plegable (icono, contador) con sus monitores
  dentro; se recuerda el estado mientras la app está abierta.
- Cada monitor muestra el **favicon real de su página** (descargado por el
  servidor la primera vez) junto al semáforo; si aún no hay favicon, el icono
  de su tipo (Globe = HTTP, Server = TCP, Zap = heartbeat).
- **Eliminar proyectos**: papelera en la cabecera del proyecto. Si está vacío
  pide confirmación; si tiene monitores muestra un **modal con el resumen**
  ("se eliminarán también N monitores: …") y botones Eliminar/Cancelar. Al
  confirmar se borran proyecto, monitores y sus datos (cascada en la BD).
- **Mover monitores arrastrando**: mantén pulsado un monitor y suéltalo sobre la
  cabecera de otro proyecto. Las cabeceras se resaltan como zona de destino.
  Si el proyecto de origen solo tenía ese monitor, aparece un aviso y hay que
  confirmar: al moverlo, el proyecto vacío **se elimina** (backend
  `DELETE /projects/{id}`).
- Todas las pantallas y botones principales llevan icono (Home, Bell, Monitor,
  Plus, Refresh, Edit, Trash, Send, Play/Pause, LogOut…).
- La UI nunca bloquea: las peticiones van por un hilo con runtime Tokio y
  despiertan la ventana con el `Waker` de CPUI (`src/worker.rs`).
- Estados: `OK`, `CAÍDO`, `sin datos`, `pausado`; errores como banner rojo.
- Token inválido/vencido → vuelve al login automáticamente.

## Formularios (F4.1)

- **+ Proyecto**: nombre; el slug se deriva.
- **+ Monitor**: proyecto, tipo (HTTP/TCP), target, método, nombre, intervalo, timeout,
  reintentos y **canales de alerta** (se asocian al crear).
- **Editar monitor** (desde el detalle): nombre, intervalo, timeout, reintentos,
  activo y borrado con confirmación (dos pasos).
- **+ Canal**: Telegram (chat_id + token) o SMTP (host, puerto, TLS, remitente,
  destinatarios, usuario y contraseña). El secreto se cifra en el servidor.
- Canales: probar, activar/pausar y borrar (confirmación en dos pasos).

![Formulario de monitor](../assets/f4-form-monitor.png)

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

## Limitaciones actuales

- No se puede cambiar el target/tipo/método de un monitor ya creado (borrar y
  recrear); los canales no se editan (borrar y recrear) ni se gestionan links
  después de crear el monitor.
- Sin borrado de proyectos ni selector de tema/idioma.
- La app de escritorio aún no tiene paquete `.deb`/AppImage (F5) y falta el
  despliegue en el servidor de pruebas (F5).
- Móvil pendiente de F6/F7 (la UI ya está separada para reutilizarse).

## Notas de CPUI

- Versión pinneada (`cpui = "=0.1.3"`, `docs/adr/0002`).
- Widgets propios en `crates/monitex-ui/src/widgets.rs` para amortiguar cambios
  de API de CPUI.
- La UI no conoce la BD: solo `monitex-client` y los DTOs de
  `monitex-core::api_types`.
