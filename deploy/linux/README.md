# Despliegue de Monitex en un VPS Linux

Guía de referencia para instalar **Monitex** (servidor `monitex-server`) en un
VPS Linux con **systemd de sistema** y publicarlo por HTTPS con **Caddy**
(recomendado) o **nginx + certbot**.

- Distribuciones objetivo: **Ubuntu 22.04/24.04 LTS** y **Debian 12/13**.
- Arquitectura: **x86_64** (los artefactos oficiales actuales son x86_64).
- La API escucha **solo en `127.0.0.1:8787`**; el reverse proxy termina TLS.
- Datos en `/var/lib/monitex` (SQLite en modo WAL), configuración en
  `/etc/monitex/monitex.env`, clave maestra en
  `/var/lib/monitex/secrets.key`.
- Métricas Prometheus **opcionales** en `127.0.0.1:9100`.

> Ejemplo de referencia: valida los pasos en un entorno de staging antes de
> tocar producción. No publiques nunca los puertos **8787** ni **9100**.

## Contenido de este directorio

| Archivo | Para qué sirve |
|---|---|
| [`install-monitex.sh`](install-monitex.sh) | Instalador idempotente (root): descarga, crea usuario/dirs, configura, inicializa BD y arranca systemd. |
| [`monitex.service`](monitex.service) | Unit de systemd de sistema con hardening. |
| [`Caddyfile`](Caddyfile) | Reverse proxy con TLS automático (recomendado). |
| [`nginx.conf`](nginx.conf) | Alternativa con nginx + certificados de certbot. |
| `README.md` | Este documento. |

## Arquitectura

```text
Internet
   │  80/tcp (redirect + ACME) y 443/tcp (TLS)
   ▼
Caddy o nginx  ── proxy_pass / reverse_proxy ──►  127.0.0.1:8787
                                                       │
                                                       ├─ monitex-server (systemd, User=monitex)
                                                       ├─ SQLite WAL: /var/lib/monitex/monitex.db
                                                       └─ secretos:   /var/lib/monitex/secrets.key

Prometheus local (opcional) ── scrape ──► 127.0.0.1:9100
```

Decisiones:

- **Servicio de sistema** (`/etc/systemd/system`, no `systemctl --user`): sobrevive
  al cierre de sesión SSH y arranca con la máquina.
- **Usuario de sistema `monitex`** sin shell ni home real; el proceso no corre
  como root.
- **Solo loopback**: el backend no es accesible desde Internet aunque el
  firewall falle. El proxy es el único expuesto.
- **SQLite + WAL**: no copies el `.db` en caliente con `cp`; usa el script de
  backup (API de backup de SQLite).

## 1. DNS y red

### DNS

Crea en tu proveedor de DNS:

| Tipo | Nombre | Valor |
|---|---|---|
| `A` | `api.tudominio.com` | IPv4 pública del VPS |
| `AAAA` (si tienes IPv6) | `api.tudominio.com` | IPv6 pública del VPS |

Comprueba la propagación antes de pedir el certificado:

```bash
dig +short A api.tudominio.com
dig +short AAAA api.tudominio.com
# si no tienes dig: sudo apt-get install -y dnsutils
```

El dominio debe resolver a la IP del VPS; si no, Let's Encrypt no podrá validar
el certificado y Caddy/nginx fallarán.

### Puertos y firewall

Abre **solo** `80/tcp` y `443/tcp`:

```bash
sudo ufw default deny incoming
sudo ufw default allow outgoing
# ¡Confirma que SSH está permitido ANTES de activar UFW!
sudo ufw allow OpenSSH
sudo ufw allow 80/tcp
sudo ufw allow 443/tcp
sudo ufw enable
sudo ufw status verbose
```

- **NO abras 8787 ni 9100.** El backend y las métricas viven en loopback.
- Si tu proveedor tiene *security groups* o firewall de panel, aplica lo mismo
  allí: 80/443 entrantes, nada más. No confíes solo en UFW.
- Caddy necesita 80/443 libres; si hay otro nginx/apache escuchando, páralo
  antes (`sudo systemctl disable --now nginx`).

Comprobación de que Monitex no se expone:

```bash
sudo ss -ltnp | grep -E ':(8787|9100)\b'
# Debe mostrar 127.0.0.1:8787 (y 127.0.0.1:9100 si activas métricas),
# NUNCA 0.0.0.0:8787 ni [::]:8787.
```

