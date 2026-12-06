# Empaquetado y distribución Linux

Objetivo: entregar Monitex como binarios/paquetes instalables. Estado en F5:
`tar.gz` y `.deb`; AppImage/Windows/Android quedan para fases posteriores.

## Qué genera

```bash
scripts/package-linux.sh          # binarios release + dist/monitex-linux-<ver>-x86_64.tar.gz
scripts/package-linux.sh --deb    # además .deb (requiere dpkg-deb, o sea Debian/Ubuntu)
```

| Artefacto | Contenido |
|---|---|
| `monitex-linux-<ver>-x86_64.tar.gz` | `bin/monitex-server`, `bin/monitex`, unit systemd, env de ejemplo, README, INSTALL |
| `monitex-server_<ver>_amd64.deb` | binario en `/usr/local/bin`, unit en `/lib/systemd/system`, env de ejemplo en `/etc/monitex` |
| `monitex-desktop_<ver>_amd64.deb` | binario en `/usr/bin/monitex`, icono SVG y `.desktop` |

## CI de release (F5.1)

`.github/workflows/release.yml` se dispara con un tag `v*` (o a mano):

1. **Linux (ubuntu-22.04)**: instala libs de compilación, `cargo build --release`,
   genera `.deb` + `.tar.gz` (`scripts/package-linux.sh --deb`) y una AppImage
   (`scripts/package-appimage.sh`).
2. **Windows (windows-latest)**: compila `.exe`, intenta instalador NSIS con
   `cargo-packager` (si falla, no rompe el release) y genera un ZIP portable.
3. **Release**: publica los artefactos en la GitHub Release del tag.

```bash
git tag v0.1.0
git push origin main --tags
```

Los artefactos quedan también en *Actions → Release → Artifacts* durante 90
días, incluso sin tag (workflow_dispatch).

## Aviso de glibc (importante)

Un binario enlazado contra una glibc más nueva **no arranca** en una distro con
glibc más vieja (típico: compilar en Arch/CachyOS glibc 2.41 y ejecutar en
Ubuntu 22.04 glibc 2.35 → `GLIBC_x.xx not found`).

Regla: **los paquetes para una distro se generan en un host de esa distro**
(idealmente CI con runners Ubuntu, Debian, Fedora…). El tarball local sirve
para la máquina donde se compiló y para distros iguales o más nuevas.

En F5 el `.deb` del servidor se generó en el propio servidor de pruebas
(Ubuntu 22.04) y se trajo a `dist/`.

## Instalar el .deb del servidor

```bash
sudo dpkg -i monitex-server_0.1.0_amd64.deb
sudo systemctl edit monitex     # o edita /etc/monitex/monitex.env
sudo systemctl enable --now monitex
curl -s http://127.0.0.1:8787/api/v1/health
```

Sin root (servidor de pruebas): usa `deploy/monitex-user.service` como servicio
de usuario (`~/.config/systemd/user/`) con el binario en `~/.local/bin` y el env
en `~/.config/monitex/monitex.env`.

## Instalar la app de escritorio

```bash
sudo dpkg -i monitex-desktop_0.1.0_amd64.deb
monitex
```

Requiere X11/Wayland y las librerías de escritorio habituales (ver
`docs/guides/deployment.md`). La app se conecta a la URL que indiques en el
login; no necesita el servidor en la misma máquina.

## Resultado en F5

| Artefacto | Dónde se generó | Verificación |
|---|---|---|
| `dist/monitex-linux-0.1.0-x86_64.tar.gz` | máquina local (CachyOS) | arranca en la misma máquina; glibc propia |
| `dist/monitex-server_0.1.0_amd64.deb` | servidor de pruebas (Ubuntu 22.04) | `dpkg-deb -I` OK y binario extraído ejecuta `--version` |
| Servicio systemd | servidor de pruebas | `systemctl --user is-active` = active; `GET /api/v1/health` OK desde la LAN |
| UI contra servidor remoto | máquina local → `192.168.100.31:8787` | dashboard con monitor real (`docs/assets/f5-remoto.png`) |

El `.deb` del **escritorio** no se pudo generar aquí porque el binario local
requiere glibc 2.39+ y el host Ubuntu tiene 2.35 (y en el servidor no hay
librerías de desarrollo X11/Wayland para compilarlo). Se resuelve en CI con un
runner Ubuntu 22.04.

