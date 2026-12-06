# Protección de la rama `main` en GitHub

Objetivo: evitar pushes directos, force pushes y merges sin CI en la rama
principal, sin bloquear a un mantenedor único.

## Reglas recomendadas (ruleset)

| Regla | Valor | Por qué |
|---|---|---|
| Rama objetivo | `refs/heads/main` | Solo la principal |
| Borrado | bloqueado | Evita perder la rama por accidente |
| Force push | bloqueado | Evita reescribir historia publicada |
| Pull request obligatorio | sí | Nada entra sin revisión/CI |
| Aprobaciones | **0** | En un repo de un solo mantenedor GitHub no permite autoaprobarse; con 1 nadie podría mergear |
| Resolver conversaciones | sí | Cierra hilos antes de mergear |
| Checks requeridos | `check (ubuntu-latest)`, `check (windows-latest)`, `check (macos-latest)` | Los tres jobs de `.github/workflows/ci.yml` |
| Rama actualizada | no (`strict=false`) | Evita rebases constantes; GitHub prueba el merge con el PR |
| Bypass | ninguno | El admin puede editar el ruleset si hay una emergencia |

Se aplica con rulesets (recomendado frente a la protección clásica) y se puede
probar antes en modo **Evaluate**:
[Rulesets best practices](https://wellarchitected.github.com/library/governance/recommendations/managing-repositories-at-scale/rulesets-best-practices/).

```bash
# Con un token de administración del repo:
GITHUB_TOKEN=github_pat_... scripts/setup-github-protection.sh --evaluate
GITHUB_TOKEN=github_pat_... scripts/setup-github-protection.sh
```

Manual: **Settings → Rules → Rulesets → New branch ruleset**, importa/crea las
reglas de `.github/rulesets/main.json`.

## Errores comunes que debes evitar

1. **Nombres de checks que no coinciden.** El check requerido es el `name:`
   renderizado del job; con matriz son `check (ubuntu-latest)`, etc. Si renombras
   el job o cambias la matriz, actualiza el ruleset o todos los PR quedan
   bloqueados para siempre ([ejemplo real](https://github.com/njrini99-code/helmv3/blob/0a42b76a8f8fc154330a2783d5ee98cdf4fcd76b/memory/incidents/feature_awareness_system/INC-2026-08-19-codeql-matrix-rename-phantom-checks.md),
   [troubleshooting oficial](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks)).
2. **Checks que se saltan y no se reportan.** Un job condicional que no se
   ejecuta no satisface el requisito; haz que reporte `skipped` o no lo marques
   como requerido ([caso](https://github.com/collective/icalendar/pull/1284)).
3. **Aprobaciones obligatorias en solitario.** GitHub no permite aprobar tu
   propio PR; con 1 aprobación te bloqueas a ti mismo. Usa 0 o un segundo
   revisor real ([experiencia](https://raw.githubusercontent.com/jikig-ai/soleur/e1478fd9b169bd81a808b3995c750c182c1a2fbe/knowledge-base/project/learnings/best-practices/2026-06-03-merge-is-authorization-rests-on-codeowners-review-impossible-on-solo-repo.md)).
4. **Force push/borrado sin plan de recuperación.** Si te bloqueas, un admin
   puede editar/desactivar el ruleset; documenta el bypass de emergencia. No
   actives “require signed commits” o “linear history” de golpe si tu flujo
   actual usa merge commits.
5. **Activar en producción sin evaluar.** Empieza en `evaluate`, comprueba que
   los checks aparecen en un PR real y luego pasa a `active`.
6. **Olvidar los tags.** `v*` se puede proteger aparte; no reetiquetes releases
   ya publicadas con `git tag -f` si activas no-fast-forward en tags.
7. **Protección no es seguridad completa.** Activa también Dependabot alerts,
   secret scanning/push protection (repo público), CodeQL si aplica y limita
   permisos de GitHub Actions.

## Flujo después de activarlo

```text
main protegido
  └─ rama feature/*  → push → Pull Request → CI (3 checks) → merge
```

- Ya **no se puede** `git push origin main` directamente.
- Los cambios de agentes/automatización deben ir a una rama y abrir PR; para
  mergear por API hace falta un token con permiso de escritura (no lo guardes
  en el repo).
- Los tags de release se crean sobre un commit ya mergeado.

## Comprobación

1. **Settings → Rules**: ruleset activo sobre `main`.
2. Abre un PR de prueba: deben aparecer los 3 checks.
3. Intenta `git push origin main` directo: debe fallar con “protected branch”.
4. Comprueba que un PR con CI rojo no se puede mergear.