## 2. Dependencias

```bash
sudo apt-get update
sudo apt-get install -y curl tar ca-certificates python3
# Opcional, para inspeccionar la BD a mano:
sudo apt-get install -y sqlite3
```

`python3` es necesario para generar la clave maestra y para
[`scripts/backup.sh`](../../scripts/backup.sh) (usa la API de backup de SQLite;
no requiere el CLI `sqlite3`).

Para el proxy:

```bash
# Opción A (recomendada): Caddy
# Opción B: nginx + certbot
sudo apt-get install -y nginx certbot
```

Si el binario descargado no arranca por `GLIBC_... not found`, el artefacto se
compiló contra una glibc más nueva que la de tu distro. Soluciones: usar el
`.deb` del servidor generado para tu distro, compilar desde fuente en el VPS
(ver [`docs/guides/empaquetado.md`](../../docs/guides/empaquetado.md)) o usar
una distro más nueva.

## 3. Instalación con el script (recomendada)

Desde una copia del repositorio:

```bash
git clone https://github.com/tipoxd/monitex.git
cd monitex
sudo deploy/linux/install-monitex.sh
```

El script (root) hace lo siguiente, de forma idempotente:

1. Descarga la última release, verifica el `SHA256SUMS` si está disponible y
   extrae `monitex-<ver>/bin/monitex-server`.
2. Instala `/usr/local/bin/monitex-server` (`0755`, root:root).
3. Crea el grupo/usuario de sistema `monitex` (sin shell, sin home real).
4. Crea `/var/lib/monitex` (`0700 monitex`) y `/etc/monitex` (`0750 root:monitex`).
5. Crea `/etc/monitex/monitex.env` **solo si no existe** (`MONITEX_BIND=127.0.0.1:8787`,
   `MONITEX_DB=...`, `MONITEX_SECRET_KEY_FILE=...`, `MONITEX_LOG=info`, métricas
   comentadas) con permisos `0640 root:monitex`.
6. Genera `/var/lib/monitex/secrets.key` (`0600 monitex`) solo si no existe (o
   está vacía). **No la sobreescribe**: guárdala en el backup.
7. Inicializa la BD y aplica migraciones (`monitex-server db init`).
8. Si defines credenciales de admin, crea el usuario una sola vez.
9. Instala `monitex.service`, hace `daemon-reload`, `enable` y arranca.
10. Comprueba `GET /api/v1/health` en loopback e imprime los pasos siguientes
    (DNS/TLS).

### Crear el admin sin dejar la contraseña en el historial

El script acepta `MONITEX_ADMIN_EMAIL` y `MONITEX_ADMIN_PASSWORD`. Para no
escribir la contraseña en el historial del shell, léela con `read` y pásala por
entorno:

```bash
read -rsp 'Contraseña para admin@tudominio.com: ' MONITEX_ADMIN_PASSWORD; echo
sudo MONITEX_ADMIN_EMAIL='admin@tudominio.com' \
     MONITEX_ADMIN_PASSWORD="$MONITEX_ADMIN_PASSWORD" \
     deploy/linux/install-monitex.sh
unset MONITEX_ADMIN_PASSWORD
```

Si no defines admin, créalo después (sección 4.4). **Nunca** pases la contraseña
como argumento visible (`--password=...`) ni la guardes en el repositorio.

### Variables opcionales del instalador

| Variable | Efecto |
|---|---|
| `MONITEX_ADMIN_EMAIL` / `MONITEX_ADMIN_PASSWORD` | Crea el admin inicial (rol `owner`). |
| `MONITEX_VERSION=0.1.17` | Fuerza una versión concreta. |
| `MONITEX_TARBALL_URL=https://...tar.gz` | URL exacta del artefacto. |
| `MONITEX_RELEASE_REPO=tipoxd/monitex` | Repo de GitHub a consultar. |
| `MONITEX_SKIP_START=1` | Instala y habilita, pero no arranca. |

Nota sobre nombres de artefacto: el proyecto documenta el alias
`.../releases/latest/download/monitex-linux-x86_64.tar.gz`, pero las releases
actuales publican el nombre **con versión**
(`monitex-linux-<ver>-x86_64.tar.gz`). El script intenta primero el alias y,
si no existe, resuelve la última versión desde GitHub y descarga el asset
versionado. También hay `.deb` del servidor (`monitex-server_<ver>_amd64.deb`).

