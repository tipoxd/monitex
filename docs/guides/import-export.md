# Exportar e importar proyectos y monitores

Monitex puede volcar todos los proyectos y monitores de una cuenta a un JSON
**universal** (`monitex.projects` v1) y volver a importarlos en la misma cuenta,
en otra instalación o en otra herramienta. El formato es el mismo para la CLI,
la API y la UI: no incluye IDs internos, historial ni secretos de canales.

Está disponible por:

- CLI: `monitex-server projects export` / `projects import` (con `--dry-run`).
- API: `GET /api/v1/projects/export` y `POST /api/v1/projects/import`.
- Cliente HTTP (`monitex-client`): `Client::export_projects` /
  `Client::import_projects`.

## Formato

```json
{
  "format": "monitex.projects",
  "version": 1,
  "exported_at": 1790000000000,
  "projects": [
    {
      "name": "APIs Laravel",
      "color": null,
      "monitors": [
        {
          "name": "api-pagos",
          "kind": "http",
          "target": "https://api.ejemplo.com/health",
          "method": "GET",
          "headers": { "Authorization": "Bearer ..." },
          "expected_status": 200,
          "keyword": null,
          "interval_s": 60,
          "timeout_ms": 10000,
          "retries_down": 3,
          "retries_up": 2,
          "enabled": true
        }
      ]
    }
  ]
}
```

| Campo | Tipo | Notas |
|---|---|---|
| `format` | string | Siempre `monitex.projects`. Obligatorio. |
| `version` | número | Siempre `1`. Obligatorio. |
| `exported_at` | número | Milisegundos desde epoch UTC; informativo (por defecto `0` si falta). |
| `projects[].name` | string | Nombre visible. Obligatorio. |
| `projects[].color` | string \| null | Color de acento `#RRGGBB`. |
| `projects[].monitors` | array | Monitores **anidados** en su proyecto. |
| `monitors[].name` | string | Obligatorio. |
| `monitors[].kind` | string | `http`, `tcp` o `heartbeat`. Obligatorio. |
| `monitors[].target` | string | URL `http(s)://...` (http/heartbeat) o `host:puerto` (TCP). Obligatorio. |
| `monitors[].method` | string \| null | `GET`, `HEAD` o `POST`; `null`/ausente = `GET`. |
| `monitors[].headers` | objeto | Cabeceras extra. **Pueden contener tokens** (ver seguridad). |
| `monitors[].expected_status` | número \| null | Status exacto esperado; `null` = cualquier 2xx/3xx. |
| `monitors[].keyword` | string \| null | Texto que debe aparecer en el body. |
| `monitors[].interval_s` | número | Segundos entre chequeos (defecto `60`). |
| `monitors[].timeout_ms` | número | Timeout del chequeo en ms (defecto `10000`). |
| `monitors[].retries_down` | número | Fallos consecutivos para abrir incidente (defecto `3`). |
| `monitors[].retries_up` | número | Éxitos consecutivos para resolverlo (defecto `2`). |
| `monitors[].enabled` | booleano | Activo al crear (defecto `true`). |

Los campos opcionales tienen valores por defecto pensados para importar
archivos mínimos; un monitor con solo `name`, `kind` y `target` es válido. Los
campos desconocidos se ignoran (compatibilidad con extensiones de otras
herramientas).

`exported_at` es solo informativo salvo que otra herramienta decida usarlo. El
formato no transporta IDs de proyecto, IDs de monitor, tokens de canales de
notificación, asociaciones monitor↔canal ni historial de chequeos/incidentes.

## CLI

```bash
# JSON a stdout (útil para pipes; el aviso de seguridad va a stderr)
monitex-server --db ./monitex.db projects export

# JSON a un archivo con permisos 0600
monitex-server --db ./monitex.db projects export --output proyectos.json

# Validar sin crear nada y ver el resumen
monitex-server --db ./monitex.db projects import proyectos.json --dry-run

# Importar de verdad (creados/omitidos + avisos)
monitex-server --db ./monitex.db projects import proyectos.json
```

- `projects export` incluye los headers de cada monitor. Al escribir con
  `--output` el archivo queda con permisos `0600` y la CLI recuerda que es
  material sensible. Sin `--output` el aviso se imprime por `stderr` para no
  contaminar el JSON de `stdout`.
- `projects import FILE` lee el archivo (máximo 5 MB), lo valida como JSON y
  aplica las mismas comprobaciones que la API. Muestra cuántos proyectos y
  monitores se crearon, cuántos se omitieron y los avisos.
- `--dry-run` valida el archivo, los límites y las cuotas y muestra lo que *se
  crearía* sin escribir en la base de datos.

## API

```http
GET /api/v1/projects/export
Authorization: Bearer <token>
```

```bash
curl -s -H "Authorization: Bearer $TOKEN" \
  http://127.0.0.1:8787/api/v1/projects/export > proyectos.json
```

```http
POST /api/v1/projects/import
Authorization: Bearer <token>
Content-Type: application/json

<el JSON completo>
```

La respuesta de importación es un `ImportReport`:

```json
{
  "projects_created": 2,
  "projects_skipped": 1,
  "monitors_created": 3,
  "monitors_skipped": 1,
  "warnings": [
    "el proyecto «Web» ya existe en la cuenta: omitido",
    "monitor «api-legacy» (proyecto «APIs Laravel»): el intervalo mínimo de tu plan es 300 s (recibido 60)"
  ]
}
```

