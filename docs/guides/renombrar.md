# Renombrar el producto y cambiar el logo

"Monitex" es un nombre provisional. Hay dos niveles de renombrado: el visible
(cambia en minutos) y el profundo (crates, binarios, proyectos móviles).

## Nivel 1 — Marca visible (recomendado, 5 minutos)

Todo lo que ve el usuario sale de `branding.toml` y `assets/branding/`.

1. Edita `branding.toml`:
   ```toml
   [product]
   name = "NuevoNombre"
   slug = "nuevoname"
   identifier = "dev.tunombre.nuevoname"   # no cambiar si ya publicaste
   ```
2. Reemplaza `assets/branding/logo.svg`, `logo-dark.svg` e (F5)
   `icon-1024.png`.
3. `cargo build -p monitex-desktop` y verifica título de ventana y About.
4. Busca restos visibles: `rg -i "monitex" --glob '!target'` → solo quedan
   nombres internos (crates, binarios).
5. Actualiza `README.md` y la carpeta `Monitex/` del vault de Obsidian.

Atajo:

```bash
scripts/rename.sh "NuevoNombre" "nuevoname" "dev.tunombre.nuevoname"
```

(Solo toca `branding.toml` y muestra el checklist de restos; no renombra
crates.)

## Nivel 2 — Nombres internos (1–2 horas, solo si publicas el código)

Los crates se llaman `monitex-*` y los binarios `monitex`, `monitex-server`.
Renombrarlos es opcional: no afecta al usuario. Si decides hacerlo:

```bash
rg -l "monitex" --glob '!target' --glob '!Cargo.lock'
```

Archivos afectados: `Cargo.toml` (workspace y cada crate), `use monitex_core`,
`[[bin]]`, `deploy/monitex.service`, `deploy/docker-compose.yml`,
`deploy/Dockerfile`, `docs/`, `.github/`, `scripts/`.

Checklist posterior:

- [ ] `cargo check --workspace` y `just ci`
- [ ] `cargo packager` genera instaladores con el nombre nuevo
- [ ] Proyecto Android (`android/`) y Xcode (`ios/`) renombrados (F6/F7)
- [ ] `identifier` reverse-DNS actualizado **solo** antes de la primera
      release: cambiarlo después rompe permisos y preferencias en macOS/iOS.
- [ ] Vault de Obsidian renombrado.

## Logo

- Formato: SVG cuadrado, `viewBox="0 0 256 256"`, sin texto incrustado.
- Variantes: `logo.svg` (fondo claro) y `logo-dark.svg` (fondo oscuro).
- Regla: el logo no contiene el nombre; así el nivel 1 no toca la imagen.
- Iconos de instalador (F5): `cargo xtask icons` genera `.ico`, `.icns` y PNGs
  128/256/512 desde `icon-1024.png`.