## 4. Instalación manual paso a paso

Equivalente a lo que hace el script, por si prefieres controlar cada paso.

### 4.1. Usuario y directorios

```bash
sudo groupadd --system monitex 2>/dev/null || true
sudo useradd --system --gid monitex --home-dir /var/lib/monitex \
  --no-create-home --shell /usr/sbin/nologin \
  --comment "Monitex service" monitex 2>/dev/null || true

sudo install -d -o monitex -g monitex -m 0700 /var/lib/monitex
sudo install -d -o root    -g monitex -m 0750 /etc/monitex
```

### 4.2. Descargar e instalar el binario

```bash
VERSION="$(curl -fsSL https://api.github.com/repos/tipoxd/monitex/releases/latest \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["tag_name"].lstrip("v"))')"
echo "última versión: $VERSION"

curl -fL --retry 3 -o "/tmp/monitex-${VERSION}.tar.gz" \
  "https://github.com/tipoxd/monitex/releases/download/v${VERSION}/monitex-linux-${VERSION}-x86_64.tar.gz"

tar -xzf "/tmp/monitex-${VERSION}.tar.gz" -C /tmp
sudo install -m 0755 "/tmp/monitex-${VERSION}/bin/monitex-server" /usr/local/bin/monitex-server
/usr/local/bin/monitex-server --version
```

Alternativa `.deb` (instala binario, unit y env de ejemplo; **no** crea
usuario, directorios ni BD):

```bash
curl -fLO "https://github.com/tipoxd/monitex/releases/download/v${VERSION}/monitex-server_${VERSION}_amd64.deb"
sudo dpkg -i "monitex-server_${VERSION}_amd64.deb"
```

### 4.3. Configuración y clave maestra

```bash
sudo tee /etc/monitex/monitex.env >/dev/null <<'EOF'
MONITEX_BIND=127.0.0.1:8787
MONITEX_DB=/var/lib/monitex/monitex.db
MONITEX_SECRET_KEY_FILE=/var/lib/monitex/secrets.key
MONITEX_LOG=info

# Métricas Prometheus (opcionales, solo loopback)
#MONITEX_METRICS_ENABLED=true
#MONITEX_METRICS_BIND=127.0.0.1:9100
#MONITEX_METRICS_CACHE_MS=15000
EOF
sudo chown root:monitex /etc/monitex/monitex.env
sudo chmod 0640 /etc/monitex/monitex.env

# Clave maestra de 32 bytes en base64 (solo si no existe).
if [[ ! -s /var/lib/monitex/secrets.key ]]; then
  sudo python3 -c 'import base64,os; print(base64.b64encode(os.urandom(32)).decode())' \
    | sudo tee /var/lib/monitex/secrets.key >/dev/null
  sudo chown monitex:monitex /var/lib/monitex/secrets.key
  sudo chmod 0600 /var/lib/monitex/secrets.key
fi
```

> También puedes usar `MONITEX_SECRET_KEY=<base64>` dentro del env en lugar de
> `MONITEX_SECRET_KEY_FILE`, pero entonces el secreto está en
> `/etc/monitex/monitex.env`. El archivo `secrets.key` separado es más fácil de
> respaldar y rotar. Nunca versiones ninguno de los dos.

### 4.4. Inicializar la BD y crear el admin

`db init` crea la BD si no existe y aplica migraciones; es idempotente y no
borra datos.

```bash
sudo -u monitex /usr/local/bin/monitex-server --db /var/lib/monitex/monitex.db db init
sudo chmod 0600 /var/lib/monitex/monitex.db
```

Crea el primer usuario (mínimo 8 caracteres). La contraseña va por
`MONITEX_PASSWORD`, no por argumento:

```bash
read -rsp 'Contraseña para admin@tudominio.com: ' MONITEX_PASSWORD; echo
sudo -u monitex env MONITEX_PASSWORD="$MONITEX_PASSWORD" \
  /usr/local/bin/monitex-server --db /var/lib/monitex/monitex.db \
  users add --email admin@tudominio.com
unset MONITEX_PASSWORD
```

Puedes listar usuarios con:

```bash
sudo -u monitex /usr/local/bin/monitex-server --db /var/lib/monitex/monitex.db users list
```

