# Changelog

Formato: [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y
[SemVer](https://semver.org/lang/es/).

## [Unreleased]

### Añadido (0.1.21)

- Tema claro/oscuro con preferencia persistida y opción Sistema por defecto.
- Android: tipografía/controles escalados a 16.5 px lógicos para que la APK se
  sienta más nativa en el teléfono; cabecera móvil compacta y menú de orden.

### Añadido (tema claro/oscuro)

- Botón de tema en la cabecera del dashboard con opciones **Sistema**,
  **Claro** y **Oscuro**.
- La preferencia se guarda en `preferences.json` (0600) y se restaura al
  abrir la app; por defecto sigue el tema del sistema operativo.

### Corregido (0.1.20)

- Acerca de: eliminada la mención a UptimeRobot de los créditos.
- Versión 0.1.20 / versionCode 22.

### Añadido (0.1.19)

- Rediseño del detalle de monitor con tarjetas de estado, último chequeo,
  uptime, actividad reciente, latencia, incidentes y configuración lateral.
- Menú **⋯** en cada tarjeta de monitor: ver detalle, editar, duplicar,
  pausar/activar y eliminar, con iconos y confirmación de borrado.
- **Duplicar monitor** en API/cliente/UI; copia configuración, headers y
  canales asociados al mismo proyecto.
- Ordenación del dashboard por nombre, estado o latencia, y selector de vista
  lista/cuadrícula.
- Arrastrar y soltar sobre toda la caja del proyecto, con fantasma que sigue
  al puntero y sin aviso que desplace el layout.
- Rediseño de la cabecera y barra de búsqueda: toolbar compacta, búsqueda de
  ancho controlado y controles agrupados; adaptación móvil.
- Pantalla **Acerca de** con avatar del autor, versión, enlaces web/GitHub
  clicables con cursor de mano, correo y créditos.
- Icono y metadatos incrustados en los `.exe` de Windows (cliente y servidor).
- Eliminado p95 de la interfaz y de la tabla de reportes; el backend conserva
  el campo para métricas internas.
- Versión 0.1.19 / versionCode 21.

## [0.1.18]

### Añadido (vista lista/cuadrícula, 0.1.18)

- Botón junto a «Monitores por proyecto» para alternar **Lista** y
  **Cuadrícula**; la cuadrícula usa 3 columnas en escritorio y 2 en móvil.
- Tarjetas compactas con asa de arrastre, estado, icono, nombre, proyecto,
  target y botón Detalle; tooltip accesible en el botón de vista.
- Versión 0.1.18 / versionCode 20.

### Añadido (gobierno del repositorio)

- Ruleset recomendado para `main` (`.github/rulesets/main.json`) y script
  `scripts/setup-github-protection.sh` para aplicarlo con token.
- Runbook con errores comunes (checks de matriz, autoaprobación en solitario,
  force push, evaluate) y plantilla de PR.

### Añadido (ejemplos de despliegue)

- `deploy/linux/`: instalador systemd, Caddy/nginx y guía para VPS Linux.
- `deploy/windows-iis/`: instalador NSSM, reverse proxy IIS/ARR, backups y guía.
- Verificación SHA-256 del ZIP en Windows y del tar.gz en Linux.

### Añadido (prueba de carga)

- `scripts/load-test.sh` y `docs/runbooks/load-testing.md` con el escenario
  25 monitores/5 proyectos y resultados medidos.

### Añadido (importar/exportar proyectos, 0.1.17)

- Formato JSON universal `monitex.projects` v1 con proyectos y monitores
  anidados, defaults para archivos mínimos y campos desconocidos ignorados.
- CLI `projects export [--output FILE]` (0600 en Unix) y
  `projects import FILE [--dry-run]`.
- API `GET /api/v1/projects/export` y `POST /api/v1/projects/import`
  (autenticadas, cuerpo ≤5 MB, cuotas y límites anti-DoS).
- UI: **Más → Exportar/Importar proyectos…** con diálogo del sistema; en
  Android/iOS se ocultan porque CPUI no soporta FileDialog.
- Validación: formato/versión, cuotas, conflictos por nombre (skip), monitores
  inválidos con warnings; importación no atómica (documentada).
- Los headers de monitor se exportan (pueden contener tokens): archivo 0600 y
  aviso visible; no se exportan canales, IDs ni historial.
- Versión 0.1.17 / versionCode 19.

### Añadido (reportes nativos, 0.1.16)

- `GET /api/v1/reports/daily?days=30` protegido: uptime, up/down, p50/p95 por
  monitor y día UTC, con rollups para días cerrados y crudo para hoy.
- CLI `monitex-server db report [--days N] [--json]`.
- Pantalla **Reportes** en la app (menú Más): selector 7/30/90 días, resumen del
  periodo, tabla por día en escritorio y tarjetas en móvil.
- Documentación de reportes y tests de store/API/UI.
- Versión 0.1.16 / versionCode 18.

### Añadido (retención, rollups y observabilidad, 0.1.15)

- Mantenimiento automático cada `MONITEX_MAINTENANCE_INTERVAL_SECS` (1 h por
  defecto): rollups horarios (7 días de crudo) y diarios (365 días), purga de
  `check_results` con `MONITEX_RETENTION_DAYS` (30 por defecto), purga de
  rollups vencidos y `wal_checkpoint(TRUNCATE)`.
- CLI `monitex-server db maintain [--retention-days N] [--dry-run]`.
- Assets de observabilidad: dashboard Grafana (`deploy/observability/grafana-dashboard.json`),
  8 reglas Prometheus (`alerts.yml`) y guía de importación.
- Documentación de retención y observabilidad.
- Versión 0.1.15 / versionCode 17.

### Añadido (métricas Prometheus, 0.1.14)

- Endpoint `/metrics` **opt-in** en un listener separado (`127.0.0.1:9100` por
  defecto). Si el bind no es loopback exige token Bearer y falla cerrado si
  falta; token comparado en tiempo constante y validado contra `Host` loopback
  para evitar DNS rebinding.
- Métricas de proceso (`process_*`), HTTP de la API, chequeos (`kind`,
  `outcome`), scheduler, notificaciones/outbox y snapshot de BD/WAL.
- `/healthz` y `/readyz`; `/readyz` devuelve 503 hasta el primer snapshot.
- Documentación (`docs/guides/metricas.md`,
  `docs/architecture/observability.md`) y `scripts/test-metrics-security.sh`.
- Versión 0.1.14 / versionCode 16.

### Mejorado (distribución de acciones, 0.1.13)

- Cabecera móvil simplificada: una acción primaria **Monitor** y un menú **Más**
  (Actualizar, Canales, Nuevo proyecto, Cuenta, Salir) en vez de cuatro iconos
  amontonados; el plan y el contador pasan a la línea del título.
- Escritorio: acciones principales visibles (Actualizar, Canales, Monitor) y
  secundarias en el menú **Más**.
- Iconos con tooltip y menús con etiquetas; objetivos táctiles sin solaparse.
- Versión 0.1.13 / versionCode 15.

### Corregido (tarjetas móviles, 0.1.12)

- El badge de estado y el botón **Detalle** tienen ancho reservado: quedan
  siempre en la misma posición aunque el nombre o la URL sean largos.
- En móvil la tarjeta usa dos filas: nombre + estado/detalle arriba y
  proyecto · URL · intervalo abajo, con truncado a una línea.
- Las tarjetas ya no desbordan el ancho de la pantalla.
- Versión 0.1.12 / versionCode 14.

### Corregido (arrastre táctil, 0.1.11)

- El arrastre de monitores solo se inicia desde el **asa** (icono de puntos) a
  la izquierda de cada tarjeta. Antes, al hacer scroll en el teléfono se
  interpretaba como intención de mover el monitor.
- El asa tiene un área táctil mayor y tooltip; el umbral de arrastre sube a
  10 px.
- Versión 0.1.11 / versionCode 13.

### Mejorado (notas de la release, 0.1.10)

- El diálogo de actualización quita el enlace "Full Changelog" y el markdown
  básico de las notas; si no hay notas muestra un texto por defecto.
- Versión 0.1.10 / versionCode 12 para validar el auto-update desde 0.1.9.

### Corregido (restauración de sesión Android, 0.1.9)

- La sesión se carga en el primer frame de la UI: en Android `getFilesDir()`
  no está disponible durante `MonitexApp::new()`, por lo que el arranque caía al
  login aunque el archivo se hubiera guardado al iniciar sesión.
- Versión 0.1.9 / versionCode 11.

### Corregido (detección de actualizaciones, 0.1.8)

- La app elige la **versión semver más alta** del listado de releases, no el
  flag `latest` de GitHub: si dos releases se publican en orden inverso, el flag
  puede apuntar a la versión vieja y no avisar.
- Texto de login Android actualizado (la sesión ya persiste).
- Versión 0.1.8 / versionCode 10.

### 0.1.7

- Versión de prueba del instalador Android con `FileProvider` (mismo código que 0.1.6).

### Corregido (instalador Android, 0.1.6/0.1.7)

- El APK se descarga en Rust (con verificación SHA-256) y se entrega al
  instalador vía `FileProvider` + `ACTION_VIEW`; antes `PackageInstaller` fallaba
  en Samsung sin mostrar error.
- Errores visibles con Toast/logcat y en el diálogo de actualización.
- `MonitexFileProvider` declarado en el manifiesto (authority
  `dev.monitex.app.updates`).

### Añadido (versión visible, 0.1.5)

- La pantalla **Cuenta** muestra `Monitex v0.1.5` y el estado de las
  actualizaciones automáticas; el login ya no menciona rutas internas.
- Release 0.1.5 para probar el flujo completo de actualización in-app en Android
  (misma clave estable que 0.1.4).

### Corregido (actualización Android)

- Cada release se firmaba con una clave nueva (keystore generado en cada runner),
  así que Android rechazaba la actualización. Ahora el APK se firma con una
  **clave estable** desde secrets de GitHub
  (`ANDROID_KEYSTORE_BASE64`/`ANDROID_KEYSTORE_PASSWORD`).
- Java: comprueba el permiso de "instalar apps desconocidas" y abre Ajustes si
  falta; registra los errores del instalador en logcat (antes se ignoraban).
- El diálogo de actualización muestra el error si falla.
- Versión 0.1.4; al migrar de claves efímeras hay que desinstalar/instalar una vez.

### Corregido (sesión Android)

- La sesión se guarda en `getFilesDir()/session.json` (sandbox privado de la app)
  y se restaura al abrir; ya no hay que iniciar sesión en cada arranque.

### Añadido / corregido (dashboard: scroll, búsqueda y filtros)

- La lista de monitores usa `h_fill` y hace scroll hasta el final (antes se
  cortaba por una altura máxima fija y dejaba hueco vacío).
- Buscador por nombre/target, filtro por proyecto y checkbox “solo con fallos”;
  las secciones se auto-expanden y muestran el contador filtrado.
- Incidentes recientes dentro del mismo scroll.
- Versión 0.1.3 para probar el auto-update desde 0.1.2.

### Añadido (detalle de monitor con estadísticas)

- API `GET /monitors/{id}/stats`: uptime 24 h/7 d/30 d, chequeos 24 h,
  latencia media/p95/mín/máx e incidentes 30 d calculados desde los chequeos.
- Detalle rediseñado: tarjetas de estadísticas, resumen textual de latencia,
  gráfica, incidentes con contador y tabla de chequeos con cabeceras.
- Badge de estado más claro: `OK` / `fallo N/M` (aún sin incidencia) / `CAÍDO`.
- Responsive: tarjetas en fila en escritorio y 2 columnas en móvil.
- Accesibilidad: texto para todos los estados, resumen de la gráfica y
  etiquetas de columna.
- Versión 0.1.2 para probar el auto-update desde 0.1.1.

### Añadido (actualizaciones desde GitHub)

- Comprobación de `releases/latest` al arrancar (y cada 6 h), comparación
  semver, verificación del SHA-256 del asset y diálogo con novedades y botones
  **Actualizar ahora / Más tarde**.
- Linux: reemplazo del binario/AppImage y relanzado con un script; si la
  carpeta no es escribible (`.deb`/sistema) avisa y no toca nada.
- Windows: descarga del ZIP, helper `.cmd` con rollback que espera al cierre,
  reemplaza el `.exe` y relanza.
- Android: descarga del APK y lanzamiento del instalador del sistema
  (`PackageInstaller`) desde `CpuiActivity`; permiso
  `REQUEST_INSTALL_PACKAGES`.
- CI: job Android en el release y asset `SHA256SUMS`; versión 0.1.1.
- Variable `MONITEX_GITHUB_TOKEN` opcional para repos privados y
  `MONITEX_UPDATE_CURRENT` para pruebas.
- Verificado end-to-end en Linux: descarga del `tar.gz`, digest correcto,
  reemplazo del ejecutable y hash idéntico al binario del release; diálogo real
  contra GitHub validado. Android compila con `PackageInstaller` (instalación
  real pendiente de probar en dispositivo).

### Añadido (QR para 2FA)

- La pantalla Cuenta dibuja un **código QR** de la URI `otpauth://` al
  configurar 2FA (librería `qrcode`, dibujado con canvas de CPUI: fondo blanco
  y zona de silencio para que la cámara lo lea en cualquier tema).
- Se mantiene el secreto y la URI en texto para introducirlo a mano.
- Verificado decodificando la captura con `zbarimg` (URI correcta).
- Captura: `docs/assets/2fa-qr.png`.

### Añadido (seguridad de la cuenta: cambio, recuperación y 2FA)

- API: `forgot-password`, `reset-password`, `security`,
  `change-password/code`, `change-password`, `2fa/setup|enable|disable`.
- Códigos de email de 6 dígitos: hash SHA-256, 15 min, 5 intentos, un uso,
  rate limit de 3 envíos/15 min; se envían al email del usuario por el primer
  canal SMTP activo de la cuenta.
- 2FA TOTP (RFC 6238): secreto cifrado, ventana ±30 s, activación y baja
  verificadas; al cambiar contraseña se invalidan todas las sesiones.
- UI: pantalla **Cuenta** (cambio de contraseña, 2FA, logout) y pantalla de
  **recuperación** desde el login; estado de 2FA visible.
- Migración `0003_auth_codes.sql`; tests de API de los flujos 2FA.
- Pendiente: 2FA también en el login y códigos de recuperación imprimibles.

### Añadido (favicons de los monitores)

- El motor descarga el favicon tras el primer chequeo HTTP OK (raíz y
  `<link rel="icon">`), lo normaliza a PNG 32×32 y lo guarda en la tabla
  `monitor_icons` (migración 0002); reintenta como mucho 1/h si falla.
- `GET /api/v1/monitors/{id}/icon` sirve el PNG (404 si no hay).
- La UI pide los iconos al cargar el dashboard, los cachea y los muestra en la
  tarjeta y en el detalle, con el icono de tipo como respaldo.
- Feature `png` de CPUI habilitada; test de API del endpoint de icono.

### Añadido (eliminar proyectos)

- Botón de papelera en cada cabecera de proyecto del dashboard.
- Si el proyecto está vacío: diálogo de confirmación simple. Si tiene
  monitores: **modal con resumen** (cuántos y cuáles se eliminarán) antes de
  confirmar.
- API: `DELETE /projects/{id}?with_monitors=true` borra el proyecto y sus
  monitores en cascada; sin el parámetro sigue devolviendo 409.
- Cliente/worker: `DeleteProject`; refresco del dashboard tras borrar.
- Test de API para el borrado en cascada.

### Añadido (skeletons de carga)

- Componente `skeleton` con pulso animado (canvas + `muted_foreground`) y
  variantes para tarjeta de monitor, fila de canal, dashboard y detalle.
- Dashboard, canales y detalle muestran skeletons mientras cargan en lugar del
  spinner + "cargando…".
- Modo de captura `MONITEX_SKELETON=1` + `MONITEX_SHOT_FIRST_FRAME=1` para
  fotografiar el estado de carga; capturas en `docs/assets/skeleton-*.png`.

### Corregido (portapapeles en Wayland)

- Ctrl+V abría un destello/pantalla negra en KDE Wayland: el fork de CPUI mapea
  una ventana X11 para el portapapeles y KWin la gestionaba como ventana
  normal. En Wayland ahora se usa `wl-paste`/`wl-copy` (nativo) y **no se crea
  ninguna ventana X11**; el camino X11 queda como respaldo. Requiere el paquete
  `wl-clipboard` (ya instalado en CachyOS/Arch y habitual en KDE/GNOME).

### Añadido (validación en emulador Android)

- `scripts/package-android.sh` acepta `ABI` (arm64-v8a, x86_64, armeabi-v7a)
  con nombres de APK por ABI.
- Feature de desarrollo `android-demo` (login automático y pantalla fija vía
  `MONITEX_DEMO_*`/`MONITEX_DEMO_SCREEN`) para validar pantallas en el
  emulador, donde los taps inyectados no llegan a CPUI.
- Capturas reales de Android (`docs/assets/android-*.png`): login y dashboard
  contra el servidor de pruebas (HTTP, red del emulador).

### Añadido (responsive para móvil)

- Login: ancho y padding adaptativos, selector de modo (Self-hosted / Monitex
  Cloud; Cloud avisa de que llegará en F8) y en Android el servidor ya no
  asume `127.0.0.1` (campo vacío y validación de URL http/https).
- Dashboard en pantallas estrechas: cabecera en dos filas, botones solo-icono
  (con tooltip), tarjetas de monitor compactas (sin columna de latencia) y
  lista más alta.
- Detalle y canales: botones solo-icono y padding reducido; filas de canal
  compactas.
- Formularios con ancho adaptativo; en el de monitor los campos numéricos se
  apilan en vertical en pantallas estrechas.
- Capturas de móvil (`docs/assets/mobile-*.png`).

### Añadido (F6 — APK Android)

- `apps/monitex-mobile`: entrada Android (`android_main` + `cpui::run`),
  `cdylib` con los targets Android.
- `packaging/android/`: manifiesto (NativeActivity `dev.cpui.CpuiActivity`),
  glue Java de CPUI e icono.
- `scripts/package-android.sh`: APK arm64 sin Gradle (cargo-ndk + aapt2 + d8 +
  zipalign + apksigner); firma de depuración.
- Sesión no persistente en Android (se vuelve a entrar) y HTTP en claro
  habilitado para el servidor de pruebas por LAN.

### Añadido (mover monitores arrastrando)

- Cada monitor muestra el icono de su tipo de página (Globe/Server/Zap).
- Cabeceras de proyecto plegables con icono, contador y zona de destino del
  arrastre (`suelta aquí`).
- Arrastrar y soltar un monitor sobre otro proyecto lo mueve
  (`PATCH /monitors/{id}` con `project_id`).
- Si el proyecto de origen se queda sin monitores, aviso + confirmación y
  borrado del proyecto vacío (`DELETE /projects/{id}`, 409 si tiene monitores).
- Cliente/worker: `MoveMonitor` + `delete_project`; tests de API para mover y
  borrar proyectos.

### Añadido (UI: iconos y proyectos colapsables)

- Icono de página y de acción en dashboard, detalle, canales, login y
  formularios (CPUI `IconName`).
- El dashboard agrupa los monitores por proyecto en secciones colapsables
  (plegables/expandibles, contador de monitores, estado recordado en sesión).
- Capturas actualizadas (`docs/assets/f4-*.png`).

### Corregido (portapapeles en Linux/Wayland)

- Ctrl+V no pegaba nada: CPUI 0.1.3 crea su ventana X11 de portapapeles como
  `InputOnly` sin mapear, y KWin/XWayland rechaza `ConvertSelection` desde
  ventanas no mapeadas (devolvía `None`). Se vendoriza CPUI 0.1.3 con un parche
  mínimo (ventana `InputOutput` 1×1 mapeada) en `vendor/cpui`, aplicado vía
  `[patch.crates-io]`. Ver `vendor/cpui/README.md`.

### Añadido (F5.2 — endurecimiento)

- Rate limit de login (5 fallos/minuto por email, `429` + `Retry-After`).
- Rotación de secretos de canal sin recrear: `channels set-secret`
  (`--bot-token` / `--smtp-password`), cifrado en BD.
- Backups automáticos: `scripts/backup.sh` (API de backup de SQLite vía
  `python3`, `PRAGMA integrity_check`, retención 7) + `monitex-backup.service`/
  `.timer` instalados por `deploy/install-user.sh`; verificado en el servidor
  de pruebas (`Result=success`, integridad ok, timer diario 03:15).
- Rate limit de login verificado por LAN (401×5 → 429 + `Retry-After: 60`).
- Runbooks de backup y rotación actualizados; docs de API con el rate limit.

### Añadido (F5.1 — CI de release e iconos)

- Generador de iconos sin dependencias (`scripts/make-icon.py`): PNG 128/256/512,
  `icon-1024.png` e `icon.ico` a partir del motivo del SVG.
- `scripts/package-appimage.sh` (AppDir + appimagetool).
- `scripts/package-linux.sh` instala los iconos PNG en el `.deb` del escritorio.
- Metadatos `cargo-packager` en `monitex-desktop` (nombre, identificador, iconos).
- Workflow `release.yml`: jobs Linux (`deb`/`tar.gz`/`AppImage`) y Windows
  (ZIP + NSIS con `cargo-packager`) que publican al tag `v*`.

### Añadido (F5 — empaquetado y despliegue)

- `scripts/package-linux.sh`: release + `tar.gz` y `.deb` (en Debian/Ubuntu).
- `deploy/install-user.sh` + `deploy/monitex-user.service`: instalación como
  servicio systemd de usuario, sin root, con env y clave maestra autogenerada.
- Unidades systemd corregidas (`ExecStart ... run`) y Dockerfile con `run`.
- Servidor desplegado en `192.168.100.31` (Ubuntu 22.04) como servicio de
  usuario con linger; API accesible en la LAN y motor chequeando.
- `dist/monitex-server_0.1.0_amd64.deb` generado en el host Ubuntu (glibc
  compatible) y `dist/monitex-linux-0.1.0-x86_64.tar.gz` local.
- UI verificada contra el servidor remoto (captura `docs/assets/f5-remoto.png`).
- Guía de empaquetado con aviso de glibc y pendientes (AppImage/desktop deb en
  CI, Windows/Android en F6).

### Añadido (F4.1 — formularios en la UI)

- Alta de proyectos y monitores desde la app, incluyendo selección de canales
  de alerta al crear el monitor.
- Edición de monitor (nombre, intervalo, timeout, reintentos, activo) y borrado
  con confirmación en dos pasos.
- Alta de canales Telegram/SMTP desde la app; probar, activar/pausar y borrar
  canales (API `PATCH/DELETE /channels/{id}`).
- API: `channel_ids` al crear monitor; cliente HTTP con `set_channel_enabled` y
  `delete_channel`; 12 tests de API.

### Añadido (F4 — app de escritorio)

- `monitex-client`: cliente HTTP tipado sobre los DTOs compartidos.
- `monitex-ui`: UI CPUI con login, dashboard (semáforos, latencia, incidentes),
  detalle de monitor (pausar, gráfica, chequeos) y canales (probar envío).
- Hilo HTTP con runtime Tokio + `Waker` de CPUI: la UI nunca se bloquea y se
  refresca sola cada 30 s; token inválido vuelve al login.
- Sesión persistida en `~/.config/monitex/session.json` (0600).
- `monitex-desktop` reducido a abrir la ventana con la UI compartida.
- Herramienta de capturas deterministas con el render offscreen de CPUI.
- 87 tests; capturas reales del dashboard, detalle, canales y login.

### Añadido (F3 — API, auth y cuotas)

- `monitex-api` (nuevo): `/api/v1` con axum: health, login/logout/me,
  plan, summary, proyectos, monitores (CRUD + checks + incidentes + canales),
  incidentes y canales (crear/test/asociar).
- Auth: contraseñas argon2id, tokens opacos de 32 bytes guardados como
  SHA-256, sesiones de 30 días y revocación en logout.
- Cuotas por plan validadas en servidor con `402 plan_limit` y detalle
  (`limit`, `allowed`, `current`); `account_id` obligatorio en toda consulta.
- DTOs compartidos en `monitex-core::api_types` (los usará la UI en F4).
- CLI: `users add/list/set-password`, `accounts show/set-plan`, `--bind`;
  `run` ahora sirve el motor + outbox + API.
- 84 tests; e2e con curl: login, CRUD, canal Telegram mock, cuota 402 y
  revocación de token.

### Añadido (F2 — alertas reales)

- Canales `telegram` y `email` (SMTP con STARTTLS/implícito/sin TLS), con
  validación de configuración y secretos cifrados con XChaCha20-Poly1305.
- `monitex-notify`: cifrado de secretos (clave maestra en env o `secrets.key`
  0600), adaptadores Telegram (maneja 429 `retry_after`) y SMTP (`lettre`).
- Outbox persistente con backoff (30 s → 30 min, máx. 10 intentos), descarte
  de errores permanentes y worker que envía en segundo plano.
- Recordatorios de caída cada 60 minutos mientras el incidente sigue abierto.
- Renderizado de mensajes de alerta (caída, recuperación, recordatorio,
  prueba) en `monitex-core`.
- CLI: `channels add-telegram/add-email/list/test/link/enable/disable`,
  `outbox drain/list`; `check` y `run` procesan la cola.
- 74 tests en total; e2e verificado con un mock de la Bot API de Telegram.

### Añadido (F1 — motor de chequeos)

- `monitex-core`: dominio completo (IDs tipados, monitores, planes, incidentes,
  uptime, reloj inyectable, puertos `Store`).
- `monitex-store`: adaptador SQLite con migraciones embebidas, modelo
  multi-tenant y planes semilla.
- `monitex-engine`: probes HTTP/TCP, máquina de incidentes, scheduler con
  jitter y concurrencia limitada, modo `check` y `run`.
- `monitex-server`: CLI (`db`, `projects`, `monitors`, `check`, `run`,
  `health`) con validación contra el plan.
- 38 tests (dominio, store, probes y motor) y salida e2e verificada contra
  `https://example.com` y un monitor caído.

### Añadido (F0 — base del proyecto)

- Workspace Cargo (edición 2024, Rust 1.89+) con `monitex-core` y
  `monitex-desktop`.
- Marca centralizada en `branding.toml` y generada en build time
  (`monitex_core::BRANDING`).
- Ventana mínima con CPUI: esbozo del asistente "todo en uno" vs
  "Monitex Cloud".
- Documentación: arquitectura, modelo de datos, motor, notificaciones, planes,
  seguridad, 4 ADRs, guías y runbooks.
- Plantillas de colaboración: CI, PR/issue templates, dependabot,
  CONTRIBUTING, SECURITY, código de conducta.
- Despliegue: unidad systemd, Dockerfile y docker-compose (binario de servidor
  a partir de F3).

### Notas

- Nombre y logo provisionales: ver `docs/guides/renombrar.md`.
