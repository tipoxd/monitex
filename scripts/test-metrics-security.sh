#!/usr/bin/env bash
# Pruebas de seguridad del endpoint /metrics.
#
# Uso:
#   cargo build -p monitex-server
#   scripts/test-metrics-security.sh
#
# Comprueba: desactivado por defecto, loopback, token Bearer, métodos,
# cabeceras, ausencia de PII/cardinalidad y fallo cerrado si el bind no es
# loopback y no hay token.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN="${MONITEX_SERVER_BIN:-$ROOT/target/debug/monitex-server}"
[ -x "$BIN" ] || { echo "no existe $BIN; ejecuta: cargo build -p monitex-server" >&2; exit 1; }
WORK=$(mktemp -d "${TMPDIR:-/tmp}/monitex-metrics-sec.XXXXXX")
DB="$WORK/test.db"
PIDS=()
cleanup() {
    for pid in "${PIDS[@]}"; do kill "$pid" 2>/dev/null; done
    rm -rf "$WORK"
}
trap cleanup EXIT

free_port() {
    python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
}

API=$(free_port); METRICS=$(free_port)
pass=0; fail=0
check() { # descripción, esperado, obtenido
    if [ "$2" = "$3" ]; then echo "OK   $1"; pass=$((pass + 1));
    else echo "FAIL $1 (esperado $2, obtenido $3)"; fail=$((fail + 1)); fi
}
check_present() { # descripción, contador (>0)
    if [ "${2:-0}" -gt 0 ]; then echo "OK   $1"; pass=$((pass + 1));
    else echo "FAIL $1 (no encontrado)"; fail=$((fail + 1)); fi
}

start() { # enabled, bind, token
    MONITEX_METRICS_ENABLED="$1" MONITEX_METRICS_BIND="$2" \
    MONITEX_METRICS_TOKEN="${3:-}" MONITEX_METRICS_CACHE_MS=100 \
    "$BIN" --db "$DB" --bind "127.0.0.1:$API" run >"$WORK/server.log" 2>&1 &
    SERVER_PID=$!; PIDS+=("$SERVER_PID")
    for _ in $(seq 1 60); do
        [ "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$API/api/v1/health" || true)" = 200 ] && return 0
        sleep 0.2
    done
    tail -20 "$WORK/server.log" >&2; return 1
}
stop() { kill "${SERVER_PID:-0}" 2>/dev/null; wait "${SERVER_PID:-0}" 2>/dev/null; }

"$BIN" --db "$DB" db init >/dev/null 2>&1
"$BIN" --db "$DB" projects add --name "PII Project" >/dev/null 2>&1
"$BIN" --db "$DB" monitors add --project pii-project \
    --name "secreto@example.com" --url "https://example.com/private?token=abc123" \
    --interval 3600 >/dev/null 2>&1

echo "== 1. Desactivado por defecto =="
start false "127.0.0.1:$METRICS" ""
curl -s -m 1 -o /dev/null "http://127.0.0.1:$METRICS/metrics" && code=200 || code=000
check "puerto de métricas cerrado" 000 "$code"
check "API sigue sana" 200 "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$API/api/v1/health")"
stop

echo "== 2. Loopback, sin token =="
start true "127.0.0.1:$METRICS" ""
HEADERS=$(curl -s -D - -o "$WORK/body" "http://127.0.0.1:$METRICS/metrics")
check "GET /metrics" 200 "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$METRICS/metrics")"
check "HEAD /metrics" 200 "$(curl -s -o /dev/null -w '%{http_code}' -I "http://127.0.0.1:$METRICS/metrics")"
check "POST /metrics" 405 "$(curl -s -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$METRICS/metrics")"
check "Content-Type Prometheus" 1 "$(printf '%s' "$HEADERS" | grep -ci 'content-type: text/plain; version=0.0.4')"
check "Cache-Control no-store" 1 "$(printf '%s' "$HEADERS" | grep -ci 'cache-control: no-store')"
check "X-Content-Type-Options nosniff" 1 "$(printf '%s' "$HEADERS" | grep -ci 'x-content-type-options: nosniff')"
check "Host no loopback rechazado" 403 "$(curl -s -o /dev/null -w '%{http_code}' -H 'Host: attacker.example' "http://127.0.0.1:$METRICS/metrics")"
curl -s -o /dev/null -X FOO "http://127.0.0.1:$API/api/v1/health" || true
BODY=$(curl -s "http://127.0.0.1:$METRICS/metrics")
check_present "build_info presente" "$(printf '%s' "$BODY" | grep -c 'monitex_build_info')"
check_present "método desconocido agrupado" "$(printf '%s' "$BODY" | grep -c 'method="other"')"
check "método FOO no es label" 0 "$(printf '%s' "$BODY" | grep -c 'method="FOO"')"
check "sin PII (email/URL/nombre)" 0 "$(printf '%s' "$BODY" | grep -ciE 'secreto@example|private\?token|abc123|PII Project')"
stop

echo "== 3. Token Bearer =="
TOKEN="0123456789abcdef0123456789abcdef"
start true "0.0.0.0:$METRICS" "$TOKEN"
check "sin token" 401 "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$METRICS/metrics")"
check "token incorrecto" 401 "$(curl -s -o /dev/null -w '%{http_code}' -H 'Authorization: Bearer malo' "http://127.0.0.1:$METRICS/metrics")"
check "token correcto" 200 "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:$METRICS/metrics")"
check_present "WWW-Authenticate" "$(curl -s -D - -o /dev/null "http://127.0.0.1:$METRICS/metrics" | grep -ci 'www-authenticate: bearer')"
stop

echo "== 4. Bind no-loopback sin token falla cerrado =="
OUT=$(MONITEX_METRICS_ENABLED=true MONITEX_METRICS_BIND="0.0.0.0:$METRICS" \
      "$BIN" --db "$DB" --bind "127.0.0.1:$API" run 2>&1); RC=$?
check "exit code" 1 "$RC"
check_present "error claro" "$(printf '%s' "$OUT" | grep -ci 'no es loopback')"
check "API no abierta" 000 "$(curl -s -o /dev/null -w '%{http_code}' --max-time 1 "http://127.0.0.1:$API/api/v1/health" || true)"

echo
echo "Resultado: $pass OK, $fail FAIL"
exit "$([ "$fail" -eq 0 ] && echo 0 || echo 1)"