### 4.5. Instalar y arrancar el servicio

```bash
sudo install -m 0644 deploy/linux/monitex.service /etc/systemd/system/monitex.service
sudo systemctl daemon-reload
sudo systemctl enable --now monitex
```

Comprueba el estado y los logs:

```bash
systemctl status monitex --no-pager
journalctl -u monitex -f          # en vivo (Ctrl-C para salir)
journalctl -u monitex -b --no-pager
journalctl -u monitex --since '10 min ago' --no-pager
```

Comprobación local:

```bash
curl -fsS http://127.0.0.1:8787/api/v1/health
# {"status":"ok","version":"...","name":"Monitex"}
```

### 4.6. Permisos esperados

| Ruta | Dueño | Modo | Notas |
|---|---|---|---|
| `/usr/local/bin/monitex-server` | `root:root` | `0755` | Binario. |
| `/etc/monitex` | `root:monitex` | `0750` | El grupo puede leer el env. |
| `/etc/monitex/monitex.env` | `root:monitex` | `0640` | Sin secretos en git. |
| `/var/lib/monitex` | `monitex:monitex` | `0700` | Solo el servicio entra. |
| `/var/lib/monitex/monitex.db` | `monitex:monitex` | `0600` | SQLite. |
| `/var/lib/monitex/monitex.db-wal` / `-shm` | `monitex:monitex` | `0600` | WAL de SQLite. |
| `/var/lib/monitex/secrets.key` | `monitex:monitex` | `0600` | **Respaldar siempre.** |

## 5. systemd: unit, hardening y operación

La unit [`monitex.service`](monitex.service) usa:

- `User=monitex`, `Group=monitex`.
- `EnvironmentFile=-/etc/monitex/monitex.env` (opcional; si falta se usan los
  valores por defecto del binario).
- `ExecStart=/usr/local/bin/monitex-server run`.
- `WorkingDirectory=/var/lib/monitex`.
- `Restart=always`, `RestartSec=5`.
- Hardening: `NoNewPrivileges=true`, `PrivateTmp=true`, `PrivateDevices=true`,
  `ProtectSystem=strict`, `ReadWritePaths=/var/lib/monitex`, `ProtectHome=true`,
  `ProtectKernelTunables/Modules/Logs`, `ProtectControlGroups`,
  `ProtectClock`, `ProtectHostname`, `RestrictAddressFamilies=AF_INET AF_INET6
  AF_UNIX`, `RestrictNamespaces`, `RestrictRealtime`, `RestrictSUIDSGID`,
  `LockPersonality`, `MemoryDenyWriteExecute`, `SystemCallArchitectures=native`,
  `CapabilityBoundingSet=` vacío, `UMask=0077`.
- Logs a journal (`SyslogIdentifier=monitex`).

Operación habitual:

```bash
sudo systemctl daemon-reload          # tras editar la unit
sudo systemctl restart monitex        # aplicar cambios de env/binario
sudo systemctl stop monitex
sudo systemctl start monitex
systemctl is-active monitex
sudo systemd-analyze security monitex # ver superficie de exposición
```

> No se usa `StateDirectory=`: los directorios los crea el instalador con los
> permisos exactos (`0700`), y `ReadWritePaths` limita la escritura a
> `/var/lib/monitex`. Si cambias rutas, actualiza a la vez el env, la unit y
> `readWritePaths`.

Ajustes puntuales sin editar la unit:

```bash
sudo systemctl edit monitex   # /etc/systemd/system/monitex.service.d/override.conf
sudo systemctl daemon-reload && sudo systemctl restart monitex
```

## 6. TLS y reverse proxy

Elige **una** opción: Caddy (más simple, certificados automáticos) o nginx +
certbot. No ejecutes ambos en los mismos puertos.

### Opción A: Caddy (recomendada)

Instalación desde el repositorio oficial de Caddy (Debian/Ubuntu):

```bash
sudo apt-get install -y debian-keyring debian-archive-keyring apt-transport-https curl
curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/gpg.key' \
  | sudo gpg --dearmor -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt' \
  | sudo tee /etc/apt/sources.list.d/caddy-stable.list >/dev/null
sudo chmod o+r /usr/share/keyrings/caddy-stable-archive-keyring.gpg /etc/apt/sources.list.d/caddy-stable.list
sudo apt-get update
sudo apt-get install -y caddy
```

