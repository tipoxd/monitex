#!/usr/bin/env bash
# Cambia el nombre visible del producto (branding.toml) sin tocar el código.
#
# Uso: scripts/rename.sh "Nuevo Nombre" "nuevo-slug" "dev.tunombre.nuevo-slug"
#
# Nivel 1 del renombrado: ver docs/guides/renombrar.md.
set -euo pipefail

if [[ $# -ne 3 ]]; then
    echo "Uso: $0 \"Nombre\" \"slug\" \"reverse.dns.identifier\"" >&2
    exit 2
fi

new_name="$1"
new_slug="$2"
new_identifier="$3"
repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
branding="$repo_root/branding.toml"

if [[ ! -f "$branding" ]]; then
    echo "No encuentro $branding" >&2
    exit 1
fi

python3 - "$branding" "$new_name" "$new_slug" "$new_identifier" <<'PY'
import sys

path, name, slug, identifier = sys.argv[1:5]
lines = open(path, encoding="utf-8").read().splitlines()
section = None
changed = {"name": False, "slug": False, "identifier": False}

for i, line in enumerate(lines):
    stripped = line.strip()
    if stripped.startswith("[") and stripped.endswith("]"):
        section = stripped[1:-1]
        continue
    if section == "product":
        key = stripped.split("=", 1)[0].strip()
        if key in changed:
            lines[i] = f'{key} = "{ {"name": name, "slug": slug, "identifier": identifier}[key] }"'
            changed[key] = True

if not all(changed.values()):
    missing = [key for key, done in changed.items() if not done]
    sys.exit(f"branding.toml: no se encontraron las claves {missing} en [product]")

open(path, "w", encoding="utf-8").write("\n".join(lines) + "\n")
PY

echo "✓ Marca actualizada en branding.toml:"
echo "    nombre:     $new_name"
echo "    slug:       $new_slug"
echo "    identifier: $new_identifier"
echo
echo "Pendiente (nivel 1):"
echo "  1. Reemplazar assets/branding/logo.svg y logo-dark.svg."
echo "  2. Actualizar el título del README y la carpeta del vault de Obsidian."
echo "  3. Comprobar restos: rg -i '<nombre anterior>' --glob '!target'"
echo
echo "Los nombres internos de crates y binarios (monitex-*) no cambian:"
echo "eso es el nivel 2 y es opcional (docs/guides/renombrar.md)."
