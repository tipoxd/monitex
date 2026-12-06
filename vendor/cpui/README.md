# cpui (fork local de Monitex)

Copiado de `cpui 0.1.3` (Apache-2.0, autor original DEEIX AI) desde crates.io.

## Parche aplicado

`src/platform/linux.rs`: el portapapeles usa ahora `wl-paste`/`wl-copy`
(wl-clipboard) cuando `WAYLAND_DISPLAY` está definido. Motivos: (1) la ventana
X11 que usaba CPUI (`InputOnly` sin mapear) no era aceptada por KWin; mapearla
como `InputOutput` normal arreglaba el pegado pero KWin la trataba como ventana
gestionada y aparecía un destello/pantalla negra al pulsar Ctrl+V. (2) El camino
X11 queda como respaldo (mapeado 1×1) para sesiones X11 o sin wl-clipboard.

Requisito en Wayland: paquete `wl-clipboard` (`wl-copy`/`wl-paste`).

## Mantenimiento

- Actualizar CPUI = copiar de nuevo el crate y reaplicar este parche (buscar
  `PARCHE MONITEX` en `src/platform/linux.rs`).
- Reportado como comportamiento de CPUI 0.1.3; si una versión futura lo
  corrige, eliminar `vendor/` y el `[patch.crates-io]`.
- Licencia: Apache-2.0; se conservan `LICENSE` y `NOTICE` originales.