Configura el sitio:

```bash
sudo cp /etc/caddy/Caddyfile /etc/caddy/Caddyfile.bak 2>/dev/null || true
sudo cp deploy/linux/Caddyfile /etc/caddy/Caddyfile

# Reemplaza el dominio de ejemplo por el tuyo (en la misma sesión):
TU_DOMINIO="api.ejemplo.com"
sudo sed -i "s/api\.tudominio\.com/${TU_DOMINIO}/g" /etc/caddy/Caddyfile

sudo caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
sudo systemctl reload caddy
journalctl -u caddy -f
```

Caddy solicita el certificado a Let's Encrypt automáticamente
(HTTP-01/TLS-ALPN-01) al aplicar la configuración, y lo renueva solo. Los
certificados se guardan en `/var/lib/caddy`.

El [`Caddyfile`](Caddyfile) de ejemplo:

- `reverse_proxy 127.0.0.1:8787` (añade `X-Forwarded-*` y conserva `Host`).
- `encode gzip`.
- `Strict-Transport-Security` (HSTS), `X-Content-Type-Options: nosniff`,
  `Referrer-Policy: no-referrer` y elimina la cabecera `Server`.
- TLS 1.2+ automático.

### Opción B: nginx + certbot

Primero obtén el certificado con el nginx por defecto (puerto 80), **antes** de
habilitar el sitio con TLS:

```bash
sudo apt-get install -y nginx certbot
sudo systemctl enable --now nginx
sudo mkdir -p /var/www/html

# En la misma sesión: usa TU dominio real en certbot y en el sitio.
TU_DOMINIO="api.ejemplo.com"
sudo certbot certonly --webroot -w /var/www/html -d "${TU_DOMINIO}" \
  --agree-tos -m admin@tudominio.com -n
```

Después instala y adapta el sitio (el `sed` cambia también las rutas
`/etc/letsencrypt/live/...`, que deben coincidir con el certificado emitido):

```bash
sudo cp deploy/linux/nginx.conf /etc/nginx/sites-available/monitex.conf
sudo sed -i "s/api\.tudominio\.com/${TU_DOMINIO}/g" /etc/nginx/sites-available/monitex.conf
sudo ln -sf /etc/nginx/sites-available/monitex.conf /etc/nginx/sites-enabled/monitex.conf
# Opcional: desactiva el sitio por defecto si no lo usas
sudo rm -f /etc/nginx/sites-enabled/default

sudo nginx -t
sudo systemctl reload nginx
journalctl -u nginx -f
```

Si el certificado ya existe y tu dominio real *es* `api.tudominio.com`, puedes
omitir el `sed` y usar el archivo tal cual.

El [`nginx.conf`](nginx.conf) de ejemplo incluye:

- HTTP (80) solo para `/.well-known/acme-challenge/` (renovación webroot) y
  redirección `301` a HTTPS.
- HTTPS (443) con `ssl_certificate`/`ssl_certificate_key` de
  `/etc/letsencrypt/live/api.tudominio.com/` (rutas de certbot; cámbialas si
  usas otro emisor).
- `proxy_pass http://127.0.0.1:8787`, `Host`, `X-Real-IP`,
  `X-Forwarded-For/Proto/Host/Port`, `proxy_http_version 1.1`, timeouts.
- `client_max_body_size 10m`.
- HSTS, `X-Content-Type-Options: nosniff`, `Referrer-Policy`, `server_tokens off`.

Renovación y prueba:

```bash
sudo certbot renew --dry-run
systemctl list-timers | grep -i certbot
```

> El bloque 443 de `nginx.conf` referencia certificados que deben existir para
> que `nginx -t` pase. Por eso certificamos con `certbot certonly` **antes** de
> habilitar el sitio. Si prefieres `certbot --nginx`, hazlo desde una
> configuración HTTP mínima y deja que certbot añada el bloque TLS.

### Comprobación extremo a extremo

```bash
curl -fsS https://api.tudominio.com/api/v1/health
# {"status":"ok","version":"...","name":"Monitex"}

curl -sI https://api.tudominio.com/api/v1/health | grep -iE 'HTTP/|strict-transport|x-content-type'
# HTTP/2 200, Strict-Transport-Security..., X-Content-Type-Options: nosniff
```

