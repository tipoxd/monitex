#!/usr/bin/env bash
# Backup consistente de la BD SQLite de Monitex (API .backup, no cp).
#
#   scripts/backup.sh [ruta-al-db]
#
# Variables: MONITEX_DB (BD), MONITEX_BACKUP_DIR (destino),
#            MONITEX_BACKUP_KEEP (copias a conservar, 7 por defecto).
set -euo pipefail

DB="${1:-${MONITEX_DB:-$HOME/.local/share/monitex/monitex.db}}"
DEST="${MONITEX_BACKUP_DIR:-$HOME/backups/monitex}"
KEEP="${MONITEX_BACKUP_KEEP:-7}"

if [[ ! -f "$DB" ]]; then
    echo "no existe la BD: $DB" >&2
    exit 1
fi
mkdir -p "$DEST"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
OUT="$DEST/monitex-$STAMP.db"

sqlite3 "$DB" ".backup '$OUT'"
chmod 600 "$OUT"
if ! sqlite3 "$OUT" "PRAGMA integrity_check;" | grep -q ok; then
    echo "backup corrupto: $OUT" >&2
    exit 1
fi
# Retención: conserva las últimas KEEP copias.
ls -1t "$DEST"/monitex-*.db 2>/dev/null | tail -n +$((KEEP + 1)) | while read -r old; do
    rm -f "$old"
done
echo "backup OK: $OUT"
