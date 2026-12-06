#!/usr/bin/env bash
# Genera una AppImage del escritorio (Linux).
#
#   scripts/package-appimage.sh
#
# Requisitos: cargo build release, curl, y `appimagetool` (se descarga solo).
# Aviso: la AppImage hereda la glibc del host donde se compila; para
# distribuirla a distros viejas hay que generarla en CI con Ubuntu 22.04.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
DIST="$ROOT/dist"
APPDIR="$DIST/AppDir"
TOOL="$DIST/appimagetool-x86_64.AppImage"

cargo build --release -p monitex-desktop

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" \
    "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/256x256/apps"

cp target/release/monitex "$APPDIR/usr/bin/monitex"
cp assets/branding/icons/256x256.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/monitex.png"
cp assets/branding/icons/256x256.png "$APPDIR/monitex.png"
cp assets/branding/icons/256x256.png "$APPDIR/.DirIcon"

cat > "$APPDIR/monitex.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Monitex
Comment=Panel de uptime self-hosted o en la nube
Exec=monitex
Icon=monitex
Terminal=false
Categories=Utility;Network;
EOF
cp "$APPDIR/monitex.desktop" "$APPDIR/usr/share/applications/monitex.desktop"

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
exec "$HERE/usr/bin/monitex" "$@"
EOF
chmod +x "$APPDIR/AppRun"

if [[ ! -x "$TOOL" ]]; then
    echo "descargando appimagetool…"
    curl -fsSL -o "$TOOL" \
        https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
    chmod +x "$TOOL"
fi

OUT="$DIST/monitex-${VERSION}-x86_64.AppImage"
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" "$APPDIR" "$OUT"
echo "AppImage: $OUT"
