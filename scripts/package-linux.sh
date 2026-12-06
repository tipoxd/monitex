#!/usr/bin/env bash
# Empaqueta Monitex para Linux.
#
#   scripts/package-linux.sh            # binarios release + tar.gz (siempre)
#   scripts/package-linux.sh --deb      # además .deb (requiere dpkg-deb: Debian/Ubuntu)
#
# Salida en dist/:
#   monitex-linux-<version>-x86_64.tar.gz
#   monitex-server_<version>_amd64.deb        (con --deb)
#   monitex-desktop_<version>_amd64.deb       (con --deb)
#
# Nota: un binario enlazado contra una glibc más nueva no corre en distros
# viejas. Los .deb deben generarse en un host Debian/Ubuntu de referencia
# (idealmente CI), no en un Arch/CachyOS.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
DIST="$ROOT/dist"
BUILD_DEB=0
for arg in "$@"; do
    case "$arg" in
        --deb) BUILD_DEB=1 ;;
        *) echo "uso: $0 [--deb]" >&2; exit 2 ;;
    esac
done

echo "== Monitex $VERSION: build release =="
cargo build --release -p monitex-server -p monitex-desktop

mkdir -p "$DIST"
TARBALL="$DIST/monitex-linux-${VERSION}-x86_64.tar.gz"
STAGE="$DIST/stage"
rm -rf "$STAGE"
mkdir -p "$STAGE/monitex-$VERSION/"{bin,deploy,examples,docs}

cp target/release/monitex-server "$STAGE/monitex-$VERSION/bin/"
cp target/release/monitex "$STAGE/monitex-$VERSION/bin/"
cp deploy/monitex.service deploy/monitex.env.example "$STAGE/monitex-$VERSION/deploy/"
cp examples/monitex.toml.example "$STAGE/monitex-$VERSION/examples/"
cp README.md "$STAGE/monitex-$VERSION/"

cat > "$STAGE/monitex-$VERSION/INSTALL.txt" <<'EOF'
Monitex (tarball)
=================
1. Copia bin/monitex-server a /usr/local/bin/ (o ~/.local/bin/).
2. Copia deploy/monitex.service a /etc/systemd/system/ y deploy/monitex.env.example a
   /etc/monitex/monitex.env (edita MONITEX_DB y MONITEX_SECRET_KEY).
3. monitex-server users add --email tu@email --password "tu-clave-larga"
4. systemctl enable --now monitex
5. App de escritorio: bin/monitex (Linux, requiere X11/Wayland).

Sin root: servicio de usuario en ~/.config/systemd/user/ (systemctl --user).
EOF

tar -C "$STAGE" -czf "$TARBALL" "monitex-$VERSION"
echo "tarball: $TARBALL"

if [[ "$BUILD_DEB" -eq 1 ]]; then
    if ! command -v dpkg-deb >/dev/null; then
        echo "ERROR: --deb requiere dpkg-deb (Debian/Ubuntu)." >&2
        exit 1
    fi
    build_deb() {
        local name="$1" pkgdir="$2" files="$3"
        rm -rf "$pkgdir"
        mkdir -p "$pkgdir/DEBIAN"
        cat > "$pkgdir/DEBIAN/control" <<EOF
Package: $name
Version: $VERSION
Section: utils
Priority: optional
Architecture: amd64
Maintainer: Monitex <rosalesvallorani@gmail.com>
Description: Monitex uptime monitor
 Vigila APIs, sitios y proyectos y avisa por Telegram o email.
EOF
        eval "$files"
        dpkg-deb --build "$pkgdir" "$DIST/${name}_${VERSION}_amd64.deb" >/dev/null
        echo "deb: $DIST/${name}_${VERSION}_amd64.deb"
    }

    SERVER_PKG="$DIST/deb-server"
    build_deb "monitex-server" "$SERVER_PKG" '
        install -Dm755 target/release/monitex-server "$pkgdir/usr/local/bin/monitex-server"
        install -Dm644 deploy/monitex.service "$pkgdir/lib/systemd/system/monitex.service"
        install -Dm644 deploy/monitex.env.example "$pkgdir/etc/monitex/monitex.env.example"
        install -Dm644 examples/monitex.toml.example "$pkgdir/usr/share/monitex/monitex.toml.example"
    '

    DESKTOP_PKG="$DIST/deb-desktop"
    build_deb "monitex-desktop" "$DESKTOP_PKG" '
        install -Dm755 target/release/monitex "$pkgdir/usr/bin/monitex"
        install -Dm644 assets/branding/logo.svg "$pkgdir/usr/share/icons/hicolor/scalable/apps/monitex.svg"
        for size in 128 256 512; do
            install -Dm644 "assets/branding/icons/${size}x${size}.png" \
                "$pkgdir/usr/share/icons/hicolor/${size}x${size}/apps/monitex.png"
        done
        mkdir -p "$pkgdir/usr/share/applications"
        printf "%s\n" "[Desktop Entry]" "Type=Application" "Name=Monitex" \
          "Comment=Panel de uptime self-hosted o en la nube" "Exec=monitex" \
          "Icon=monitex" "Terminal=false" "Categories=Utility;Network;" \
          > "$pkgdir/usr/share/applications/monitex.desktop"
    '
fi

echo "== listo: $DIST =="
ls -la "$DIST"