Si responde `502`, el proxy está bien pero el backend no: revisa
`systemctl status monitex`, `journalctl -u monitex` y que
`curl http://127.0.0.1:8787/api/v1/health` funcione.

## 7. Actualización y rollback

Las migraciones se aplican **solas al arrancar** el binario nuevo. Haz siempre
backup antes de actualizar.

### Actualizar

```bash
cd ~/monitex    # copia del repo (solo para scripts/backup.sh)

# 1) Parar el servicio
sudo systemctl stop monitex

# 2) Backup de BD + configuración + clave
sudo install -d -m 0700 -o root -g root /var/backups/monitex
sudo MONITEX_DB=/var/lib/monitex/monitex.db \
     MONITEX_BACKUP_DIR=/var/backups/monitex \
     scripts/backup.sh
sudo cp -a /var/lib/monitex/secrets.key "/var/backups/monitex/secrets.key.$(date +%F)"
sudo cp -a /etc/monitex/monitex.env      "/var/backups/monitex/monitex.env.$(date +%F)"

# 3) Descargar la nueva versión
VERSION="$(curl -fsSL https://api.github.com/repos/tipoxd/monitex/releases/latest \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["tag_name"].lstrip("v"))')"
curl -fL --retry 3 -o "/tmp/monitex-${VERSION}.tar.gz" \
  "https://github.com/tipoxd/monitex/releases/download/v${VERSION}/monitex-linux-${VERSION}-x86_64.tar.gz"
tar -xzf "/tmp/monitex-${VERSION}.tar.gz" -C /tmp

# 4) Conservar el binario anterior e instalar el nuevo (mv atómico)
sudo cp -a /usr/local/bin/monitex-server /usr/local/bin/monitex-server.previous
sudo install -m 0755 "/tmp/monitex-${VERSION}/bin/monitex-server" /usr/local/bin/monitex-server.new
sudo mv -f /usr/local/bin/monitex-server.new /usr/local/bin/monitex-server

# 5) Arrancar y verificar
sudo systemctl start monitex
sleep 2
curl -fsS http://127.0.0.1:8787/api/v1/health
journalctl -u monitex -n 30 --no-pager
```

### Rollback

Si el binario nuevo falla o el esquema migró y quieres volver atrás, restaura
**también** la BD del backup (un binario viejo puede no entender un esquema
más nuevo):

```bash
sudo systemctl stop monitex

# Volver al binario anterior
sudo install -m 0755 /usr/local/bin/monitex-server.previous /usr/local/bin/monitex-server

# Restaurar la BD previa: elimina WAL/SHM viejos antes de copiar
sudo rm -f /var/lib/monitex/monitex.db-wal /var/lib/monitex/monitex.db-shm
sudo cp -a /var/backups/monitex/monitex-<STAMP>.db /var/lib/monitex/monitex.db
sudo chown monitex:monitex /var/lib/monitex/monitex.db
sudo chmod 0600 /var/lib/monitex/monitex.db

sudo systemctl start monitex
curl -fsS http://127.0.0.1:8787/api/v1/health
```

Conserva `monitex-server.previous` hasta validar la nueva versión. También
puedes relanzar [`install-monitex.sh`](install-monitex.sh) para reinstalar una
versión (respetará env, BD y clave), pero el flujo de backup anterior es el
seguro.

## 8. Backup y restauración

Lo único imprescindible: **BD SQLite + `secrets.key` + configuración**. Sin la
clave maestra, los secretos de canales (tokens de Telegram, contraseñas SMTP)
quedan ilegibles.

### Script de backup del repositorio

El repo incluye el script de backup existente: `deploy/backup.sh` en
instalaciones/documentación antiguas; en este checkout vive en
[`scripts/backup.sh`](../../scripts/backup.sh) y `deploy/install-user.sh` lo
instala como `monitex-backup`. Usa la API de backup de SQLite desde Python
(consistente con WAL, sin parar el servicio) y verifica
`PRAGMA integrity_check`:

```bash
sudo install -m 0755 scripts/backup.sh /usr/local/bin/monitex-backup
sudo install -d -m 0700 -o root -g root /var/backups/monitex

sudo MONITEX_DB=/var/lib/monitex/monitex.db \
     MONITEX_BACKUP_DIR=/var/backups/monitex \
     /usr/local/bin/monitex-backup
```

