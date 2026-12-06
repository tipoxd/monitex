#!/usr/bin/env bash
# Instala Monitex como servicio de systemd de usuario (sin root) en el host
# actual. Uso: deploy/install-user.sh <ruta al binario> [bind]
set -euo pipefail
BIN="${1:?uso: deploy/install-user.sh <ruta al binario> [bind]}"
BIND="${2:-127.0.0.1:8787}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ENV_FILE="$HOME/.config/monitex/monitex.env"
DB_PATH="$HOME/.local/share/monitex/monitex.db"

mkdir -p "$HOME/.local/bin" "$HOME/.config/monitex" "$HOME/.config/systemd/user" "$(dirname "$DB_PATH")"
install -m 755 "$BIN" "$HOME/.local/bin/monitex-server"

if [[ ! -f "$ENV_FILE" ]]; then
    KEY="$(openssl rand -base64 32)"
    cat > "$ENV_FILE" <<EOF
MONITEX_BIND=$BIND
MONITEX_DB=$DB_PATH
MONITEX_SECRET_KEY=$KEY
MONITEX_LOG=info
EOF
    chmod 600 "$ENV_FILE"
    echo "env creado: $ENV_FILE"
else
    echo "env existente: $ENV_FILE (no se toca)"
fi

install -m 755 "$HERE/../scripts/backup.sh" "$HOME/.local/bin/monitex-backup"
install -m 644 "$HERE/monitex-user.service" "$HOME/.config/systemd/user/monitex.service"
install -m 644 "$HERE/monitex-backup.service" "$HOME/.config/systemd/user/monitex-backup.service"
install -m 644 "$HERE/monitex-backup.timer" "$HOME/.config/systemd/user/monitex-backup.timer"
"$HOME/.local/bin/monitex-server" --db "$DB_PATH" db init >/dev/null
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
systemctl --user daemon-reload
systemctl --user enable --now monitex
systemctl --user enable --now monitex-backup.timer
sleep 1
systemctl --user status --no-pager monitex | head -6
systemctl --user list-timers monitex-backup.timer --no-pager | head -3
echo "health:"
curl -s --max-time 5 "http://127.0.0.1:$(echo "$BIND" | sed 's/.*://')/api/v1/health" || true
echo
