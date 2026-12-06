# Seguridad

Un monitor guarda URLs internas y credenciales de notificación: es un objetivo
atractivo si la instancia se expone a Internet. Estas son las reglas mínimas
que se revisan en cada PR.

## 1. Superficie de ataque

| Superficie | Riesgo | Mitigación |
|---|---|---|
| API pública | Fuerza bruta, fuga de datos entre cuentas | Rate limit, tokens hasheados, filtro obligatorio por `account_id` |
| SSRF (probes) | El usuario apunta a `http://169.254.169.254` o a la red interna | Lista de bloqueo de IPs privadas/loopback/metadata **en cloud**; en self-hosted se permite (es el caso de uso: vigilar su LAN) |
| Secretos de canales | Robo de bot token / SMTP | Cifrado en reposo, nunca devueltos por la API |
| Base de datos | Copia robada | Dueño `monitex` + `0600` + backup cifrado |
| Reverse proxy | TLS mal configurado | Solo HTTPS en cloud; HSTS; docs de Caddy/nginx |
| Dependencias | Supply chain | `Cargo.lock` versionado, `cargo-deny`, Dependabot |

## 2. Autenticación

- Contraseñas con `argon2id` (parámetros por defecto de `argon2`: m=19456,
  t=2, p=1), hash guardado con salt.
- Login devuelve un **token opaco** de 32 bytes (base64url); en BD solo se
  guarda `SHA-256(token)`. Expira a los 30 días; se puede revocar.
- Comparaciones en tiempo constante (`subtle`).
- Rate limit de login: 5 intentos/min por IP + email, backoff exponencial.
- Cloud: registro con verificación de email (F8); self-hosted: sin registro,
  el primer arranque crea la cuenta.

## 3. Autorización y aislamiento

- Middleware extrae `account_id` del token; **ningún** handler consulta sin
  filtrar por cuenta.
- En cloud, administradores de Monitex no tienen endpoint para leer datos de
  clientes en v1 (solo acceso a BD con procedimiento documentado).
- Tests obligatorios: dos cuentas con datos y verificar que cada una solo ve
  lo suyo (HTTP 404, no 403, para no filtrar existencia).

## 4. Secretos

- Clave maestra en `MONITEX_SECRET_KEY` (env) o `secrets.key` `0600`.
- Rotación documentada en `runbooks/rotar-secretos.md`.
- Redacción en logs: nunca se imprime `config_json` completo ni `secret_enc`;
  el `Debug` de los tipos de configuración está implementado a mano para
  ocultar credenciales (`impl Debug` con `***`).
- Los backups incluyen `secret_enc`, por lo que el backup hereda la
  sensibilidad de la clave maestra: se guarda fuera del servidor.

## 5. Transporte y despliegue

- Cloud y self-hosted expuesto: reverse proxy con TLS (Caddy recomendado),
  HTTP interno en `127.0.0.1`.
- systemd con hardening: `NoNewPrivileges`, `ProtectSystem=strict`,
  `ReadWritePaths=/var/lib/monitex`, `PrivateTmp`, usuario sin shell.
- Docker: usuario no root, volumen para datos, sin `--privileged`.

## 6. Datos y privacidad

- No se guarda el cuerpo de las respuestas HTTP (solo status, latencia y
  clasificación de error).
- `headers_json` puede contener tokens Bearer del usuario: se cifra igual que
  los secretos de canales.
- Borrado de cuenta (cloud, F8): purga en cascada de proyectos, monitores,
  resultados, incidentes, canales y outbox en una transacción; se conserva un
  registro anónimo de facturación si la ley lo exige.

## 7. Reporte de vulnerabilidades

Ver `SECURITY.md` en la raíz. No se abre un issue público con el detalle.
