# ADR 0002 — CPUI como framework de UI multiplataforma

- **Estado**: aceptada (con riesgo vigilado)
- **Fecha**: 2026-12-05
- **Contexto**: se quiere la misma app en Linux, Windows, macOS, Android e iOS,
  escrita en Rust, ligera y sin Electron.

## Contexto

Opciones evaluadas:

| Opción | Desktop | Móvil | Peso | Lenguaje UI | Madurez |
|---|---|---|---|---|---|
| **CPUI 0.1.3** | ✅ verificado | ⚠️ experimental (simulador/emulador) | ~2 MB binario, 27 MB RAM | Rust | 0.1.x, API cambiando |
| Tauri 2 | ✅ | ✅ (v2) | ~10 MB + WebView del sistema | HTML/JS | maduro |
| Dioxus | ✅ | ⚠️ | medio | Rust (RSX) | maduro-ish |
| Slint | ✅ | ⚠️ | pequeño | Rust/Slint | bueno |
| Flutter / KMP+Compose | ✅ | ✅ | grande | Dart/Kotlin | maduro |

CPUI es la única opción que cumple *Rust puro + UI nativa + un solo código +
muy ligero*, y es la que el autor quiere usar. Su punto débil es que está en
0.1.x: la API cambia entre versiones menores y móvil en dispositivo real aún
está en el roadmap.

## Decisión

Usar CPUI con las siguientes salvaguardas:

1. **Versión pinneada exacta** en `[workspace.dependencies]` (`cpui = "=0.1.3"`);
   actualizar es un PR dedicado con capturas antes/después.
2. **UI aislada** en `crates/monitex-ui`; ninguna otra crate importa `cpui`.
   Container widgets propios (`card`, `pill`, `page`) para amortiguar cambios
   de API.
3. **La UI no contiene lógica de negocio**: solo presenta estado y llama a
   `monitex-client`.
4. **Plan B documentado**: si CPUI no alcanza móvil en un plazo razonable, se
   reemplaza `monitex-ui` por Tauri (web) manteniendo `client` y `api`. El
   producto sigue funcionando headless entretanto (API + status page).

## Consecuencias

- Desktop (Linux primero) es el objetivo realista de v1.
- Móvil se planifica en F6/F7 y puede requerir parches propios de CPUI.
- No hay tray icon, autostart ni single-instance en CPUI 0.1.x → el modo
  "vigilar 24/7" vive en el servidor, no en la app (ver ADR 0004).
- Riesgo aceptado y registrado: si CPUI rompe la compilación, el proyecto no
  se queda sin producto, solo sin panel nativo temporalmente.