Variables: `MONITEX_DB`, `MONITEX_BACKUP_DIR` y `MONITEX_BACKUP_KEEP` (7 copias
por defecto). El script no copia `secrets.key` ni el env; hazlo aparte:

```bash
sudo tar -C / -czpf "/var/backups/monitex/config-$(date +%F).tar.gz" \
  etc/monitex/monitex.env var/lib/monitex/secrets.key
sudo chmod 0600 /var/backups/monitex/config-*.tar.gz
```

> **Nunca** hagas `cp /var/lib/monitex/monitex.db` con el servicio corriendo;
> puedes obtener una copia inconsistente. Usa el script o
> `sqlite3 ... ".backup ..."`.

### Programar con cron

`/etc/cron.d/monitex-backup`:

```cron
SHELL=/bin/bash
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
15 3 * * * root MONITEX_DB=/var/lib/monitex/monitex.db MONITEX_BACKUP_DIR=/var/backups/monitex MONITEX_BACKUP_KEEP=7 /usr/local/bin/monitex-backup >> /var/log/monitex-backup.log 2>&1
```

```bash
sudo chmod 0644 /etc/cron.d/monitex-backup
```

### Programar con systemd timer

Los `deploy/monitex-backup.service` / `.timer` del repo son de **usuario**
(`%h`, `~/.local/bin`). Para servicio de sistema, crea equivalentes:

`/etc/systemd/system/monitex-backup.service`:

```ini
[Unit]
Description=Backup de la base de datos de Monitex

[Service]
Type=oneshot
User=root
Environment=MONITEX_DB=/var/lib/monitex/monitex.db
Environment=MONITEX_BACKUP_DIR=/var/backups/monitex
Environment=MONITEX_BACKUP_KEEP=7
ExecStart=/usr/local/bin/monitex-backup
Nice=10
IOSchedulingClass=best-effort
```

`/etc/systemd/system/monitex-backup.timer`:

```ini
[Unit]
Description=Backup diario de Monitex

[Timer]
OnCalendar=*-*-* 03:15:00
Persistent=true
RandomizedDelaySec=300

[Install]
WantedBy=timers.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now monitex-backup.timer
systemctl list-timers monitex-backup.timer --no-pager
sudo systemctl start monitex-backup.service   # prueba manual
journalctl -u monitex-backup -n 20 --no-pager
```

### Recomendaciones

- Guarda la clave (`secrets.key`) y el env junto al backup, **cifrados** y
  fuera del VPS (3-2-1: copia local, otra máquina, otra ubicación).
  Herramientas: `age`, `restic`, `borg`, `rclone`.
- Prueba una restauración al mes en staging; un backup no probado no es un
  backup. El script ya valida `integrity_check`.
- Retención orientativa: 7 diarios, 4 semanales, 12 mensuales.
- Restauración: para el servicio, restaura `monitex.db` (elimina antes
  `-wal`/`-shm` viejos), `secrets.key` y el env; arranca y comprueba health y
  un canal de notificación.

Más detalle: [`docs/runbooks/backup-restore.md`](../../docs/runbooks/backup-restore.md).

## 9. Métricas Prometheus (opcional)

Desactivadas por defecto. Escuchan en un listener **separado** del público, en
loopback:

```bash
sudoedit /etc/monitex/monitex.env
```

```ini
MONITEX_METRICS_ENABLED=true
MONITEX_METRICS_BIND=127.0.0.1:9100
MONITEX_METRICS_CACHE_MS=15000
```

```bash
sudo systemctl restart monitex
curl -fsS http://127.0.0.1:9100/healthz
curl -fsS http://127.0.0.1:9100/metrics | head
curl -fsS http://127.0.0.1:9100/readyz
```

- **No abras 9100 en el firewall.** Prometheus debe hacer scrape desde el mismo
  VPS (o por túnel/VPN).
- Si el bind no es loopback, Monitex exige `MONITEX_METRICS_TOKEN` o
  `MONITEX_METRICS_TOKEN_FILE` (≥16 caracteres) y falla al arrancar si falta.
  Mantén loopback y evita el token salvo necesidad.
- `/metrics` incluye `monitex_db_size_bytes`, `monitex_db_wal_bytes`,
  `monitex_build_info`, latencias de chequeos, etc.

Scrape local en Prometheus:

```yaml
scrape_configs:
  - job_name: monitex
    metrics_path: /metrics
    static_configs:
      - targets: ["127.0.0.1:9100"]
```

