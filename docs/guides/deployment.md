# Despliegue

Objetivo: correr `monitex-server` 24/7 y abrir la app de escritorio en Linux
(primera prioridad), luego el resto.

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

## 6. Servidor de pruebas actual

- SSH: `glicht8k@192.168.100.31` (Ubuntu 22.04, sin Rust instalado aún).
- Plan: instalar rustup + toolchain, compilar `monitex-server`, correrlo con
  systemd; la UI se compila ahí y se abre por X11 forwarding o se copia el
  binario al equipo local.
- Pendiente en F5: script `deploy/provision.sh` que hace todo esto de una vez.
