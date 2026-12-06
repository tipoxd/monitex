# assets/branding

Assets de marca **provisionales** (nombre y logo se cambian en F5).

| Archivo | Uso |
|---|---|
| `logo.svg` | Logo sobre fondo claro |
| `logo-dark.svg` | Logo sobre fondo oscuro |
| `icon-1024.png` | Pendiente (F5): fuente para iconos de instaladores |
| `icon.ico`, `icon.icns`, pngs 128/256/512 | Pendiente (F5): los genera `cargo xtask icons` |

Reglas:

- No incrustar el nombre del producto en el logo (facilita rebautizar).
- Todo asset nuevo debe ser reemplazable sin tocar código: el código solo
  conoce rutas declaradas en `branding.toml`.
- Licencia de los assets: los de este repo son Apache-2.0 como el resto del
  proyecto, salvo que se indique otra cosa.
