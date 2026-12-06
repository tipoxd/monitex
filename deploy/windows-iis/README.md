# Despliegue de Monitex en VPS Windows + IIS

Ejemplo de referencia para publicar **Monitex Server** (`monitex-server.exe`)
en un VPS Windows usando **IIS + Application Request Routing (ARR) + URL
Rewrite** como reverse proxy TLS, y **NSSM** como gestor del servicio.

La API escucha **solo** en `127.0.0.1:8787`. IIS recibe el tráfico público en
`https://api.tudominio.com` (443), termina TLS y hace proxy al loopback. La base
SQLite y la clave maestra viven en `C:\ProgramData\Monitex`.

> Este documento asume un servidor dedicado a Monitex. Sustituye
> `api.tudominio.com`, las rutas y las versiones por las de tu entorno. Prueba
> siempre primero en un entorno de staging.

## Arquitectura

```text
                 Internet
                    |
          HTTPS 443 | HTTP 80 (solo redirección/ACME)
                    v
        +-------------------------+
        |  IIS                    |
        |  - binding 443 + TLS    |
        |  - URL Rewrite          |
        |  - ARR proxy            |
        +-----------+-------------+
                    | HTTP loopback
                    v  127.0.0.1:8787
        +-------------------------+
        | monitex-server.exe      |
        | (servicio NSSM,         |
        |  LocalService)          |
        +-----------+-------------+
                    |
                    v
        C:\ProgramData\Monitex\
          monitex.db  (SQLite)
          secrets.key (clave maestra)
          logs\
```

Componentes y responsabilidades:

| Componente | Función |
|---|---|
| IIS | Publica 80/443, TLS, HSTS, límites de petición y reverse proxy. |
| ARR | Habilita el proxy de IIS hacia `127.0.0.1:8787`. |
| URL Rewrite | Redirige HTTP a HTTPS y reescribe las rutas al backend. |
| NSSM | Ejecuta `monitex-server.exe` como servicio de Windows con reinicio automático. |
| Monitex Server | API `api/v1`, motor de chequeos, SQLite y cifrado de secretos. |

Puertos:

| Puerto | Escucha | Público | Uso |
|---|---|---|---|
| 80 | IIS | Sí (redirige a 443) | Validación ACME y redirección HTTP. |
| 443 | IIS | Sí | API pública con TLS. |
| 8787 | `127.0.0.1` | **No** | Backend de Monitex. |
| 9100 | `127.0.0.1` | **No** | Métricas Prometheus (opcional). |

## 1. Requisitos

### 1.1 Sistema operativo y hardware

- Windows Server 2019/2022 (recomendado) o Windows 10/11 de 64 bits para
  pruebas.
- 2 vCPU, 2 GB de RAM y 20 GB de disco como mínimo orientativo.
- Acceso RDP/WinRM solo desde redes de administración.
- PowerShell 5.1 o superior, ejecutado **como Administrador**.
- Reloj sincronizado (importante para TLS y para los chequeos).

### 1.2 Software

| Software | Para qué | Enlace |
|---|---|---|
| IIS | Publicar 80/443 y alojar `web.config`. | <https://www.iis.net/> |
| Application Request Routing 3.0 | Proxy inverso de IIS. | <https://www.iis.net/downloads/microsoft/application-request-routing> |
| URL Rewrite 2.1 | Reglas de proxy y redirección. | <https://www.iis.net/downloads/microsoft/url-rewrite> |
| VC++ Redistributable 2015-2022 x64 | `monitex-server.exe` es un binario Rust MSVC y necesita el runtime de Visual C++. | <https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist> |
| NSSM 2.24 | Registrar el binario como servicio. | <https://nssm.cc/download> |
| win-acme | Certificado Let's Encrypt para IIS (alternativa: Cloudflare). | <https://www.win-acme.com/> |
| Python 3.8+ (64 bits) | Solo para `backup-monitex.ps1` (módulo `sqlite3`). | <https://www.python.org/downloads/windows/> |

Instala IIS:

```powershell
# Windows Server
Install-WindowsFeature -Name Web-Server -IncludeManagementTools

# Windows 10/11 (PowerShell como administrador)
Enable-WindowsOptionalFeature -Online -All `
  -FeatureName IIS-WebServerRole, IIS-WebServer, IIS-ManagementConsole
```

Después instala **URL Rewrite primero** y **ARR después**, y reinicia
(`iisreset /noforce`) o reinicia el servidor.

### 1.3 DNS y red

- Registro **A** `api.tudominio.com` apuntando a la IP pública del VPS.
  Un registro AAAA solo si el servidor tiene IPv6 bien configurada.
- Puertos **80** y **443** abiertos en el firewall de Windows **y** en el
  firewall del proveedor (security group).
- **No** abras 8787 ni 9100. El backend y las métricas son solo loopback.

Comprueba el DNS desde el servidor:

```powershell
Resolve-DnsName api.tudominio.com
```

Debe devolver la IP pública del VPS. Si usas Cloudflare con proxy activado
(nube naranja), el DNS devolverá IPs de Cloudflare; es normal.

## 2. Descargar e instalar el servidor

### 2.1 Opción rápida: script

Copia la carpeta `deploy\windows-iis` al VPS (por ejemplo, con `scp`, RDP o
clonando el repositorio). El script `install-monitex.ps1` descarga el release,
crea carpetas y ACL, inicializa la BD, crea el admin, registra el servicio con
NSSM y comprueba `/api/v1/health`. **No configura IIS**; imprime los pasos
siguientes.

```powershell
# En PowerShell como Administrador, desde la carpeta deploy\windows-iis
$adminPwd = Read-Host -AsSecureString 'Contraseña del admin (mínimo 8 caracteres)'

.\install-monitex.ps1 `
  -InstallDir 'C:\Monitex' `
  -DataDir 'C:\ProgramData\Monitex' `
  -AdminEmail 'admin@tudominio.com' `
  -AdminPassword $adminPwd `
  -EnableMetrics
```

