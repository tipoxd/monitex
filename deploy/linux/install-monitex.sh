#!/usr/bin/env bash
#
# install-monitex.sh — instala Monitex como servicio de sistema en un VPS Linux.
#
# Uso:
#   sudo deploy/linux/install-monitex.sh
#   sudo deploy/linux/install-monitex.sh --help
#
# Variables opcionales (entorno):
#   MONITEX_ADMIN_EMAIL=admin@tudominio.com   Crea el primer usuario (rol owner).
#   MONITEX_ADMIN_PASSWORD=...                Contraseña del admin (mín. 8).
#   MONITEX_VERSION=0.1.17                    Fuerza una versión concreta.
#   MONITEX_TARBALL_URL=https://...tar.gz     URL exacta del artefacto.
#   MONITEX_RELEASE_REPO=tipoxd/monitex       Repo de GitHub a consultar.
#   MONITEX_SKIP_START=1                      Instala pero no arranca el servicio.
#
# Requisitos: root, systemd, curl, tar, sha256sum, python3, runuser, useradd.
# Idempotente: no sobreescribe /etc/monitex/monitex.env, la BD ni secrets.key.
#
# La API escucha SOLO en 127.0.0.1:8787. El TLS lo pone delante Caddy o nginx
# (ver Caddyfile/nginx.conf y README.md en este mismo directorio).

set -euo pipefail
# Fallar también si un pipe falla, y no depender del umask del invocador.
umask 077
IFS=$'\n\t'

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly SCRIPT_DIR
readonly SERVICE="monitex"
readonly BIN_DEST="/usr/local/bin/monitex-server"
readonly DATA_DIR="/var/lib/monitex"
readonly DB_PATH="${DATA_DIR}/monitex.db"
readonly SECRET_KEY="${DATA_DIR}/secrets.key"
readonly CONF_DIR="/etc/monitex"
readonly ENV_FILE="${CONF_DIR}/monitex.env"
readonly UNIT_SRC="${SCRIPT_DIR}/monitex.service"
readonly UNIT_DEST="/etc/systemd/system/${SERVICE}.service"
readonly REPO="${MONITEX_RELEASE_REPO:-tipoxd/monitex}"
readonly LATEST_ALIAS_URL="https://github.com/${REPO}/releases/latest/download/monitex-linux-x86_64.tar.gz"
readonly ADMIN_EMAIL="${MONITEX_ADMIN_EMAIL:-}"
# Sin 'readonly': la contraseña se borra de la memoria del shell tras usarla.
ADMIN_PASSWORD="${MONITEX_ADMIN_PASSWORD:-}"
readonly SKIP_START="${MONITEX_SKIP_START:-0}"

TMP_DIR=""
TARBALL_URL=""
VERSION="${MONITEX_VERSION:-}"
VERSION="${VERSION#v}"
VERSION_INSTALLED="(desconocida)"

# --------------------------------------------------------------------------
# Mensajes
# --------------------------------------------------------------------------
if [[ -t 1 ]]; then
    readonly C_RESET=$'\033[0m'
    readonly C_INFO=$'\033[1;34m'
    readonly C_OK=$'\033[1;32m'
    readonly C_WARN=$'\033[1;33m'
    readonly C_ERR=$'\033[1;31m'
else
    readonly C_RESET="" C_INFO="" C_OK="" C_WARN="" C_ERR=""
fi

log()  { printf '%s==>%s %s\n' "$C_INFO" "$C_RESET" "$*"; }
ok()   { printf '%sOK%s  %s\n' "$C_OK" "$C_RESET" "$*"; }
warn() { printf '%sAVISO%s %s\n' "$C_WARN" "$C_RESET" "$*" >&2; }
die()  { printf '%sERROR%s %s\n' "$C_ERR" "$C_RESET" "$*" >&2; exit 1; }

cleanup() {
    if [[ -n "${TMP_DIR}" && -d "${TMP_DIR}" ]]; then
        rm -rf -- "${TMP_DIR}"
    fi
    # Resto de una instalación interrumpida (el binario final se instala con mv).
    if [[ -e "${BIN_DEST}.new" ]]; then
        rm -f -- "${BIN_DEST}.new"
    fi
}
trap cleanup EXIT

