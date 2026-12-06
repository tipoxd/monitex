#!/usr/bin/env bash
# Backup consistente de la BD SQLite de Monitex usando la API de backup de
# SQLite desde Python (no requiere el CLI `sqlite3`, solo python3).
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

python3 - "$DB" "$OUT" <<'PY'
import sqlite3
import sys

source_path, target_path = sys.argv[1], sys.argv[2]
source = sqlite3.connect(source_path)
target = sqlite3.connect(target_path)
source.backup(target)  # API de backup en caliente de SQLite
target.close()
source.close()

check = sqlite3.connect(target_path)
result = check.execute("PRAGMA integrity_check").fetchone()[0]
check.close()
if result != "ok":
    print(f"backup corrupto: {result}", file=sys.stderr)
    sys.exit(1)
PY
chmod 600 "$OUT"

# Retención: conserva las últimas KEEP copias.
ls -1t "$DEST"/monitex-*.db 2>/dev/null | tail -n +$((KEEP + 1)) | while read -r old; do
    rm -f "$old"
done
echo "backup OK: $OUT"