Parámetros:

| Parámetro | Por defecto | Notas |
|---|---|---|
| `-InstallDir` | `C:\Monitex` | Carpeta del binario. |
| `-DataDir` | `C:\ProgramData\Monitex` | SQLite, `secrets.key` y logs. |
| `-AdminEmail` | vacío | Si está vacío, no se crea admin. |
| `-AdminPassword` | vacío | `SecureString` recomendado. Si se omite y hay email, se pide por consola. |
| `-NssmPath` | busca `nssm` en PATH | No descarga NSSM. |
| `-EnableMetrics` | desactivado | Abre `127.0.0.1:9100`; no lo publiques. |

Si pasas `-AdminPassword` como texto plano, el script avisa de que queda en el
historial. Lo recomendable es `Read-Host -AsSecureString` como en el ejemplo.

Si no existe NSSM:

```text
No se encontró nssm en PATH. Descarga NSSM 2.24 ...
```

Descárgalo, descomprime `win64\nssm.exe` en, por ejemplo,
`C:\Tools\nssm\nssm.exe` y pásalo con `-NssmPath`, o añade esa carpeta al
`PATH`. El script no lo descarga a propósito.

### 2.2 Opción manual: descarga y carpetas

```powershell
$zip = Join-Path $env:TEMP 'monitex-windows-x86_64.zip'
$pkg = Join-Path $env:TEMP 'monitex-pkg'

Invoke-WebRequest `
  -Uri 'https://github.com/tipoxd/monitex/releases/latest/download/monitex-windows-x86_64.zip' `
  -OutFile $zip -UseBasicParsing

Remove-Item $pkg -Recurse -Force -ErrorAction SilentlyContinue
Expand-Archive -LiteralPath $zip -DestinationPath $pkg -Force

New-Item -ItemType Directory -Force `
  -Path C:\Monitex, C:\ProgramData\Monitex, C:\ProgramData\Monitex\logs | Out-Null

Copy-Item (Join-Path $pkg 'monitex-server.exe') C:\Monitex\ -Force

# Verificar el binario y la ayuda del CLI
& C:\Monitex\monitex-server.exe --version
& C:\Monitex\monitex-server.exe --help
```

El ZIP también incluye `monitex.exe` (app de escritorio); para el servidor solo
necesitas `monitex-server.exe`.

Estructura resultante:

```text
C:\Monitex\
  monitex-server.exe

C:\ProgramData\Monitex\
  monitex.db
  secrets.key
  logs\monitex.log
  logs\monitex-error.log

C:\inetpub\monitex\
  web.config
```

## 3. Carpetas y permisos

El servicio se ejecutará como `NT AUTHORITY\LocalService`. SQLite necesita
escribir en la carpeta de datos: el directorio, `monitex.db`, `monitex.db-wal`,
`monitex.db-shm` y `secrets.key`.

### 3.1 ACL con icacls

```powershell
# C:\Monitex: leer/ejecutar para el servicio; full para administradores.
icacls "C:\Monitex" /inheritance:r `
  /grant:r "*S-1-5-32-544:(OI)(CI)F" `
            "*S-1-5-18:(OI)(CI)F" `
            "*S-1-5-19:(OI)(CI)RX"

# C:\ProgramData\Monitex: Modify para LocalService (SQLite y secrets.key).
icacls "C:\ProgramData\Monitex" /inheritance:r `
  /grant:r "*S-1-5-32-544:(OI)(CI)F" `
            "*S-1-5-18:(OI)(CI)F" `
            "*S-1-5-19:(OI)(CI)M"
```

Equivalencias de SID (funcionan aunque Windows esté en español):

| SID | Cuenta |
|---|---|
| `*S-1-5-32-544` | `BUILTIN\Administrators` |
| `*S-1-5-18` | `NT AUTHORITY\SYSTEM` |
| `*S-1-5-19` | `NT AUTHORITY\LocalService` |

Si prefieres usar nombres y tu Windows los tiene en inglés, también vale:

```powershell
icacls "C:\ProgramData\Monitex" /inheritance:r /grant:r `
  "BUILTIN\Administrators:(OI)(CI)F" `
  "NT AUTHORITY\SYSTEM:(OI)(CI)F" `
  "NT AUTHORITY\LocalService:(OI)(CI)M"
```

Comprueba el resultado:

```powershell
icacls "C:\ProgramData\Monitex"
```

`/inheritance:r` quita permisos heredados: solo administradores, SYSTEM y la
cuenta del servicio deben entrar. No des permiso a `Everyone` ni a `Users`.

### 3.2 Cuenta dedicada (alternativa a LocalService)

`LocalService` es una cuenta integrada de bajo privilegio y sirve para este
caso. Si prefieres aislar Monitex con una cuenta local dedicada, detén primero
el servicio (`Stop-Service Monitex`) y aplica los cambios de ACL antes de
volver a arrancarlo:

```powershell
# Crear la cuenta (Windows Server 2016+/Windows 10+)
$svcPwd = Read-Host -AsSecureString 'Contraseña de monitex-svc'
New-LocalUser -Name 'monitex-svc' -Password $svcPwd `
  -PasswordNeverExpires -UserMayNotChangePassword `
  -Description 'Cuenta de servicio de Monitex'

# Darle solo la carpeta de datos y lectura/ejecución del binario
icacls "C:\ProgramData\Monitex" /inheritance:r /grant:r `
  "*S-1-5-32-544:(OI)(CI)F" `
  "*S-1-5-18:(OI)(CI)F" `
  ".\monitex-svc:(OI)(CI)M"

icacls "C:\Monitex" /grant:r ".\monitex-svc:(OI)(CI)RX"

