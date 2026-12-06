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

## Pendiente

- **AppImage**: necesita binario portable (build en distro vieja o con
  `cargo-zigbuild`/musl) + `appimagetool`. Documentado como F5.1.
- **Windows**: `cargo-packager` en runner Windows (NSIS/MSI). F6.
- **Android/iOS**: F6/F7 (CPUI + Gradle/Xcode).
- **CI de release**: matriz Ubuntu/Windows/macOS con `cargo-packager` y firma.