Si Prometheus corre en Docker, `127.0.0.1` del contenedor no es el host; usa
red de host o un túnel, y no publiques 9100.

Más detalle: [`docs/guides/metricas.md`](../../docs/guides/metricas.md).

## 10. Seguridad y hardening

- **Backend solo en loopback** (`MONITEX_BIND=127.0.0.1:8787`) y firewall sin
  8787/9100. Aunque falle el proxy, el backend no está expuesto.
- **Usuario de sistema** `monitex` sin shell/home; el servicio no corre como
  root y la unit vacía `CapabilityBoundingSet` y restringe arquitecturas de syscalls y rutas de escritura.
- **TLS** con Caddy o certbot; fuerza TLS 1.2+; HSTS solo cuando HTTPS funcione
  en todos los subdominios. `includeSubDomains` afecta a todo el dominio.
- **Secretos**: `secrets.key` `0600`, env `0640`, nunca en git ni en el
  historial de shell. Rotación: [`docs/runbooks/rotar-secretos.md`](../../docs/runbooks/rotar-secretos.md).
- **Login**: límite de 5 fallos/min por email con `429`/`Retry-After` en la API.
- **Actualizaciones**: `sudo apt-get update && sudo apt-get upgrade` y revisa
  releases; mantén Caddy/nginx/certbot al día.
- **SSH**: solo claves, `PermitRootLogin no`/`prohibit-password`, fail2ban
  opcional; UFW limitando SSH si aplica.
- **Backups cifrados** fuera del VPS; sin `secrets.key` no hay recuperación de
  canales.
- Revisa la puntuación de la unit: `sudo systemd-analyze security monitex`.

## 11. Problemas comunes

| Síntoma | Causa probable / solución |
|---|---|
| `systemctl status monitex` en `failed` | `journalctl -u monitex -n 100 --no-pager`: permisos del env/BD, `MONITEX_BIND` ocupado, `secrets.key` ilegible. |
| `502 Bad Gateway` en el proxy | Backend caído o en otro puerto: `curl 127.0.0.1:8787/api/v1/health`, `systemctl status monitex`, `ss -ltnp`. |
| `address already in use` | Otro proceso en 8787/80/443: `sudo ss -ltnp 'sport = :8787'`. Caddy y nginx no pueden compartir 80/443. |
| Certificado no emitido | DNS no resuelve, 80/443 cerrados, otro servidor en 80: revisa `journalctl -u caddy` o `certbot certificates` y `certbot renew --dry-run`. |
| `GLIBC_... not found` | Binario compilado para glibc más nueva: usa `.deb` de tu distro o compila en el VPS. |
| BD bloqueada / corrupta | No copies el `.db` en caliente; usa el script. Comprueba disco y `PRAGMA integrity_check` sobre un backup. |
| `Permission denied` en la BD | Dueño/modo incorrectos: `chown monitex:monitex /var/lib/monitex/*`, `chmod 0700 /var/lib/monitex`. |
| El servicio muere al editar el env | Variables inválidas (p. ej. `MONITEX_METRICS_ENABLED` con valor raro o bind no loopback sin token); el binario falla claro en el log. |

## 12. Limitaciones y notas

- **Solo x86_64** en los artefactos oficiales actuales; para ARM compila desde
  fuente ([`docs/guides/empaquetado.md`](../../docs/guides/empaquetado.md)).
- Las releases actuales publican el tar.gz con **versión en el nombre**; el
  alias sin versión documentado puede devolver 404. El instalador resuelve el
  asset versionado automáticamente; si fijas `MONITEX_VERSION` o
  `MONITEX_TARBALL_URL`, se usa tal cual.
- El `.deb` del servidor instala binario/unit/env de ejemplo, pero **no** crea
  usuario, directorios ni BD: completa los pasos manuales o usa el script.
- Caddy y nginx son alternativas excluyentes en los mismos puertos. Esta guía
  no configura ambos a la vez.
- Esta guía está validada a nivel de sintaxis de script/unit/config y de CLI del
  servidor; pruébala en staging antes de producción.
- Referencias: [`docs/guides/deployment.md`](../../docs/guides/deployment.md),
  [`docs/architecture/security.md`](../../docs/architecture/security.md),
  [`docs/guides/retencion.md`](../../docs/guides/retencion.md).