## Iconos

`scripts/make-icon.py` genera `assets/branding/icon-1024.png`, los PNG 128/256/512
y `icon.ico` desde el mismo motivo del SVG (sin dependencias). Se usan en los
`.deb`, la AppImage y el instalador de Windows.

## Android (F6, experimental)

APK arm64 generado **sin Gradle**: `scripts/package-android.sh` usa
`cargo-ndk` + `aapt2` + `d8` + `zipalign` + `apksigner` del SDK. Necesita:

```bash
# JDK 21 y SDK/NDK (una vez)
#   ~/Android/jdk21, ~/Android/Sdk
#   sdkmanager "platform-tools" "platforms;android-34" "build-tools;34.0.0" \
#              "ndk;27.0.12077973"
#   rustup target add aarch64-linux-android
#   cargo install cargo-ndk --locked

scripts/package-android.sh
# → dist/monitex-android-arm64.apk (firmado con keystore de depuración)
```

Detalles:

- Entrada: `apps/monitex-mobile` (`cdylib`) exporta `android_main` y usa
  `cpui::run`; la actividad es `dev.cpui.CpuiActivity` (NativeActivity con IME).
- `packaging/android/`: manifiesto, glue Java de CPUI y recurso del icono.
- El APK permite HTTP en claro (`usesCleartextTraffic`) para probar contra el
  servidor de pruebas por LAN; en producción usar HTTPS.
- En Android no se persiste la sesión (se vuelve a entrar) y `arm64-v8a` es la
  única ABI empaquetada (Samsung A72 y prácticamente todos los móviles actuales).
- Firma de depuración: Android avisará de "app desconocida" y Play Protect;
  es normal al instalar por APK.

### Validar en el emulador (sin móvil)

```bash
# AVD ligero (API 30, x86_64) con el emulador y la imagen del SDK:
#   sdkmanager "emulator" "system-images;android-30;default;x86_64"
#   avdmanager create avd -n monitex -k "system-images;android-30;default;x86_64" -d pixel_2
emulator -avd monitex -no-window -no-audio -no-boot-anim -gpu swiftshader_indirect &
adb wait-for-device
ABI=x86_64 scripts/package-android.sh   # el emulador x86_64 no instala arm64
adb install -r dist/monitex-android-x86_64.apk
adb shell am start -n dev.monitex.app/dev.cpui.CpuiActivity
adb exec-out screencap -p > captura.png
```

Ojo: CPUI (winit NativeActivity) **no recibe los taps inyectados** por `adb
shell input` en el emulador (probado también con una app mínimo de CPUI), así
que para validar pantallas se compila con la feature de desarrollo
`android-demo` (login automático desde `MONITEX_DEMO_*` y pantalla
`MONITEX_DEMO_SCREEN`):

```bash
MONITEX_ANDROID_DEMO=1 ABI=x86_64 \
MONITEX_DEMO_SERVER=http://192.168.100.31:8787 \
MONITEX_DEMO_EMAIL=admin@example.com MONITEX_DEMO_PASSWORD=clave-de-ejemplo \
scripts/package-android.sh
```

Capturas validadas en emulador: `docs/assets/android-login.png` y
`docs/assets/android-dashboard.png`. La app así **no** se distribuye (feature
solo para validación).

## Pendiente

- **AppImage**: necesita binario portable (build en distro vieja o con
  `cargo-zigbuild`/musl) + `appimagetool`. Documentado como F5.1.
- **Windows**: `cargo-packager` en runner Windows (NSIS/MSI). F6.
- **Android/iOS**: F6/F7 (CPUI + Gradle/Xcode).
- **Firma**: los artefactos no están firmados (SmartScreen/Gatekeeper avisarán).
- **macOS**: `.dmg` con `cargo-packager` en runner macOS (F5.2).
- **Primera ejecución del workflow**: validar el YAML en el repo real y ajustar
  nombres de artefactos/NSIS si hiciera falta.
- **Android en CI**: job con SDK/NDK (por ahora el APK se genera en local) y
  `arm64-v8a` + `armeabi-v7a`; probar en dispositivo real y ver qué falla.
