#!/usr/bin/env bash
# Prueba de carga aislada: N proyectos x M monitores, BD y puertos temporales.
#
# Uso:
#   cargo build --release -p monitex-server
#   scripts/load-test.sh                 # 5 proyectos x 5 monitores, 60 s
#   MONITEX_LOAD_INTERVAL=30 scripts/load-test.sh
#
# No toca la BD ni el servicio reales. Requiere python3, curl y pidstat
# (sysstat) para las muestras de CPU; si falta pidstat, el resto sigue.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN="${MONITEX_SERVER_BIN:-$ROOT/target/release/monitex-server}"
[ -x "$BIN" ] || { echo "no existe $BIN; ejecuta: cargo build --release -p monitex-server" >&2; exit 1; }
PROJECTS="${MONITEX_LOAD_PROJECTS:-5}"
MONITORS="${MONITEX_LOAD_MONITORS:-5}"
INTERVAL="${MONITEX_LOAD_INTERVAL:-60}"
STRESS_INTERVAL="${MONITEX_LOAD_STRESS_INTERVAL:-30}"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/monitex-load.XXXXXX")
DB="$WORK/load.db"
PIDS=()
cleanup() { for pid in "${PIDS[@]}"; do kill "$pid" 2>/dev/null; done; rm -rf "$WORK"; }
trap cleanup EXIT

port() { python3 - <<'PY'
import socket
s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()
PY
}
TPORT=$(port); APORT=$(port); MPORT=$(port)
echo "BD temporal: $DB · target :$TPORT · API :$APORT · metrics :$MPORT"

python3 -m http.server "$TPORT" --bind 127.0.0.1 >"$WORK/target.log" 2>&1 & PIDS+=("$!")
"$BIN" --db "$DB" db init >/dev/null 2>&1 || { echo "db init falló" >&2; exit 1; }
for p in $(seq 1 "$PROJECTS"); do
    "$BIN" --db "$DB" projects add --name "Load $p" >/dev/null 2>&1
done
for p in $(seq 1 "$PROJECTS"); do
    for m in $(seq 1 "$MONITORS"); do
        "$BIN" --db "$DB" monitors add --project "load-$p" --name "load-$p-m$m" \
            --url "http://127.0.0.1:$TPORT/" --interval "$INTERVAL" >/dev/null 2>&1
    done
done
"$BIN" --db "$DB" users add --email load@test.local --password loadtest-pass-123 >/dev/null 2>&1

MONITEX_METRICS_ENABLED=true MONITEX_METRICS_BIND="127.0.0.1:$MPORT" \
MONITEX_RETENTION_DAYS=30 MONITEX_MAINTENANCE_INTERVAL_SECS=3600 \
    "$BIN" --db "$DB" --bind "127.0.0.1:$APORT" run >"$WORK/server.log" 2>&1 & PIDS+=("$!")
PID=${PIDS[-1]}
for _ in $(seq 1 60); do
    curl -s -o /dev/null "http://127.0.0.1:$APORT/api/v1/health" && break
    sleep 0.2
done

sample() {
    echo "--- proceso ---"; ps -p "$PID" -o pid,etime,%cpu,%mem,rss,vsz,nlwp,cmd
    echo "--- métricas ---"; curl -s "http://127.0.0.1:$MPORT/metrics" \
        | grep -E 'process_(resident_memory_bytes|cpu_seconds_total|threads|open_fds)|monitex_checks_total|monitex_scheduler' | head -20
    echo "--- BD ---"; python3 - <<PY
import os, sqlite3
d = sqlite3.connect("$DB")
print("checks", d.execute("SELECT COUNT(*) FROM check_results").fetchone()[0],
      "rollups", d.execute("SELECT COUNT(*) FROM rollups").fetchone()[0])
print("db_bytes", os.path.getsize("$DB"),
      "wal_bytes", os.path.getsize("$DB-wal") if os.path.exists("$DB-wal") else 0)
PY
}
measure_cpu() {
    if command -v pidstat >/dev/null 2>&1; then
        pidstat -p "$PID" 10 12 2>/dev/null \
            | awk 'NF>=8 && $1 ~ /^[0-9]/ {cpu+=$8; n++} END {if(n) printf "CPU medio: %.2f%% (%d muestras)\\n", cpu/n, n}'
    fi
}

echo "=== calentamiento 45 s ==="; sleep 45
echo "=== escenario ${PROJECTS}x${MONITORS} a ${INTERVAL}s ==="; sample
measure_cpu
sleep 90
sample
echo "=== estrés a ${STRESS_INTERVAL}s (mínimo del plan selfhosted) ==="
python3 - <<PY
import sqlite3
d = sqlite3.connect("$DB"); d.execute("UPDATE monitors SET interval_s = ?", ($STRESS_INTERVAL,)); d.commit()
print("monitores actualizados:", d.execute("SELECT COUNT(*) FROM monitors WHERE interval_s=?", ($STRESS_INTERVAL,)).fetchone()[0])
PY
sleep 65
measure_cpu
sleep 25
sample

echo "=== latencia API (30 GET /api/v1/summary) ==="
TOKEN=$(curl -s -X POST "http://127.0.0.1:$APORT/api/v1/auth/login" -H 'content-type: application/json' \
    -d '{"email":"load@test.local","password":"loadtest-pass-123"}' \
    | python3 -c 'import sys,json;print(json.load(sys.stdin).get("token",""))')
python3 - <<PY
import urllib.request, time
times = []
for _ in range(30):
    req = urllib.request.Request("http://127.0.0.1:$APORT/api/v1/summary",
        headers={"Authorization": "Bearer $TOKEN"})
    start = time.perf_counter()
    with urllib.request.urlopen(req, timeout=5) as response:
        response.read()
    times.append((time.perf_counter() - start) * 1000)
times.sort()
print(f"summary n={len(times)} media={sum(times)/len(times):.1f}ms p95={times[int(len(times)*0.95)-1]:.1f}ms max={max(times):.1f}ms")
PY
echo "=== fin ==="
