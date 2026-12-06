# Runbook: backup y restauración

Lo único que hay que salvar: la base de datos SQLite y la clave maestra de
secretos. Todo lo demás se regenera.

## 1. Qué respaldar

| Archivo | Ruta típica | Contiene |
|---|---|---|
| `monitex.db` | `/var/lib/monitex/` | proyectos, monitores, incidentes, canales |
| `secrets.key` | `/etc/monitex/` o env | clave maestra para descifrar canales |
| `/etc/monitex/monitex.env` | `/etc/monitex/` | configuración y `MONITEX_SECRET_KEY` |

Sin la clave maestra, el backup de la BD no sirve para recuperar canales (los
secretos quedan ilegibles). Guárdalos por separado y cifrados.

## 2. Backup automático (F5.2)

`scripts/backup.sh` hace el backup consistente con retención (usa la API de
backup de SQLite desde `python3`; no hace falta el CLI `sqlite3`):

```bash
scripts/backup.sh                       # BD por defecto del servicio de usuario
MONITEX_DB=/var/lib/monitex/monitex.db scripts/backup.sh
```

`deploy/install-user.sh` instala `~/.local/bin/monitex-backup` y el timer
`monitex-backup.timer` (diario 03:15, con `Persistent=true`). En systemd de
sistema: copia `deploy/monitex-backup.*` a `/etc/systemd/system/` y ajusta
`ExecStart`.

## 2b. Backup manual (SQLite en caliente)

Nunca copiar el `.db` con `cp` mientras corre: usa la API de backup de SQLite.

```bash
MONITEX_DB=/var/lib/monitex/monitex.db \
MONITEX_BACKUP_DIR=/backup/monitex \
scripts/backup.sh
```

Equivalente manual (si existe el CLI `sqlite3`):

```bash
sqlite3 /var/lib/monitex/monitex.db ".backup '/backup/monitex-$(date +%F).db'"
sqlite3 /backup/monitex-$(date +%F).db "PRAGMA integrity_check;"
```

Cron/systemd timer diario (usuario `monitex`):

```ini
# /etc/systemd/system/monitex-backup.timer
[Unit]
Description=Backup diario de Monitex
[Timer]
OnCalendar=*-*-* 03:15:00
Persistent=true
[Install]
WantedBy=timers.target
```

Cifrado y fuera del servidor:

```bash
age -r <tu-clave-publica> monitex-2026-12-06.db > monitex-2026-12-06.db.age
rclone copy monitex-2026-12-06.db.age remoto:monitex-backups/
```

## 3. Retención

- 7 diarios, 4 semanales, 12 mensuales.
- Probar restauración una vez al mes (un backup no probado no es un backup).

## 4. Restauración

```bash
systemctl stop monitex
cp /backup/monitex-2026-12-06.db /var/lib/monitex/monitex.db
chown monitex:monitex /var/lib/monitex/monitex.db
chmod 0600 /var/lib/monitex/monitex.db
systemctl start monitex
journalctl -u monitex -f    # verificar migraciones y arranque
```

En Docker: parar el contenedor, reemplazar `/data/monitex.db` en el volumen,
arrancar.

## 5. Recuperación de desastre

1. Servidor nuevo + `deploy/` + rustup/toolchain.
2. Restaurar BD y `secrets.key`.
3. `systemctl start monitex`; comprobar `GET /api/v1/health`.
4. Enviar prueba a un canal para validar que la clave descifra bien.
5. Revisar que los monitores siguen con su estado (incidentes abiertos se
   conservan).
