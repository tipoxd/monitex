# Despliegue

Objetivo: correr `monitex-server` 24/7 y abrir la app de escritorio en Linux
(primera prioridad), luego el resto.

## Ejemplos listos

- **Linux (systemd + Caddy/nginx)**: [`deploy/linux/`](../../deploy/linux/README.md).
- **Windows Server + IIS (ARR + URL Rewrite + NSSM)**: [`deploy/windows-iis/`](../../deploy/windows-iis/README.md).
- **Observabilidad**: [`deploy/observability/`](../../deploy/observability/README.md).

Los ejemplos asumen que el backend escucha en `127.0.0.1:8787` y que el proxy
termina TLS; valida siempre en staging.

## 1. Servidor self-hosted (systemd, Linux)

Preparado para Ubuntu 22.04/Debian 12 (y probado en
`glicht8k@192.168.100.31`).

```bash
# como root
useradd --system --home /var/lib/monitex --shell /usr/sbin/nologin monitex
install -d -o monitex -g monitex -m 0750 /var/lib/monitex /etc/monitex
install -m 0644 deploy/monitex.service /etc/systemd/system/monitex.service
install -m 0640 -o root -g monitex deploy/monitex.env.example /etc/monitex/monitex.env
systemctl daemon-reload && systemctl enable --now monitex
```

`/etc/monitex/monitex.env` (permisos `0640`, dueño root:monitex):

```ini
MONITEX_BIND=127.0.0.1:8787
MONITEX_DB=/var/lib/monitex/monitex.db
MONITEX_SECRET_KEY=<base64 de 32 bytes aleatorios>
MONITEX_LOG=info
```

La app se conecta a `http://<host>:8787` o a través del reverse proxy.

## 2. Reverse proxy con TLS (Caddy)

```caddyfile
monitor.midominio.com {
    reverse_proxy 127.0.0.1:8787
    encode zstd gzip
}
```

Alternativa nginx: `proxy_pass http://127.0.0.1:8787;` + certificado de
`certbot`. Nunca exponer el puerto interno a Internet.

## 3. Docker (alternativa)

```bash
docker compose -f deploy/docker-compose.yml up -d
```

Volumen `monitex-data` para `/data` (SQLite + clave). Ver
`deploy/docker-compose.yml`.

## 4. App de escritorio en Linux

- Instalador `.deb`/AppImage generado por `cargo packager` (F5).
- Para desarrollo en el servidor de pruebas sin pantalla: reenviar X11
  (`ssh -X glicht8k@192.168.100.31` y ejecutar `monitex`); funciona en LAN
  aunque con latencia perceptible, suficiente para revisar la UI.
- La app no necesita el servidor en la misma máquina: Ajustes → URL del
  servidor + token.

## 5. Actualizaciones

1. `git pull` / descargar binario nuevo.
2. `cargo build --release -p monitex-server` (o descargar el artefacto).
3. `systemctl restart monitex`.
4. Migraciones: el binario migra solo al arrancar; antes de actualizar en
   producción, **backup** (ver `runbooks/backup-restore.md`).

## 6. Despliegue en el servidor de pruebas (F5, sin root)

Servidor: `glicht8k@192.168.100.31` (Ubuntu 22.04, Rust instalado por rustup,
sin X11/Wayland). El usuario **no tiene sudo sin contraseña**, así que se usa un
servicio de **systemd de usuario**:

```bash
# en el servidor
mkdir -p ~/.local/bin ~/.config/monitex ~/.local/share/monitex
cp ~/monitex/target/release/monitex-server ~/.local/bin/
# ~/.config/monitex/monitex.env:
#   MONITEX_BIND=0.0.0.0:8787   (LAN de pruebas; en producción loopback+proxy)
#   MONITEX_DB=$HOME/.local/share/monitex/monitex.db
#   MONITEX_SECRET_KEY=<openssl rand -base64 32>
cp deploy/monitex-user.service ~/.config/systemd/user/monitex.service
export XDG_RUNTIME_DIR=/run/user/$(id -u)
systemctl --user daemon-reload
systemctl --user enable --now monitex
curl -s http://127.0.0.1:8787/api/v1/health
```

Detalle importante: sin `loginctl enable-linger` (necesita root) el servicio se
detiene al cerrar la última sesión del usuario. Para producción usar la unidad
del sistema (`deploy/monitex.service`) o pedir `linger` al administrador.

El binario se compila **en el servidor** para que la glibc coincida (ver
[empaquetado.md](empaquetado.md)). La app de escritorio se usa desde el equipo
local apuntando a `http://192.168.100.31:8787` (la UI contra el servidor
remoto está verificada).

Resultado en el servidor de pruebas:

- Servicio `monitex.service` de usuario **active**, con `loginctl enable-linger`
  activado (sobrevive al cierre de sesión SSH).
- API escuchando en `0.0.0.0:8787` (solo LAN de pruebas; sin TLS).
- Cuenta `admin@monitex.lan` creada (contraseña fuera del repositorio).
- Motor comprobando `https://example.com` (último chequeo OK, ~533 ms).

## 7. Endurecimiento (F5.2)

- **Rate limit de login**: 5 fallos por minuto y por email → `429` con
  `Retry-After` (en memoria; para cloud multi-instancia iría a Redis/BD).
- **Rotación de secretos de canal**:
  ```bash
  monitex-server --db ./monitex.db channels set-secret 1 --bot-token "123456:NUEVO"
  monitex-server --db ./monitex.db channels set-secret 2 --smtp-password "nueva"
  monitex-server --db ./monitex.db channels test 1
  ```
- **Backups automáticos**: `scripts/backup.sh` (API de backup de SQLite desde
  Python + `PRAGMA integrity_check` + retención 7) y unidades de usuario
  `monitex-backup.service`/`.timer` (diario 03:15). `deploy/install-user.sh`
  ya las instala y activa. **Requiere `python3`** (no el CLI `sqlite3`).

Verificado en el servidor de pruebas: 5 logins fallidos seguidos →
`429` con `Retry-After: 60`; `systemctl --user start monitex-backup` →
`Result=success`, backup con `integrity_check = ok` y timer programado.
- TLS/reverse proxy: pendiente para producción (Caddy/nginx + dominio; el
  servidor de pruebas es solo LAN sin TLS).

## 8. Empaquetado

`scripts/package-linux.sh` genera tar.gz y (en Debian/Ubuntu) `.deb`.
Ver [empaquetado.md](empaquetado.md). Windows/Android en F6.
