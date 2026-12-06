# Actualizaciones desde GitHub

La app comprueba `https://api.github.com/repos/tipoxd/monitex/releases/latest`
al arrancar (y cada 6 h). Si `tag_name` es mayor que la versión local, muestra un
diálogo con las novedades y los botones **Actualizar ahora** / **Más tarde**.
No bloquea la UI: la consulta y la descarga van en el hilo `worker`.

## Verificación

- Se descarga el asset de la plataforma y se verifica su **SHA-256** contra el
  `digest` que publica la API de GitHub; si no coincide, no se instala.
- El release publica además un asset `SHA256SUMS` para verificación manual.
- Solo HTTPS. `MONITEX_GITHUB_TOKEN` es opcional (repos privados); no se
  embebe ningún token en la app.

## Por plataforma

| Plataforma | Asset | Qué hace |
|---|---|---|
| Linux (AppImage) | `monitex-*.AppImage` | Reemplaza el AppImage (si la carpeta es escribible) y relanza |
| Linux (tar.gz) | `monitex-linux-*.tar.gz` | Extrae `bin/monitex`, reemplaza el ejecutable y relanza |
| Linux (.deb) | — | No se toca: avisa de que hay que actualizar con el gestor de paquetes |
| Windows | `monitex-windows-*.zip` | Extrae `monitex.exe`; un `.cmd` espera al cierre, reemplaza con rollback (`copy`, fallback) y relanza |
| Android | `monitex-android-arm64.apk` | `CpuiActivity` descarga el APK y lo instala con `PackageInstaller`; el sistema pide confirmación |

### Firma Android (importante)

Los APK deben firmarse **siempre con la misma clave** o Android rechaza la
actualización (`INSTALL_FAILED_UPDATE_INCOMPATIBLE`). En CI se usa una clave
estable guardada en los secrets del repositorio:

- `ANDROID_KEYSTORE_BASE64`: keystore en base64.
- `ANDROID_KEYSTORE_PASSWORD`: contraseña del keystore.
- `ANDROID_KEY_ALIAS` (opcional): alias, por defecto `monitex`.

Genera el keystore una vez y **guárdalo con su contraseña**; si se pierde no se
podrán publicar actualizaciones compatibles. El archivo local de referencia está
en `dist/android-signing/` (no se versiona).

Al migrar desde builds firmados con claves efímeras hay que **desinstalar e
instalar una vez** el APK firmado con la clave estable; a partir de ahí las
actualizaciones in-app funcionan.

Notas:

- Android usa `FileProvider` + `ACTION_VIEW` (más compatible que
  `PackageInstaller` en Samsung) y descarga el APK desde Rust verificando el
  SHA-256 antes de entregarlo al instalador; los errores se muestran con Toast
  y en el diálogo.
- En Android el sistema **siempre** muestra el diálogo de instalación; no existe
  instalación silenciosa para APK sideloaded. Requiere permitir “instalar apps
  desconocidas” para Monitex (`REQUEST_INSTALL_PACKAGES`).
- Los paquetes instalados por el sistema (`.deb`, Program Files) no se
  autosobrescriben; se avisa y se enlaza a la release.
- Al actualizar en escritorio la app se cierra y se relanza sola (el helper
  espera al cierre para poder reemplazar el ejecutable).