usage() {
    cat <<'EOF'
install-monitex.sh — instala Monitex como servicio de sistema en un VPS Linux.

Uso:
  sudo deploy/linux/install-monitex.sh
  sudo deploy/linux/install-monitex.sh --help

Variables opcionales (entorno):
  MONITEX_ADMIN_EMAIL=admin@tudominio.com   Crea el primer usuario (rol owner).
  MONITEX_ADMIN_PASSWORD=...                Contraseña del admin (mín. 8).
  MONITEX_VERSION=0.1.17                    Fuerza una versión concreta.
  MONITEX_TARBALL_URL=https://...tar.gz     URL exacta del artefacto.
  MONITEX_RELEASE_REPO=tipoxd/monitex       Repo de GitHub a consultar.
  MONITEX_SKIP_START=1                      Instala pero no arranca el servicio.

La API escucha SOLO en 127.0.0.1:8787; Caddy/nginx ponen TLS delante.
EOF
}

# --------------------------------------------------------------------------
# Comprobaciones previas
# --------------------------------------------------------------------------
for arg in "$@"; do
    case "$arg" in
        -h|--help) usage; exit 0 ;;
        *) die "argumento no reconocido: $arg (usa --help)" ;;
    esac
done

[[ "${EUID}" -eq 0 ]] || die "ejecuta este script como root: sudo $0"
[[ -d /run/systemd/system ]] || die "systemd no está disponible; este instalador requiere un VPS con systemd (no contenedores sin init)"

for cmd in systemctl curl tar sha256sum python3 runuser useradd groupadd getent install find awk sed grep; do
    command -v "$cmd" >/dev/null 2>&1 ||
        die "falta el comando '$cmd'. Instala las dependencias base: curl tar ca-certificates python3 y utilidades de systemd/util-linux/coreutils/findutils"
done

case "$(uname -m)" in
    x86_64|amd64) ;;
    aarch64|arm64)
        die "no hay artefacto oficial aarch64. Compila desde fuente o usa x86_64 (ver docs/guides/empaquetado.md)"
        ;;
    *)
        die "arquitectura no soportada: $(uname -m) (los artefactos oficiales son x86_64)"
        ;;
esac

if [[ -n "${ADMIN_EMAIL}" || -n "${ADMIN_PASSWORD}" ]]; then
    [[ -n "${ADMIN_EMAIL}" && -n "${ADMIN_PASSWORD}" ]] ||
        die "define MONITEX_ADMIN_EMAIL y MONITEX_ADMIN_PASSWORD juntos, o ninguno"
    [[ "${#ADMIN_PASSWORD}" -ge 8 ]] ||
        die "MONITEX_ADMIN_PASSWORD debe tener al menos 8 caracteres"
fi

# Operar desde / para que runuser no herede un cwd inaccesible al usuario
# monitex (p. ej. /home/<user> o /root con permisos 0700).
cd /

# --------------------------------------------------------------------------
# Descarga y verificación
# --------------------------------------------------------------------------
resolve_latest_version() {
    local effective tag
    effective="$(curl -fsSIL --connect-timeout 15 --max-time 30 -o /dev/null \
        -w '%{url_effective}' "https://github.com/${REPO}/releases/latest")" ||
        die "no se pudo consultar la última release de ${REPO}"
    tag="${effective##*/}"   # .../releases/tag/v0.1.17 -> v0.1.17
    tag="${tag#v}"
    [[ "${tag}" =~ ^[0-9]+(\.[0-9]+)+$ ]] ||
        die "no se pudo deducir la versión desde '${effective}'"
    printf '%s' "${tag}"
}

tarball_name() {
    printf 'monitex-linux-%s-x86_64.tar.gz' "$1"
}

download_tarball() {
    local url="$1" out="$2"
    log "descargando ${url}"
    curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 20 --max-time 300 \
        -o "${out}" "${url}" || return 1
    [[ -s "${out}" ]] || return 1
}

verify_checksum() {
    local tarball="$1" url="$2" sums_url name expected actual
    sums_url="${url%/*}/SHA256SUMS"
    if ! curl -fsSL --connect-timeout 15 --max-time 60 -o "${TMP_DIR}/SHA256SUMS" "${sums_url}" 2>/dev/null; then
        warn "no se pudo descargar SHA256SUMS; continúo sin verificar el checksum"
        return 0
    fi
    name="$(basename -- "${url}")"
    expected="$(awk -v n="${name}" '$2 == n || $2 ~ ("/" n "$") {print $1; exit}' \
        "${TMP_DIR}/SHA256SUMS" 2>/dev/null || true)"
    if [[ -z "${expected}" ]]; then
        warn "SHA256SUMS no incluye '${name}'; continúo sin verificar"
        return 0
    fi
    actual="$(sha256sum -- "${tarball}" | awk '{print $1}')"
    [[ "${actual}" == "${expected}" ]] ||
        die "checksum SHA-256 no coincide para ${name} (esperado ${expected}, obtenido ${actual})"
    ok "checksum SHA-256 verificado"
}

