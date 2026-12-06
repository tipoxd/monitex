# Runbook: rotación de secretos

## 1. Clave maestra de cifrado (`MONITEX_SECRET_KEY`)

Cifra `secret_enc` de canales y `headers_json` sensibles. Rotarla obliga a
re-cifrar todos los registros.

```bash
# 1. Backup primero
sqlite3 /var/lib/monitex/monitex.db ".backup '/backup/pre-rotacion.db'"

# 2. Generar clave nueva (32 bytes base64)
openssl rand -base64 32

# 3. Herramienta de re-cifrado (F2, `monitex-server secrets rotate`)
MONITEX_SECRET_KEY=<vieja> monitex-server secrets rotate --new-key <nueva>

# 4. Actualizar env/systemd y reiniciar
systemctl restart monitex
```

Verificación: enviar prueba a un canal Telegram y a uno SMTP; ambos deben
llegar. Si un secreto no descifra, el canal aparece como `failed` en la UI
(no se pierden los datos, solo la credencial).

## 2. Token del bot de Telegram

Con la CLI (no hace falta borrar el canal, F5.2):

```bash
# 1. BotFather → /revoke y copia el token nuevo.
# 2. Rótalo en el canal:
monitex-server --db ./monitex.db channels set-secret <id> --bot-token "123456:NUEVO"
# 3. Prueba real:
monitex-server --db ./monitex.db channels test <id>
```

También se puede recrear el canal desde la UI (borrar + crear).

## 3. Contraseña SMTP

Cambiar en el proveedor y rotarla en el canal:

```bash
monitex-server --db ./monitex.db channels set-secret <id> --smtp-password "nueva"
monitex-server --db ./monitex.db channels test <id>
```

Si el proveedor exige app-password, usar esa (nunca la del usuario).

## 4. Tokens de sesión (usuarios)

- Revocar sesiones individuales: `DELETE /api/v1/auth/sessions/:id` (F3).
- Compromiso: revocar todas, forzar cambio de contraseña y revisar canales
  (los secretos pudieron quedar expuestos si el atacante accedió a la BD).

## 5. Reglas permanentes

- Nunca reutilizar la misma clave maestra en dos instancias.
- Nunca commitear claves ni pegarlas en issues.
- Documentar cada rotación en la bitácora del vault (fecha, motivo, quién).
