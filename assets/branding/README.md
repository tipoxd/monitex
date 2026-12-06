# assets/branding

Assets de marca **provisionales** (nombre y logo se cambian en F5).

| Archivo | Uso |
|---|---|
| `logo.svg` | Logo sobre fondo claro |
| `logo-dark.svg` | Logo sobre fondo oscuro |
| `icon-1024.png` | Fuente para iconos de instaladores (generado por `scripts/make-icon.py`) |
| `icons/{128,256,512}.png` | Iconos para `.deb`/AppImage |
| `icon.ico` | Icono de Windows (PNG embebido, 256 px) |
| `icon.icns` | Pendiente (macOS, F5.2) |

Reglas:

- No incrustar el nombre del producto en el logo (facilita rebautizar).
- Todo asset nuevo debe ser reemplazable sin tocar código: el código solo
  conoce rutas declaradas en `branding.toml`.
- Licencia de los assets: los de este repo son Apache-2.0 como el resto del
  proyecto, salvo que se indique otra cosa.