TMP_DIR="$(mktemp -d)"
readonly TMP_DIR
TARBALL="${TMP_DIR}/monitex.tar.gz"

if [[ -n "${MONITEX_TARBALL_URL:-}" ]]; then
    TARBALL_URL="${MONITEX_TARBALL_URL}"
elif [[ -n "${VERSION}" ]]; then
    TARBALL_URL="https://github.com/${REPO}/releases/download/v${VERSION}/$(tarball_name "${VERSION}")"
else
    TARBALL_URL="${LATEST_ALIAS_URL}"
fi

if ! download_tarball "${TARBALL_URL}" "${TARBALL}"; then
    if [[ -n "${MONITEX_TARBALL_URL:-}" || -n "${VERSION}" ]]; then
        die "no se pudo descargar ${TARBALL_URL}. Revisa la versión/URL o tu conexión"
    fi
    # Las releases actuales publican el asset con la versión en el nombre
    # (monitex-linux-<ver>-x86_64.tar.gz). El alias sin versión puede no
    # existir todavía; lo resolvemos con la redirección de /releases/latest.
    warn "el alias ${LATEST_ALIAS_URL##*/} no está disponible; resolviendo el asset versionado"
    VERSION="$(resolve_latest_version)"
    TARBALL_URL="https://github.com/${REPO}/releases/download/v${VERSION}/$(tarball_name "${VERSION}")"
    download_tarball "${TARBALL_URL}" "${TARBALL}" ||
        die "no se pudo descargar ${TARBALL_URL}"
fi

verify_checksum "${TARBALL}" "${TARBALL_URL}"

log "extrayendo artefacto"
mkdir -p "${TMP_DIR}/extract"
tar -xzf "${TARBALL}" -C "${TMP_DIR}/extract" --no-same-owner ||
    die "el archivo descargado no es un tar.gz válido"

SRC_BIN="$(find "${TMP_DIR}/extract" -type f -path '*/bin/monitex-server' -print -quit)"
[[ -n "${SRC_BIN}" && -f "${SRC_BIN}" ]] ||
    die "estructura inesperada: no se encontró monitex-<ver>/bin/monitex-server en el tar.gz"
"${SRC_BIN}" --version >/dev/null 2>&1 ||
    die "el binario descargado no arranca en este host (¿glibc incompatible?). Usa el .deb de tu distro o compila desde fuente"
VERSION_INSTALLED="$("${SRC_BIN}" --version | awk '{print $2}')"
ok "artefacto válido: monitex-server ${VERSION_INSTALLED}"

# --------------------------------------------------------------------------
# Usuario, directorios y binario
# --------------------------------------------------------------------------
if getent group "${SERVICE}" >/dev/null; then
    ok "grupo '${SERVICE}' ya existe"
else
    groupadd --system "${SERVICE}"
    ok "grupo de sistema '${SERVICE}' creado"
fi

if id -u "${SERVICE}" >/dev/null 2>&1; then
    ok "usuario '${SERVICE}' ya existe"
else
    NOLOGIN="$(command -v nologin || true)"
    NOLOGIN="${NOLOGIN:-/usr/sbin/nologin}"
    useradd --system --gid "${SERVICE}" --home-dir "${DATA_DIR}" \
        --no-create-home --shell "${NOLOGIN}" \
        --comment "Monitex service" "${SERVICE}"
    ok "usuario de sistema '${SERVICE}' creado (sin login, sin home real)"
fi

install -d -o "${SERVICE}" -g "${SERVICE}" -m 0700 "${DATA_DIR}"
install -d -o root -g "${SERVICE}" -m 0750 "${CONF_DIR}"
chown "${SERVICE}:${SERVICE}" "${DATA_DIR}"
chmod 0700 "${DATA_DIR}"
# Si ya existía una BD/clave de una instalación previa, asegura el dueño.
for f in "${DB_PATH}" "${DB_PATH}-wal" "${DB_PATH}-shm" "${SECRET_KEY}"; do
    if [[ -e "${f}" ]]; then
        chown "${SERVICE}:${SERVICE}" "${f}"
    fi
done
ok "directorios listos: ${DATA_DIR} (0700) y ${CONF_DIR} (0750)"

# Instalación atómica: si el servicio está corriendo, 'mv' evita ETXTBSY.
install -d -o root -g root -m 0755 /usr/local/bin
install -m 0755 -o root -g root "${SRC_BIN}" "${BIN_DEST}.new"
mv -f "${BIN_DEST}.new" "${BIN_DEST}"
ok "binario instalado: ${BIN_DEST} (0755)"

