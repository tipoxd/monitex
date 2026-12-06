# cpui (fork local de Monitex)

Copiado de `cpui 0.1.3` (Apache-2.0, autor original DEEIX AI) desde crates.io.

## Parche aplicado

`src/platform/linux.rs`: la ventana X11 que usa para el portapapeles se creaba
como `InputOnly` y **sin mapear**. KWin (KDE Wayland, vía XWayland) rechaza las
peticiones `ConvertSelection` de ventanas no mapeadas, así que Ctrl+V no pegaba
nada en la app (devolvía `None`). El parche crea una ventana `InputOutput` de
1×1 en (-1,-1), mapeada y con `override_redirect`, que no se ve.

## Mantenimiento

- Actualizar CPUI = copiar de nuevo el crate y reaplicar este parche (buscar
  `PARCHE MONITEX` en `src/platform/linux.rs`).
- Reportado como comportamiento de CPUI 0.1.3; si una versión futura lo
  corrige, eliminar `vendor/` y el `[patch.crates-io]`.
- Licencia: Apache-2.0; se conservan `LICENSE` y `NOTICE` originales.