- Los dos endpoints exigen token: sin él responden `401`.
- `POST /api/v1/projects/import` acepta como máximo **5 MB** de cuerpo; por
  encima, axum responde `413`.
- Formato/versión o límites inválidos → `400` (`error: "validation"`).
- Cuota del plan insuficiente → `402` (`error: "plan_limit"`), **sin crear
  nada**.
- Falla de base de datos → `500`.
- La API nunca cachea el export: contiene headers sensibles.

## Seguridad: el archivo es sensible

**El JSON incluye los headers de los monitores**, que en la práctica suelen
llevar tokens (`Authorization: Bearer ...`, `X-Api-Key`, ...). Esas cabeceras
son secretos aunque Monitex cifre los secretos de los *canales* de
notificación: los headers de un monitor se guardan tal cual para poder
repetirlos en cada chequeo.

- Trata el archivo como si fuera una contraseña: no lo subas a git, no lo
  adjuntes en chats y bórralo cuando ya no lo necesites.
- La CLI escribe con permisos `0600` en Unix; si rediriges `stdout` a un
  archivo, fija tú los permisos (`umask 077` o `chmod 600`).
- Los errores y los avisos de importación **no** repiten valores de headers:
  solo incluyen nombres de proyecto/monitor del propio archivo y motivos de
  validación.
- Importa únicamente archivos de los que te fíes: importar un archivo ajeno
  equivale a aceptar sus targets y cabeceras en tu cuenta.
- `export` no incluye tokens de canales, IDs ni historial; esos datos no se
  pueden reconstruir desde el archivo.

## Conflictos y omisiones

La importación **no es atómica**: crea lo válido y salta lo conflictivo,
informando en el reporte. Reglas:

- **Proyecto ya existente en la cuenta**: se compara el nombre (sin espacios
  extremos, distinguiendo mayúsculas). Si coincide, se **salta el proyecto
  entero**: no se crea ni se tocan sus monitores. Cuenta en
  `projects_skipped` y deja un aviso.
- **Nombre repetido dentro del archivo**: la primera aparición se intenta; las
  siguientes se saltan igual que un conflicto (y sus monitores no se crean).
- **Proyecto sin nombre**: se salta con aviso.
- **Slug**: se deriva del nombre (`slugify`). Si ya existe en la cuenta, se
  prueba `-2`, `-3`, ... (`apis-laravel`, `apis-laravel-2`, ...). El slug nunca
  provoca un conflicto de importación.
- **Monitor inválido**: tipo desconocido, método HTTP inválido o configuración
  que no pasa la validación del plan/absoluta (intervalo mínimo del plan,
  timeout, reintentos, headers, keyword, target...). Se salta ese monitor y
  **se siguen importando los demás**; cuenta en `monitors_skipped` con un
  aviso que indica el nombre del monitor y el motivo.
- Un proyecto creado sin monitores válidos queda creado (con sus avisos).

Volver a importar el mismo archivo en la misma cuenta es seguro por diseño:
todos los proyectos ya existirán y se saltarán (no se duplican monitores).

## Cuotas y límites

Antes de crear nada se comprueba que la importación completa quepa en el plan:

- `store.plan(account.plan_code)` + `count_projects` + `count_monitors`.
- Se cuentan solo los proyectos que se crearían y los monitores de esos
  proyectos (los proyectos saltados por conflicto no consumen cuota).
- Si `count + nuevos` supera `max_projects` o `max_monitors` (cuando el plan
  tiene tope; `-1` = ilimitado, self-hosted), se devuelve `402`
  (`plan_limit`) / error de cuota en la CLI **sin crear nada**.
- Los monitores que luego se omitan por validación no se "recuperan": la
  comprobación es conservadora y puede rechazar un archivo que, tras saltar
  monitores inválidos, sí habría cabido. En ese caso corrige el archivo o sube
  de plan.

Límites anti-DoS del archivo (además del cuerpo de 5 MB del endpoint):

| Límite | Valor |
|---|---|
| Proyectos por archivo | 200 |
| Monitores por archivo | 5000 |
| Cuerpo HTTP de `POST /projects/import` | 5 MB |

Superarlos devuelve `400` claro (o `413` si es el cuerpo HTTP) y no crea nada.

## Ejemplo de flujo entre instalaciones

```bash
# En la instalación origen
monitex-server --db ./origen.db projects export --output proyectos.json

# Copia segura del archivo (scp/rsync con permisos restrictivos)
scp proyectos.json usuario@otro-host:/tmp/proyectos.json

# En la instalación destino: validar y luego importar
monitex-server --db ./destino.db projects import /tmp/proyectos.json --dry-run
monitex-server --db ./destino.db projects import /tmp/proyectos.json

# Comprobar
monitex-server --db ./destino.db projects list
monitex-server --db ./destino.db monitors list
```

Si el plan destino es más restrictivo (por ejemplo `free` con intervalo mínimo
de 300 s), los monitores con `interval_s` menor se omitirán con un aviso; la
cuota se valida antes de crear nada.

## UI y plataformas

- En escritorio Linux el diálogo de archivos de CPUI usa `zenity` o `kdialog`;
  instala uno si el menú no abre el selector.
- En Android/iOS los ítems de exportar/importar se ocultan porque CPUI no
  implementa `FileDialog`; usa la CLI o la API desde esos dispositivos.
- El archivo exportado puede contener tokens en `headers`: la CLI lo escribe
  con permisos `0600`, pero un diálogo gráfico no controla los permisos del
  destino. Revísalos antes de compartirlo.