# Si secrets.key ya existe, darle lectura a la cuenta dedicada
if (Test-Path 'C:\ProgramData\Monitex\secrets.key') {
    icacls "C:\ProgramData\Monitex\secrets.key" /inheritance:r /grant:r `
      "*S-1-5-32-544:F" "*S-1-5-18:F" ".\monitex-svc:R"
}

# Cambiar la cuenta del servicio (NSSM concede "Log on as a service")
& C:\Tools\nssm\nssm.exe set Monitex ObjectName ".\monitex-svc" "<contraseña>"
```

Si no quieres que la contraseña quede en el historial, configura la cuenta
desde la pestaña **Log on** de `nssm edit Monitex`. NSSM guarda la contraseña
en el registro del servicio; protégete con una cuenta de servicio gestionada o
un gestor de secretos.

En producción, guarda esa contraseña en un gestor de secretos; no la dejes en
el historial ni en scripts. Si la cuenta se bloquea o caduca, el servicio no
arranca. La alternativa `LocalService` evita gestionar contraseñas.

### 3.3 `secrets.key`

- Se genera sola en el primer arranque del servicio (`run`) o al ejecutar un
  comando que necesite cifrar o descifrar canales, en
  `C:\ProgramData\Monitex\secrets.key`.
- **No** la copies al repositorio, a un chat ni a un ticket.
- Sin ella, los tokens de Telegram y las contraseñas SMTP guardadas en la BD no
  se pueden descifrar. Va siempre junto al backup, pero en un medio cifrado.
- El script de instalación le aplica una ACL restrictiva en cuanto existe. Si
  la creas a mano, restríngela:

```powershell
icacls "C:\ProgramData\Monitex\secrets.key" /inheritance:r /grant:r `
  "*S-1-5-32-544:F" `
  "*S-1-5-18:F" `
  "*S-1-5-19:R"
```

## 4. Inicializar la base de datos y crear el admin

`db init` crea la BD, aplica migraciones y es idempotente: se puede repetir.

```powershell
& C:\Monitex\monitex-server.exe `
  --db 'C:\ProgramData\Monitex\monitex.db' db init
```

Crea el usuario administrador de la API **sin pasar la contraseña por
argumento**. El CLI de Monitex lee `MONITEX_PASSWORD` del entorno cuando no se
usa `--password`:

```powershell
$sec = Read-Host -AsSecureString 'Contraseña del admin (mínimo 8 caracteres)'
$bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($sec)
try {
    $env:MONITEX_PASSWORD = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)
    & C:\Monitex\monitex-server.exe `
      --db 'C:\ProgramData\Monitex\monitex.db' `
      users add --email 'admin@tudominio.com'
}
finally {
    Remove-Item Env:\MONITEX_PASSWORD -ErrorAction SilentlyContinue
    [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr)
    $sec = $null
}
```

La contraseña debe tener **al menos 8 caracteres** (usa una larga y única; el
login es `POST /api/v1/auth/login`). El email se normaliza a minúsculas.

Comprobar:

```powershell
& C:\Monitex\monitex-server.exe --db 'C:\ProgramData\Monitex\monitex.db' users list
& C:\Monitex\monitex-server.exe --db 'C:\ProgramData\Monitex\monitex.db' health
```

Si necesitas cambiar la contraseña más adelante, repite el patrón con
`users set-password --email ...` y `MONITEX_PASSWORD`.

## 5. Servicio de Windows con NSSM

### 5.1 Instalación mediante el script

Ya está incluida en `install-monitex.ps1`. El script registra el servicio con:

```text
Aplicación:      C:\Monitex\monitex-server.exe
Argumentos:      --db "C:\ProgramData\Monitex\monitex.db" --bind 127.0.0.1:8787 run
Directorio:      C:\Monitex
Cuenta:          NT AUTHORITY\LocalService
Inicio:          Automático
Entorno:         MONITEX_DB, MONITEX_BIND, MONITEX_LOG=info
                 (+ MONITEX_METRICS_ENABLED=true y MONITEX_METRICS_BIND=127.0.0.1:9100
                    si se pasa -EnableMetrics)
Logs:            C:\ProgramData\Monitex\logs\monitex.log y monitex-error.log
```

El backend queda **solo** en `127.0.0.1:8787`; el puerto no se abre en el
firewall. NSSM reinicia el proceso si se cae y rota los logs.

### 5.2 Instalación manual con NSSM

```powershell
$nssm = 'C:\Tools\nssm\nssm.exe'
$svc  = 'Monitex'

& $nssm install $svc 'C:\Monitex\monitex-server.exe'
& $nssm set $svc Application 'C:\Monitex\monitex-server.exe'
& $nssm set $svc AppDirectory 'C:\Monitex'
& $nssm set $svc AppParameters '--db "C:\ProgramData\Monitex\monitex.db" --bind 127.0.0.1:8787 run'
& $nssm set $svc DisplayName 'Monitex Server'
& $nssm set $svc Description 'Monitex uptime monitor (API en 127.0.0.1:8787)'
& $nssm set $svc Start SERVICE_AUTO_START
& $nssm set $svc ObjectName 'NT AUTHORITY\LocalService'

# NSSM reemplaza TODO el bloque de variables en cada llamada: pásalas juntas.
& $nssm set $svc AppEnvironmentExtra `
  'MONITEX_DB=C:\ProgramData\Monitex\monitex.db' `
  'MONITEX_BIND=127.0.0.1:8787' `
  'MONITEX_LOG=info' `
  'MONITEX_METRICS_ENABLED=true' `
  'MONITEX_METRICS_BIND=127.0.0.1:9100'

& $nssm set $svc AppStdout 'C:\ProgramData\Monitex\logs\monitex.log'
& $nssm set $svc AppStderr 'C:\ProgramData\Monitex\logs\monitex-error.log'
& $nssm set $svc AppRotateFiles 1
& $nssm set $svc AppRotateOnline 1
& $nssm set $svc AppRotateBytes 1048576

& $nssm start $svc
```

Detalles importantes de NSSM:

- `AppEnvironmentExtra` se define como pares `CLAVE=VALOR` **en una sola
  llamada**. Si ejecutas `nssm set ... AppEnvironmentExtra` dos veces, la
  segunda borra la primera.
- NSSM registra el servicio apuntando a `nssm.exe`: **no muevas ni borres**
  ese ejecutable después de instalar. Si necesitas moverlo, reinstala el
  servicio.
- NSSM crea los logs al arrancar; el directorio
  `C:\ProgramData\Monitex\logs` ya tiene la ACL correcta.
- Si quieres desactivar métricas, vuelve a definir el bloque de entorno sin
  `MONITEX_METRICS_*` y reinicia.

### 5.3 Verificar el servicio

```powershell
Get-Service Monitex
& C:\Tools\nssm\nssm.exe status Monitex
& C:\Tools\nssm\nssm.exe get Monitex AppParameters
& C:\Tools\nssm\nssm.exe get Monitex AppEnvironmentExtra

Invoke-RestMethod http://127.0.0.1:8787/api/v1/health
```

Debe responder un JSON con `status: ok`, `version` y `name`. Los logs están en
`C:\ProgramData\Monitex\logs`.

Si el servicio no arranca, revisa el log y prueba manualmente (como
administrador) para ver el error:

```powershell
& C:\Monitex\monitex-server.exe `
  --db 'C:\ProgramData\Monitex\monitex.db' --bind 127.0.0.1:8787 run
```

Si funciona manualmente pero no como servicio, suele ser ACL, ruta del
ejecutable o configuración de NSSM.

### 5.4 Alternativa: WinSW

[WinSW](https://github.com/winsw/winsw) es un wrapper de servicios en XML, sin
necesidad de conservar un `nssm.exe` aparte. Ejemplo de `Monitex.xml`:

```xml
<service>
  <id>Monitex</id>
  <name>Monitex Server</name>
  <description>Monitex uptime monitor</description>
  <executable>C:\Monitex\monitex-server.exe</executable>
  <arguments>--db "C:\ProgramData\Monitex\monitex.db" --bind 127.0.0.1:8787 run</arguments>
  <workingdirectory>C:\Monitex</workingdirectory>
  <logpath>C:\ProgramData\Monitex\logs</logpath>
  <log mode="roll-by-size">
    <sizeThreshold>10240</sizeThreshold>
    <keepFiles>8</keepFiles>
  </log>
  <env name="MONITEX_LOG" value="info"/>
  <serviceaccount>
    <username>NT AUTHORITY\LocalService</username>
  </serviceaccount>
  <onfailure action="restart" delay="10 sec"/>
</service>
```

Se instala con `Monitex.exe install` (el ejecutable de WinSW renombrado), se
inicia con `Monitex.exe start` y se desinstala con `Monitex.exe uninstall`.
Consulta la documentación de WinSW para la sintaxis exacta de tu versión.

## 6. IIS: sitio, ARR, URL Rewrite y TLS

### 6.1 Comprobar módulos

```powershell
# Debe listar ApplicationRequestRouting y RewriteModule
& "$env:windir\system32\inetsrv\appcmd.exe" list modules
```

Si faltan, instala URL Rewrite y ARR y reinicia IIS.

### 6.2 Habilitar el proxy de ARR

A nivel de **servidor** (no del sitio):

```powershell
$appcmd = "$env:windir\system32\inetsrv\appcmd.exe"

& $appcmd set config -section:system.webServer/proxy /enabled:"True" /commit:apphost
& $appcmd set config -section:system.webServer/proxy /preserveHostHeader:"True" /commit:apphost
& $appcmd set config -section:system.webServer/proxy /reverseRewriteHostInResponseHeaders:"True" /commit:apphost
```

También se puede hacer desde IIS Manager: nodo del servidor → **Application
Request Routing Cache** → **Server Proxy Settings** → marcar **Enable proxy** →
**Apply**.

`preserveHostHeader` hace que el backend reciba `Host: api.tudominio.com` en
lugar de `127.0.0.1:8787`. `reverseRewriteHostInResponseHeaders` reescribe las
cabeceras `Location` de las redirecciones del backend al dominio público.

### 6.3 Crear el sitio

Con IIS Manager:

1. **Application Pools** → **Add Application Pool**: nombre `MonitexProxy`,
   `.NET CLR version` = **No Managed Code**, pipeline **Integrated**.
2. **Sites** → **Add Website**:
   - Site name: `Monitex API`.
   - Application pool: `MonitexProxy`.
   - Physical path: `C:\inetpub\monitex` (créala antes).
   - Binding: `http`, port `80`, host name `api.tudominio.com`.
3. Con el sitio seleccionado, **Bindings** → **Add**:
   - Type `https`, port `443`, host name `api.tudominio.com`.
   - Marca **Require Server Name Indication** (SNI).
   - Certificado: el que emitas en el paso 6.7 (puedes añadirlo después).

Con PowerShell (módulo `WebAdministration`):

```powershell
Import-Module WebAdministration

New-Item -ItemType Directory -Force C:\inetpub\monitex | Out-Null
New-WebAppPool -Name 'MonitexProxy'
Set-ItemProperty IIS:\AppPools\MonitexProxy -Name managedRuntimeVersion -Value ''

New-Website -Name 'Monitex API' `
  -PhysicalPath 'C:\inetpub\monitex' `
  -ApplicationPool 'MonitexProxy' `
  -Port 80 -HostHeader 'api.tudominio.com'

New-WebBinding -Name 'Monitex API' -Protocol https -Port 443 `
  -HostHeader 'api.tudominio.com' -SslFlags 1
```

`SslFlags 1` activa SNI. El binding TLS sin certificado aún no sirve tráfico;
se completa al emitir el certificado.

### 6.4 Copiar `web.config`

Desde la raíz del repositorio, copia `deploy\windows-iis\web.config` a la
**raíz física** del sitio:

```powershell
Copy-Item .\deploy\windows-iis\web.config C:\inetpub\monitex\web.config -Force
```

No pongas la raíz física del sitio en `C:\ProgramData\Monitex` ni en
`C:\Monitex`: IIS solo debe servir el `web.config` y hacer proxy; nunca debe
listar ni servir la BD, `secrets.key` o el ejecutable.

El grupo de IIS necesita leer la carpeta del sitio (`IIS_IUSRS`, SID
`*S-1-5-32-568`). Si usas una ruta distinta de `C:\inetpub`, concédelo:

```powershell
icacls "D:\Sites\Monitex" /grant "*S-1-5-32-568:(OI)(CI)RX"
```

El `web.config` incluido:

- Redirige HTTP a HTTPS.
- Deja pasar `/.well-known/acme-challenge/` por HTTP para la validación
  HTTP-01 de win-acme (esa ruta no se proxea).
- Hace `Rewrite` a `http://127.0.0.1:8787/{R:1}` conservando ruta y query
  string.
- Envía `X-Forwarded-Proto: https` y `X-Forwarded-Host`.
- Limita el cuerpo de la petición a 10 MB (`maxAllowedContentLength`).
- Añade HSTS y `X-Content-Type-Options: nosniff`.
- Deja pasar los errores JSON del backend (`existingResponse="PassThrough"`).

### 6.5 Permitir las server variables (obligatorio)

La regla de rewrite usa `HTTP_X_FORWARDED_PROTO` y `HTTP_X_FORWARDED_HOST`.
URL Rewrite solo permite modificar variables declaradas en
`allowedServerVariables` **a nivel de servidor**. Si no las añades, la regla
falla (habitualmente con 500.50).

Con IIS Manager:

1. Selecciona el **sitio** `Monitex API`.
2. **URL Rewrite** → **View Server Variables** (a la derecha).
3. **Add** → `HTTP_X_FORWARDED_PROTO` → OK.
4. **Add** → `HTTP_X_FORWARDED_HOST` → OK.

Con `appcmd` (en `cmd.exe` como administrador):

```bat
%windir%\system32\inetsrv\appcmd.exe set config ^
  -section:system.webServer/rewrite/allowedServerVariables ^
  /+"[name='HTTP_X_FORWARDED_PROTO']" /commit:apphost

%windir%\system32\inetsrv\appcmd.exe set config ^
  -section:system.webServer/rewrite/allowedServerVariables ^
  /+"[name='HTTP_X_FORWARDED_HOST']" /commit:apphost
```

Verificar:

```cmd
%windir%\system32\inetsrv\appcmd.exe list config ^
  -section:system.webServer/rewrite/allowedServerVariables
```

Si el comando se ejecuta dos veces, la segunda puede avisar de que la entrada
ya existe; ignóralo.

### 6.6 Autenticación anónima y límites

La API de Monitex usa sus propios tokens Bearer. IIS solo debe permitir
**autenticación anónima** en el sitio; no actives Windows Authentication ni
Basic Authentication (añadirían desafíos y no aportan nada aquí).

```cmd
%windir%\system32\inetsrv\appcmd.exe set config "Monitex API" ^
  -section:system.webServer/security/authentication/anonymousAuthentication ^
  /enabled:"True" /commit:apphost

%windir%\system32\inetsrv\appcmd.exe set config "Monitex API" ^
  -section:system.webServer/security/authentication/windowsAuthentication ^
  /enabled:"False" /commit:apphost

%windir%\system32\inetsrv\appcmd.exe set config "Monitex API" ^
  -section:system.webServer/security/authentication/basicAuthentication ^
  /enabled:"False" /commit:apphost
```

El límite de 10 MB está en `web.config` (`maxAllowedContentLength`). Si en el
futuro necesitas subir más, cambia el valor en bytes y revisa también los
límites del backend. Durante la validación del certificado, win-acme puede
crear ficheros temporales bajo `C:\inetpub\monitex`; es normal.

### 6.7 Certificado TLS

#### Opción A: win-acme (Let's Encrypt)

1. Descarga win-acme desde <https://www.win-acme.com/> y descomprímelo, por
   ejemplo, en `C:\Tools\win-acme`.
2. Ejecuta `wacs.exe` **como administrador**.
3. Elige crear un certificado para el sitio IIS `Monitex API`, selecciona el
   binding `api.tudominio.com`, acepta los términos e introduce un email de
   contacto.
4. win-acme instala el certificado en el binding y crea una tarea programada
   de renovación. No borres esa tarea.

Ejemplo no interactivo (ajusta el `siteid`; puede cambiar con el tiempo):

```powershell
# Ver sitios e ids
& "$env:windir\system32\inetsrv\appcmd.exe" list sites

Set-Location C:\Tools\win-acme
.\wacs.exe --target iis --siteid 2 --installation iis `
  --emailaddress admin@tudominio.com --accepttos
```

El modo HTTP-01 necesita que `http://api.tudominio.com/.well-known/acme-challenge/`
llegue al servidor (puerto 80 abierto). Si no puedes abrir el 80, usa DNS-01
(por ejemplo, con el plugin de Cloudflare) o un certificado de origen de
Cloudflare.

#### Opción B: Cloudflare

Dos variantes habituales:

- **Certificado de origen de Cloudflare** (recomendado si usas proxy naranja):
  en el panel de Cloudflare, **SSL/TLS → Origin Server → Create Certificate**,
  instala el `.pfx`/certificado en IIS (binding 443) y pon el modo SSL/TLS en
  **Full (strict)**. El proxy de Cloudflare termina TLS en el borde y habla
  HTTPS con tu origen.
- **Let's Encrypt con DNS-01**: win-acme puede emitir el certificado usando la
  API de Cloudflare sin depender del puerto 80. Es la opción más automatizable
  si no quieres el certificado de origen.

Con Cloudflare, el registro DNS puede seguir siendo naranja. Si activas
"Always Use HTTPS" en Cloudflare, mantén igualmente la redirección de IIS como
defensa en profundidad.

#### Verificar el binding TLS

```powershell
netsh http show sslcert hostnameport=api.tudominio.com:443
Get-WebBinding -Name 'Monitex API' -Protocol https | Format-List
```

Debe aparecer el certificado correcto y el hostname. Si el binding no tiene
certificado, IIS puede aceptar la conexión y fallar el handshake.

### 6.8 HSTS y cabeceras

`web.config` ya añade:

```text
Strict-Transport-Security: max-age=31536000; includeSubDomains
X-Content-Type-Options: nosniff
```

HSTS solo debe activarse cuando el certificado y la renovación funcionan. Si
tienes subdominios que aún no usan HTTPS, quita `includeSubDomains`. No añadas
`preload` hasta controlar todos los subdominios del dominio. Si Cloudflare
también añade HSTS, deja una sola cabecera para evitar duplicados.

### 6.9 Comprobar el proxy

Desde el propio servidor:

```powershell
Invoke-RestMethod http://127.0.0.1:8787/api/v1/health
Invoke-RestMethod https://api.tudominio.com/api/v1/health
```

Desde otra máquina:

```powershell
Invoke-RestMethod https://api.tudominio.com/api/v1/health
curl.exe -sSI https://api.tudominio.com/api/v1/health
```

Respuesta esperada (los valores pueden variar):

```json
{"status":"ok","version":"0.1.x","name":"Monitex"}
```

Y cabeceras:

```text
HTTP/1.1 200 OK
Strict-Transport-Security: max-age=31536000; includeSubDomains
X-Content-Type-Options: nosniff
```

Comprueba la redirección HTTP → HTTPS:

```powershell
curl.exe -sS -o NUL -w "%{http_code} %{redirect_url}\n" `
  http://api.tudominio.com/api/v1/health
```

Debe devolver `301` y una URL `https://...`.

## 7. Firewall

Abre solo 80 y 443:

```powershell
New-NetFirewallRule -DisplayName 'Monitex HTTP 80' `
  -Direction Inbound -Action Allow -Protocol TCP -LocalPort 80
New-NetFirewallRule -DisplayName 'Monitex HTTPS 443' `
  -Direction Inbound -Action Allow -Protocol TCP -LocalPort 443
```

Abre también 80/443 en el firewall del proveedor del VPS. **No** abras 8787 ni
9100: el backend y las métricas escuchan en loopback y no deben recibir
tráfico de Internet.

Verifica que solo escuchan en loopback:

```powershell
Get-NetTCPConnection -State Listen |
  Where-Object LocalPort -in 8787, 9100 |
  Select-Object LocalAddress, LocalPort, OwningProcess
```

Debe mostrar `127.0.0.1` (o `::1`) para 8787/9100. Si muestra `0.0.0.0` o
`::`, revisa el `--bind` y las variables `MONITEX_BIND` /
`MONITEX_METRICS_BIND`, y reinicia el servicio.

Comprueba desde fuera que 8787/9100 no responden:

```powershell
Test-NetConnection api.tudominio.com -Port 8787
Test-NetConnection api.tudominio.com -Port 9100
```

El resultado esperado es `TcpTestSucceeded: False` (o timeout). Si responden,
cierra el firewall y corrige el bind antes de continuar.

## 8. Actualización del servidor

Antes de actualizar, haz un backup y lee las notas de la release. Las
migraciones de SQLite las aplica el binario al arrancar.

```powershell
# 1. Backup (script copiado antes a C:\Monitex; ver apartado 9.2)
& 'C:\Monitex\backup-monitex.ps1' -Keep 14

# 2. Parar el servicio
Stop-Service Monitex
(Get-Service Monitex).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))

# 3. Descargar y descomprimir el nuevo release
$zip = Join-Path $env:TEMP 'monitex-windows-x86_64.zip'
Invoke-WebRequest `
  -Uri 'https://github.com/tipoxd/monitex/releases/latest/download/monitex-windows-x86_64.zip' `
  -OutFile $zip -UseBasicParsing
$pkg = Join-Path $env:TEMP 'monitex-update'
Remove-Item $pkg -Recurse -Force -ErrorAction SilentlyContinue
Expand-Archive -LiteralPath $zip -DestinationPath $pkg -Force

# 4. Conservar el binario anterior y reemplazar
Copy-Item C:\Monitex\monitex-server.exe C:\Monitex\monitex-server.exe.old -Force
Copy-Item (Join-Path $pkg 'monitex-server.exe') C:\Monitex\monitex-server.exe -Force

# 5. Arrancar y comprobar
Start-Service Monitex
Start-Sleep -Seconds 3
Invoke-RestMethod http://127.0.0.1:8787/api/v1/health
```

Rollback si algo falla:

```powershell
Stop-Service Monitex
Copy-Item C:\Monitex\monitex-server.exe.old C:\Monitex\monitex-server.exe -Force
Start-Service Monitex
```

Si la migración de la BD falló, restaura el backup más reciente siguiendo el
apartado 9.4. No reemplaces la BD por una copia en caliente hecha con
`Copy-Item` mientras el servicio estaba corriendo.

## 9. Backups

### 9.1 Qué guardar

| Archivo | Ruta | Contenido |
|---|---|---|
| `monitex.db` | `C:\ProgramData\Monitex\` | Proyectos, monitores, incidentes, canales. |
| `secrets.key` | `C:\ProgramData\Monitex\` | Clave maestra para descifrar canales. |
| `web.config`, scripts | `C:\inetpub\monitex\`, repo | Configuración reproducible. |

Sin `secrets.key`, el backup de la BD no sirve para recuperar los canales
cifrados. Guarda ambos juntos, en un destino cifrado y con copia fuera del VPS.

### 9.2 `backup-monitex.ps1`

Requiere Python 3.8+ con `sqlite3`; **no** necesita el CLI `sqlite3` ni parar el
servicio. Usa la API de backup en caliente de SQLite y comprueba
`PRAGMA integrity_check`.

Desde la raíz del repositorio, copia el script a una ruta estable antes de
programarlo:

```powershell
Copy-Item .\deploy\windows-iis\backup-monitex.ps1 C:\Monitex\ -Force
```

```powershell
# Backup por defecto: C:\ProgramData\Monitex\monitex.db -> D:\Backups\Monitex
.\backup-monitex.ps1

# Parámetros
.\backup-monitex.ps1 `
  -DbPath 'C:\ProgramData\Monitex\monitex.db' `
  -BackupDir 'E:\Backups\Monitex' `
  -Keep 30 `
  -PythonPath 'C:\Python312\python.exe'
```

Qué hace:

- Detecta `python`, `python3` o `py -3` en PATH (o usa `-PythonPath`).
- Si no encuentra Python con `sqlite3`, falla con un mensaje claro.
- Crea `monitex-<fechaUTC>.db` y `monitex-<fechaUTC>.key`.
- Aplica a las copias de la BD y de la clave una ACL solo para administradores
  y SYSTEM.
- Conserva las últimas `-Keep` copias (14 por defecto) y borra el `.db` y `.key`
  antiguos emparejados.
- No imprime el contenido de la clave ni secretos de canales.

El destino debe estar en una unidad **NTFS** (para poder aplicar `icacls`); si
usas un disco exFAT/FAT, la ACL fallará. Protege también la carpeta
`D:\Backups\Monitex` con permisos restringidos y, preferiblemente, cifrado.

### 9.3 Programar el backup

Ejecuta la tarea como **SYSTEM** (o una cuenta administradora con acceso a la
carpeta de datos) para poder leer la BD, la clave y escribir en el destino. Si
Python se instaló solo para tu usuario, SYSTEM no lo verá: instálalo para todos
los usuarios o añade `-PythonPath 'C:\Python312\python.exe'` al argumento de
la tarea.

```powershell
$action = New-ScheduledTaskAction -Execute 'PowerShell.exe' `
  -Argument '-NoProfile -ExecutionPolicy Bypass -File "C:\Monitex\backup-monitex.ps1" -Keep 14'

$trigger = New-ScheduledTaskTrigger -Daily -At '03:15'

$principal = New-ScheduledTaskPrincipal `
  -UserId 'NT AUTHORITY\SYSTEM' -LogonType ServiceAccount -RunLevel Highest

Register-ScheduledTask `
  -TaskName 'Monitex Backup' `
  -Action $action `
  -Trigger $trigger `
  -Principal $principal `
  -Description 'Backup diario de Monitex'
```

Comprobar:

```powershell
Start-ScheduledTask -TaskName 'Monitex Backup'
Get-ScheduledTaskInfo -TaskName 'Monitex Backup' |
  Format-List LastRunTime, LastTaskResult, NextRunTime
Get-ChildItem D:\Backups\Monitex | Sort-Object LastWriteTime -Descending | Select-Object -First 5
```

`LastTaskResult` debe ser `0`. Guarda una copia fuera del servidor (otro disco,
NAS, object storage) y cífrala. Un backup que solo vive en el mismo VPS no
protege de un ransomware ni de la pérdida del servidor.

### 9.4 Restaurar

```powershell
# 1. Parar el servicio
Stop-Service Monitex

# 2. Restaurar la BD y la clave desde el backup elegido
Copy-Item 'D:\Backups\Monitex\monitex-20261206T031500Z.db' `
  'C:\ProgramData\Monitex\monitex.db' -Force
Copy-Item 'D:\Backups\Monitex\monitex-20261206T031500Z.key' `
  'C:\ProgramData\Monitex\secrets.key' -Force

# 3. Reaplicar ACL (el servicio debe poder escribir la BD y leer la clave)
icacls "C:\ProgramData\Monitex" /grant:r "*S-1-5-19:(OI)(CI)M" /T
icacls "C:\ProgramData\Monitex\secrets.key" /inheritance:r /grant:r `
  "*S-1-5-32-544:F" "*S-1-5-18:F" "*S-1-5-19:R"

# 4. Arrancar y validar
Start-Service Monitex
Invoke-RestMethod http://127.0.0.1:8787/api/v1/health

# 5. Enviar un mensaje de prueba por un canal para confirmar que la clave
#    descifra bien (channels test <id>), y revisar monitores/incidentes.
```

Prueba una restauración completa al menos una vez al trimestre en un entorno
de staging.

## 10. Métricas (opcional)

Si instalaste con `-EnableMetrics` (o añadiste las variables a NSSM), Monitex
expone Prometheus en un listener **separado**:

| Ajuste | Valor |
|---|---|
| `MONITEX_METRICS_ENABLED` | `true` |
| `MONITEX_METRICS_BIND` | `127.0.0.1:9100` |
| Endpoints | `/metrics`, `/healthz`, `/readyz` |

```powershell
Invoke-WebRequest http://127.0.0.1:9100/healthz
Invoke-WebRequest http://127.0.0.1:9100/metrics
```

Buenas prácticas:

- **No** abras 9100 en el firewall. Scrapea desde el propio host, desde un
  agente local o por un túnel SSH/VPN.
- Si por algún motivo necesitas un bind no loopback, Monitex exige
  `MONITEX_METRICS_TOKEN` o `MONITEX_METRICS_TOKEN_FILE` (≥16 caracteres) y
  protege `/metrics` con Bearer. No lo hagas salvo que sepas lo que haces.
- Las métricas no incluyen nombres de monitores, URLs, emails ni tokens, pero
  revelan volumen de monitores, incidentes y tamaño de la BD.
- Para cambiar la configuración del servicio, vuelve a definir **todo** el
  bloque `AppEnvironmentExtra` con NSSM y reinicia. Recuerda que cada llamada
  reemplaza el bloque anterior.

Ejemplo de scrape local de Prometheus:

```yaml
scrape_configs:
  - job_name: monitex
    metrics_path: /metrics
    static_configs:
      - targets: ["127.0.0.1:9100"]
```

## 11. Seguridad

Checklist mínima:

- [ ] `monitex-server.exe` escucha solo en `127.0.0.1:8787`.
- [ ] 8787 y 9100 **no** están abiertos en Windows Firewall ni en el firewall
      del proveedor.
- [ ] IIS solo publica 80/443 y las reglas de rewrite apuntan únicamente a
      `http://127.0.0.1:8787`.
- [ ] El sitio IIS sirve únicamente `C:\inetpub\monitex`; nunca
      `C:\ProgramData` ni `C:\Monitex`.
- [ ] TLS obligatorio y certificado con renovación automática probada.
- [ ] HSTS activo cuando el certificado ya funciona.
- [ ] Autenticación anónima en IIS; los tokens los valida Monitex.
- [ ] `C:\ProgramData\Monitex` con ACL restringida y `secrets.key` protegida.
- [ ] Backups cifrados, fuera del VPS y con restauración probada.
- [ ] Contraseña del admin creada por `MONITEX_PASSWORD`, nunca en argumentos,
      scripts ni repositorio.
- [ ] RDP/WinRM limitados por firewall/VPN; Windows Update al día.
- [ ] ARR no actúa como proxy abierto: no añadas reglas catch-all a hosts
      arbitrarios ni uses el servidor para proxear otros sitios.
- [ ] Logs revisados y protegidos (pueden contener rutas y errores internos).

Advertencia importante: **no expongas el backend directamente a Internet**.
Si publicas 8787, pierdes TLS, HSTS, límites de IIS y la posibilidad de
filtrar/registrar en el proxy. La API está pensada para ir detrás de un reverse
proxy. Tampoco uses IIS como "túnel" genérico hacia otros puertos internos.

## 12. Diagnóstico de problemas

| Síntoma | Causa probable | Solución |
|---|---|---|
| `500.19` al abrir el sitio | Falta ARR/URL Rewrite, XML inválido, sección bloqueada o variables no permitidas. | Instala módulos, revisa `web.config`, añade `allowedServerVariables` a nivel de servidor. |
| `500.50` | La regla intenta escribir una server variable no permitida. | Añade `HTTP_X_FORWARDED_PROTO` y `HTTP_X_FORWARDED_HOST` en URL Rewrite → View Server Variables. |
| `502.3` / `502.4` | El backend no escucha, está caído o la URL del proxy es incorrecta. | `Get-Service Monitex`, `Invoke-RestMethod http://127.0.0.1:8787/api/v1/health`, revisa logs y `AppParameters`. |
| `404` en todas las rutas | URL Rewrite no aplica la regla o ARR no está habilitado. | Habilita proxy ARR, comprueba que `web.config` está en la raíz del sitio y que el binding coincide. |
| `403.14` | No hay documento por defecto y la regla de rewrite no se ejecuta. | Instala URL Rewrite, revisa que el sitio usa el `web.config` correcto. |
| `504` | Backend colgado o ARR sin timeout suficiente. | Revisa salud, SQLite bloqueada, logs; no aumentes timeouts sin diagnosticar. |
| `401` en `/api/v1/monitors` | Falta token Bearer; es el comportamiento esperado. | Usa login `POST /api/v1/auth/login`; `/api/v1/health` es público. |
| El servicio no arranca | ACL, puerto ocupado, ruta o variables de entorno inválidas. | Prueba el binario a mano, revisa `C:\ProgramData\Monitex\logs` y `nssm get Monitex AppEnvironmentExtra`. |
| `failed to open database` | LocalService no puede escribir en `C:\ProgramData\Monitex`. | Reaplica `icacls`; comprueba que la carpeta y la BD tienen Modify para `*S-1-5-19`. |
| Error con `secrets.key` | ACL o archivo corrupto. | Revisa `icacls`; restaura la clave desde el backup, no la regeneres si ya hay canales. |
| Certificado inválido o caducado | Renovación de win-acme rota, puerto 80 cerrado o Cloudflare en modo Flexible. | Revisa la tarea de win-acme, puerto 80 y modo SSL/TLS de Cloudflare (Full strict). |
| 8787/9100 accesibles desde fuera | Bind incorrecto o regla de firewall. | Corrige `--bind`/variables, elimina reglas y reinicia; verifica con `Get-NetTCPConnection`. |

Logs útiles:

```text
C:\ProgramData\Monitex\logs\monitex.log
C:\ProgramData\Monitex\logs\monitex-error.log
C:\inetpub\logs\LogFiles\W3SVC<id>\
Visor de eventos de Windows (servicio Monitex)
```

## 13. Referencias

- Releases de Monitex: <https://github.com/tipoxd/monitex/releases>
- Guía de despliegue (Linux/systemd): [`docs/guides/deployment.md`](../../docs/guides/deployment.md)
- Backup y restauración: [`docs/runbooks/backup-restore.md`](../../docs/runbooks/backup-restore.md)
- Métricas: [`docs/guides/metricas.md`](../../docs/guides/metricas.md)
- Seguridad: [`docs/architecture/security.md`](../../docs/architecture/security.md)
- NSSM: <https://nssm.cc/usage>
- ARR: <https://www.iis.net/downloads/microsoft/application-request-routing>
- URL Rewrite: <https://learn.microsoft.com/iis/extensions/url-rewrite-module/using-the-url-rewrite-module>
- win-acme: <https://www.win-acme.com/>
- Cloudflare Origin CA: <https://developers.cloudflare.com/ssl/origin-configuration/origin-ca/>