# --------------------------------------------------------------------------
# Configuración y clave maestra
# --------------------------------------------------------------------------
if [[ -e "${ENV_FILE}" ]]; then
    ok "configuración existente: ${ENV_FILE} (no se modifica)"
    BIND_LINE="$(grep -E '^[[:space:]]*MONITEX_BIND=' "${ENV_FILE}" | tail -n 1 || true)"
    if [[ -n "${BIND_LINE}" && "${BIND_LINE}" != *"127.0.0.1:8787"* && "${BIND_LINE}" != *"localhost:8787"* ]]; then
        warn "MONITEX_BIND existente no es loopback: '${BIND_LINE}'."
        warn "El diseño espera 127.0.0.1:8787 detrás de Caddy/nginx; NO abras ese puerto en el firewall."
    fi
else
    cat > "${ENV_FILE}" <<'EOF'
# Configuración de Monitex para systemd (EnvironmentFile).
# Permisos esperados: 0640 root:monitex. No versionar este archivo.
# La API escucha SOLO en loopback; el TLS lo termina Caddy/nginx.
MONITEX_BIND=127.0.0.1:8787
MONITEX_DB=/var/lib/monitex/monitex.db
MONITEX_SECRET_KEY_FILE=/var/lib/monitex/secrets.key
MONITEX_LOG=info

# Métricas Prometheus (opcionales). Mantén el bind en loopback y NO abras 9100.
#MONITEX_METRICS_ENABLED=true
#MONITEX_METRICS_BIND=127.0.0.1:9100
#MONITEX_METRICS_CACHE_MS=15000
EOF
    chown root:"${SERVICE}" "${ENV_FILE}"
    chmod 0640 "${ENV_FILE}"
    ok "configuración creada: ${ENV_FILE} (0640 root:${SERVICE})"
fi

if [[ -s "${SECRET_KEY}" ]]; then
    ok "clave maestra existente: ${SECRET_KEY} (no se modifica)"
else
    KEY="$(python3 -c 'import base64, os; print(base64.b64encode(os.urandom(32)).decode())')" ||
        die "no se pudo generar la clave maestra con python3"
    [[ "${KEY}" =~ ^[A-Za-z0-9+/]{43}=$ ]] ||
        die "la clave maestra generada no tiene el formato esperado (base64 de 32 bytes)"
    printf '%s\n' "${KEY}" > "${SECRET_KEY}"
    unset KEY
    ok "clave maestra generada: ${SECRET_KEY}"
fi
chown "${SERVICE}:${SERVICE}" "${SECRET_KEY}"
chmod 0600 "${SECRET_KEY}"

# --------------------------------------------------------------------------
# Base de datos y admin opcional
# --------------------------------------------------------------------------
# 'db init' abre la BD y aplica migraciones; es idempotente y no borra datos.
log "inicializando base de datos (migraciones embebidas)"
runuser -u "${SERVICE}" -- "${BIN_DEST}" --db "${DB_PATH}" db init
for f in "${DB_PATH}" "${DB_PATH}-wal" "${DB_PATH}-shm"; do
    if [[ -e "${f}" ]]; then
        chmod 0600 "${f}"
    fi
done

if [[ -n "${ADMIN_EMAIL}" ]]; then
    EXISTING_USERS="$(runuser -u "${SERVICE}" -- "${BIN_DEST}" --db "${DB_PATH}" users list 2>/dev/null || true)"
    if awk -v email="${ADMIN_EMAIL}" 'NR > 1 && $2 == email { found = 1 } END { exit !found }' <<<"${EXISTING_USERS}"; then
        ok "el usuario '${ADMIN_EMAIL}' ya existe (no se modifica)"
    else
        log "creando usuario admin '${ADMIN_EMAIL}'"
        # La contraseña va por entorno (MONITEX_PASSWORD), nunca por argv
        # histórico ni por la salida del script.
        runuser -u "${SERVICE}" -- env MONITEX_PASSWORD="${ADMIN_PASSWORD}" \
            "${BIN_DEST}" --db "${DB_PATH}" users add --email "${ADMIN_EMAIL}" >/dev/null ||
            die "no se pudo crear el admin '${ADMIN_EMAIL}'"
        ok "admin creado: ${ADMIN_EMAIL} (contraseña no mostrada)"
    fi
    unset ADMIN_PASSWORD
    unset MONITEX_ADMIN_PASSWORD 2>/dev/null || true
fi

# --------------------------------------------------------------------------
# systemd
# --------------------------------------------------------------------------
[[ -f "${UNIT_SRC}" ]] ||
    die "no se encontró ${UNIT_SRC}; ejecuta el script desde deploy/linux/ del repositorio"
