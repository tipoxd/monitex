# Política de seguridad

## Versiones soportadas

| Versión | Soporte |
|---|---|
| 0.1.x (desarrollo) | Sí |
| < 0.1 | No |

## Reportar una vulnerabilidad

**No abras un issue público.** Escribe a
**rosalesvallorani@gmail.com** con:

- descripción y impacto,
- pasos para reproducir (o PoC),
- versión/commit afectado,
- si lo deseas, una propuesta de arreglo.

Compromisos:

- acuse de recibo en 72 h,
- evaluación inicial en 7 días,
- crédito en el aviso público si lo quieres (o anonimato).

## Alcance

- Servidor `monitex-server` y su API.
- Apps de escritorio y móviles de este repo.
- Plantillas de despliegue (`deploy/`).

Fuera de alcance: CPUI (reportar en su repo), servidores de terceros,
configuraciones de TLS responsabilidad del operador.

## Buenas prácticas para operadores

- HTTPS obligatorio si se expone a Internet.
- `MONITEX_SECRET_KEY` propia y respaldada; permisos `0600`.
- Actualizar tras cada release con backup previo
  (`docs/runbooks/backup-restore.md`).
- Revisar `docs/architecture/security.md` antes de abrir puertos.
