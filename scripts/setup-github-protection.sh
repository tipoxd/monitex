#!/usr/bin/env bash
# Aplica el ruleset de .github/rulesets/main.json a la rama main.
#
# Requiere un token con permiso de Administración del repositorio (fine-grained)
# o `admin:repo` (clásico). No lo pases por argumento: usa una variable de
# entorno para no dejarlo en el historial del shell.
#
#   GITHUB_TOKEN=github_pat_... scripts/setup-github-protection.sh
#   GITHUB_TOKEN=... scripts/setup-github-protection.sh --evaluate
#   GITHUB_TOKEN=... scripts/setup-github-protection.sh --dry-run
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
FILE="$ROOT/.github/rulesets/main.json"
REPO="${GITHUB_REPOSITORY:-tipoxd/monitex}"
TOKEN="${GITHUB_TOKEN:-${GH_TOKEN:-}}"
MODE="active"
DRY_RUN=0
API="https://api.github.com"

usage() {
    sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --evaluate) MODE="evaluate" ;;
        --dry-run) DRY_RUN=1 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "argumento no reconocido: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done

[ -f "$FILE" ] || { echo "no existe $FILE" >&2; exit 1; }
python3 -m json.tool "$FILE" >/dev/null || { echo "JSON inválido: $FILE" >&2; exit 1; }
if [ "$DRY_RUN" -eq 0 ]; then
    [ -n "$TOKEN" ] || { echo "define GITHUB_TOKEN (o GH_TOKEN) con permiso de administración" >&2; exit 1; }
fi

PAYLOAD=$(mktemp)
trap 'rm -f "$PAYLOAD"' EXIT
python3 - "$FILE" "$PAYLOAD" "$MODE" <<'PY'
import json, sys
source, target, mode = sys.argv[1:4]
data = json.load(open(source))
data["enforcement"] = mode
json.dump(data, open(target, "w"), indent=2)
PY

echo "Repositorio: $REPO"
echo "Ruleset: $(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["name"])' "$PAYLOAD")"
echo "Modo: $MODE"
echo "Checks requeridos: $(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(", ".join(c["context"] for c in d["rules"][3]["parameters"]["required_status_checks"]))' "$PAYLOAD")"
if [ "$DRY_RUN" -eq 1 ]; then
    echo "--- dry-run: payload que se enviaría ---"
    cat "$PAYLOAD"
    exit 0
fi

api() {
    curl -fsS -H "Accept: application/vnd.github+json" \
        -H "Authorization: Bearer $TOKEN" \
        -H "X-GitHub-Api-Version: 2022-11-28" \
        "$@"
}

LIST=$(api "$API/repos/$REPO/rulesets?per_page=100") || {
    echo "No se pudo listar rulesets. Revisa el token (Administration: read/write) y el repo." >&2
    exit 1
}
ID=$(printf '%s' "$LIST" | python3 -c '
import json, sys
name = json.load(open(sys.argv[1]))["name"]
for ruleset in json.load(sys.stdin):
    if ruleset.get("name") == name:
        print(ruleset["id"]); break
' "$PAYLOAD")

if [ -n "${ID:-}" ]; then
    echo "Actualizando ruleset existente id=$ID…"
    api -X PUT --data-binary "@$PAYLOAD" "$API/repos/$REPO/rulesets/$ID" >/dev/null
else
    echo "Creando ruleset nuevo…"
    api -X POST --data-binary "@$PAYLOAD" "$API/repos/$REPO/rulesets" >/dev/null
fi

echo "OK: ruleset aplicado en modo $MODE."
echo "Abre https://github.com/$REPO/settings/rules para revisarlo."
echo "Guía y errores comunes: docs/runbooks/github-branch-protection.md"