install -m 0644 -o root -g root "${UNIT_SRC}" "${UNIT_DEST}"
ok "unit instalada: ${UNIT_DEST}"
systemctl daemon-reload || die "systemctl daemon-reload falló"
systemctl enable "${SERVICE}" >/dev/null || die "no se pudo habilitar ${SERVICE} en el arranque"
ok "servicio habilitado en el arranque"

if [[ "${SKIP_START}" == "1" ]]; then
    warn "MONITEX_SKIP_START=1: no se arranca el servicio (hazlo con: systemctl start ${SERVICE})"
else
    if ! systemctl restart "${SERVICE}"; then
        systemctl status --no-pager -l "${SERVICE}" || true
        journalctl -u "${SERVICE}" -n 40 --no-pager || true
        die "no se pudo arrancar ${SERVICE}; revisa: journalctl -u ${SERVICE} -n 100 --no-pager"
    fi
    ACTIVE=0
    for _ in {1..20}; do
        if systemctl is-active --quiet "${SERVICE}"; then
            ACTIVE=1
            break
        fi
        sleep 1
    done
    if [[ "${ACTIVE}" -ne 1 ]]; then
        systemctl status --no-pager -l "${SERVICE}" || true
        journalctl -u "${SERVICE}" -n 40 --no-pager || true
        die "el servicio no arrancó; revisa: journalctl -u ${SERVICE} -n 100 --no-pager"
    fi
    ok "servicio ${SERVICE} activo"

    BIND_VALUE="$(sed -n 's/^[[:space:]]*MONITEX_BIND=//p' "${ENV_FILE}" | tail -n 1 |
        sed 's/[[:space:]]*#.*//; s/[[:space:]]*$//' | tr -d '\r"')"
    BIND_VALUE="${BIND_VALUE:-127.0.0.1:8787}"
    HEALTH_HOST="${BIND_VALUE%:*}"
    HEALTH_PORT="${BIND_VALUE##*:}"
    HEALTH_HOST="${HEALTH_HOST#\[}"
    HEALTH_HOST="${HEALTH_HOST%\]}"
    if [[ "${HEALTH_HOST}" == "0.0.0.0" || "${HEALTH_HOST}" == "::" ]]; then
        HEALTH_HOST="127.0.0.1"
    fi
    if [[ "${HEALTH_HOST}" == *:* ]]; then
        HEALTH_URL="http://[${HEALTH_HOST}]:${HEALTH_PORT}/api/v1/health"
    else
        HEALTH_URL="http://${HEALTH_HOST}:${HEALTH_PORT}/api/v1/health"
    fi

    HEALTH_OK=0
    for _ in {1..20}; do
        if curl -fsS --max-time 2 "${HEALTH_URL}" >/dev/null 2>&1; then
            HEALTH_OK=1
            break
        fi
        sleep 1
    done
    if [[ "${HEALTH_OK}" -ne 1 ]]; then
        journalctl -u "${SERVICE}" -n 40 --no-pager || true
        die "el servicio está activo pero ${HEALTH_URL} no responde; revisa el log y MONITEX_BIND"
    fi
    ok "health local OK: ${HEALTH_URL}"
fi

# --------------------------------------------------------------------------
# Resumen y siguientes pasos
# --------------------------------------------------------------------------
cat <<EOF

Monitex ${VERSION_INSTALLED} instalado.

  binario    ${BIN_DEST}
  config     ${ENV_FILE} (0640 root:${SERVICE})
  datos      ${DATA_DIR} (SQLite + WAL)
  secretos   ${SECRET_KEY} (0600; ¡inclúyela en el backup!)
  servicio   systemctl status ${SERVICE}
  logs       journalctl -u ${SERVICE} -f

Siguientes pasos:
  1. DNS: crea los registros A (IPv4) y AAAA (IPv6) de api.tudominio.com
     apuntando a la IP del VPS.
  2. Firewall: abre SOLO 80/tcp y 443/tcp. NO abras 8787 ni 9100.
       sudo ufw allow 80,443/tcp
  3. TLS: elige UNA opción (no ambas):
       - Caddy (recomendado): deploy/linux/Caddyfile
       - nginx + certbot:      deploy/linux/nginx.conf
     Reemplaza api.tudominio.com por tu dominio real.
  4. Verifica: curl -fsS https://api.tudominio.com/api/v1/health
  5. Backup: scripts/backup.sh + cron/systemd timer; guarda secrets.key y el env.
  6. Revisa la guía completa: deploy/linux/README.md

EOF
