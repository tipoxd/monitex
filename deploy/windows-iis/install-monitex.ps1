#Requires -Version 5.1
#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Instala Monitex Server como servicio de Windows (NSSM) escuchando solo en
    127.0.0.1:8787. No configura IIS: al terminar imprime los pasos siguientes.

.DESCRIPTION
    Flujo del script:
      1. Crea -InstallDir y -DataDir.
      2. Descarga el ZIP oficial monitex-windows-x86_64.zip (release latest)
         y localiza monitex-server.exe.
      3. Detiene el servicio si ya existe, aplica ACL con icacls y reemplaza
         monitex-server.exe.
      4. Inicializa SQLite con `db init` y, si se indica, crea el usuario admin
         usando la variable de entorno MONITEX_PASSWORD (nunca un argumento).
      5. Registra/actualiza el servicio con NSSM:
           AppParameters: --db <db> --bind 127.0.0.1:8787 run
           ObjectName:    NT AUTHORITY\LocalService
           AppEnvironmentExtra: MONITEX_LOG=info y, opcionalmente, métricas.
      6. Inicia el servicio, espera /api/v1/health y restringe la ACL de
         secrets.key.
      7. Imprime los pasos para IIS (sitio, ARR, URL Rewrite, certificado,
         firewall). NO toca IIS.

.PARAMETER InstallDir
    Carpeta del binario. Por defecto C:\Monitex.

.PARAMETER DataDir
    Carpeta de datos (SQLite, secrets.key, logs). Por defecto
    C:\ProgramData\Monitex.

.PARAMETER AdminEmail
    Email del usuario admin inicial. Si se omite (o la contraseña queda
    vacía), no se crea ningún usuario.

.PARAMETER AdminPassword
    System.Security.SecureString con la contraseña del admin. También se
    acepta un string, pero se avisa: queda en el historial de PowerShell.
    Si -AdminEmail se indica sin -AdminPassword, se pide por consola de forma
    segura.

.PARAMETER NssmPath
    Ruta a nssm.exe. Si se omite, se busca `nssm` en PATH. El script NO
    descarga NSSM: descárgalo de https://nssm.cc/download si no está.

.PARAMETER DownloadUrl
    URL del ZIP del servidor. Por defecto, el release latest de GitHub.

.PARAMETER EnableMetrics
    Activa el listener Prometheus en 127.0.0.1:9100 (loopback). Desactivado
    por defecto para no abrir otro puerto. No lo publiques en el firewall.

.EXAMPLE
    $adminPwd = Read-Host -AsSecureString 'Contraseña para admin@tudominio.com'
    .\install-monitex.ps1 -AdminEmail 'admin@tudominio.com' -AdminPassword $adminPwd -EnableMetrics

.EXAMPLE
    .\install-monitex.ps1 -InstallDir 'D:\Apps\Monitex' -DataDir 'D:\Data\Monitex' -NssmPath 'C:\Tools\nssm\win64\nssm.exe'

.NOTES
    Ejecutar en PowerShell 5.1+ como Administrador. Requiere Windows de 64
    bits, VC++ Redistributable 2015-2022 x64, NSSM 2.24 y conexión a Internet.
    Este script no configura IIS ni el certificado TLS: ver README.md.
#>
[System.Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSAvoidUsingConvertToSecureStringWithPlainText', '',
    Justification = 'La opción string se acepta solo con aviso; la ruta recomendada es SecureString.')]
[System.Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSAvoidUsingPlainTextForPassword', '',
    Justification = 'El parámetro acepta SecureString y string con aviso, documentado en la ayuda.')]
[System.Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSUseShouldProcessForStateChangingFunctions', '',
    Justification = 'Helpers internos de un instalador/backup; el script no expone -WhatIf.')]
[System.Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSAvoidUsingWriteHost', '',
    Justification = 'Script de instalación interactivo; la salida va a la consola.')]
[CmdletBinding()]
param(
    [string]$InstallDir = 'C:\Monitex',
    [string]$DataDir = 'C:\ProgramData\Monitex',
    [string]$AdminEmail = '',
    [object]$AdminPassword,
    [string]$NssmPath = '',
    [string]$DownloadUrl = 'https://github.com/tipoxd/monitex/releases/latest/download/monitex-windows-x86_64.zip',
    [switch]$EnableMetrics
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'  # descarga más rápida y silenciosa

# ---------------------------------------------------------------------------
# Constantes
# ---------------------------------------------------------------------------
$ServiceName = 'Monitex'
$ServiceAccount = 'NT AUTHORITY\LocalService'
$BackendBind = '127.0.0.1:8787'
$MetricsBind = '127.0.0.1:9100'

# SIDs en vez de nombres: no dependen del idioma de Windows.
#   S-1-5-32-544 = Administrators
#   S-1-5-18      = SYSTEM
#   S-1-5-19      = NT AUTHORITY\LocalService
$AdministratorsSid = '*S-1-5-32-544'
$SystemSid = '*S-1-5-18'
$LocalServiceSid = '*S-1-5-19'

# ---------------------------------------------------------------------------
# Funciones auxiliares
# ---------------------------------------------------------------------------
function Write-Step {
    param([Parameter(Mandatory)][string]$Message)
    Write-Host ''
    Write-Host "==> $Message" -ForegroundColor Cyan
}

function Invoke-Native {
    param(
        [Parameter(Mandatory)][string]$FilePath,
        [Parameter(Mandatory)][string[]]$ArgumentList,
        [Parameter(Mandatory)][string]$Action
    )
    & $FilePath @ArgumentList
    if ($LASTEXITCODE -ne 0) {
        throw "$Action falló con código $LASTEXITCODE. Comando: $FilePath $($ArgumentList -join ' ')"
    }
}

function Set-MonitexInstallAcl {
    param([Parameter(Mandatory)][string]$Path)

    # El servicio solo necesita leer/ejecutar el binario. Los administradores
    # pueden actualizarlo. Se quita la herencia para no depender de C:\.
    Invoke-Native -FilePath 'icacls.exe' -ArgumentList @(
        $Path,
        '/inheritance:r',
        '/grant:r',
        "${AdministratorsSid}:(OI)(CI)F",
        "${SystemSid}:(OI)(CI)F",
        "${LocalServiceSid}:(OI)(CI)RX",
        '/T'
    ) -Action "Aplicar permisos a $Path"
}

function Set-MonitexDataAcl {
    param([Parameter(Mandatory)][string]$Path)

    # SQLite necesita crear/escribir monitex.db, monitex.db-wal, monitex.db-shm
    # y secrets.key en esta carpeta. Modify en la carpeta y sus hijos alcanza.
    Invoke-Native -FilePath 'icacls.exe' -ArgumentList @(
        $Path,
        '/inheritance:r',
        '/grant:r',
        "${AdministratorsSid}:(OI)(CI)F",
        "${SystemSid}:(OI)(CI)F",
        "${LocalServiceSid}:(OI)(CI)M",
        '/T'
    ) -Action "Aplicar permisos a $Path"
}

function Set-MonitexSecretKeyAcl {
    param([Parameter(Mandatory)][string]$Path)

    # secrets.key solo lo lee el servicio; los administradores lo necesitan
    # para backups y restauración. No se imprime su contenido.
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return
    }
    Invoke-Native -FilePath 'icacls.exe' -ArgumentList @(
        $Path,
        '/inheritance:r',
        '/grant:r',
        "${AdministratorsSid}:F",
        "${SystemSid}:F",
        "${LocalServiceSid}:R"
    ) -Action "Restringir permisos de $Path"
}

function Get-PlainTextFromSecureString {
    param([Parameter(Mandatory)][System.Security.SecureString]$SecureString)

    $bstr = [System.Runtime.InteropServices.Marshal]::SecureStringToBSTR($SecureString)
    try {
        return [System.Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)
    }
    finally {
        [System.Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr)
    }
}

function Resolve-NssmPath {
    param([string]$ConfiguredPath)

    if (-not [string]::IsNullOrWhiteSpace($ConfiguredPath)) {
        $resolved = Resolve-Path -LiteralPath $ConfiguredPath -ErrorAction SilentlyContinue
        if (-not $resolved) {
            throw "No existe -NssmPath: $ConfiguredPath"
        }
        return $resolved.Path
    }

    $command = Get-Command -Name 'nssm' -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if (-not $command) {
        throw ('No se encontró nssm en PATH. ' +
            'Descarga NSSM 2.24 (win64) desde https://nssm.cc/download, ' +
            'descomprímelo por ejemplo en C:\Tools\nssm\win64\nssm.exe y pasa ' +
            '-NssmPath "C:\Tools\nssm\win64\nssm.exe", o añade esa carpeta al PATH. ' +
            'Este script NO descarga NSSM automáticamente.')
    }
    return $command.Source
}

function Assert-SafeDirectory {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][string]$ParameterName
    )

    # Evitar que un error de tecleo aplique icacls /T a C:\ o C:\ProgramData.
    if ([string]::IsNullOrWhiteSpace($Path)) {
        throw "$ParameterName no puede estar vacío."
    }
    if (-not [System.IO.Path]::IsPathRooted($Path)) {
        throw "$ParameterName debe ser una ruta absoluta: $Path"
    }
    $full = [System.IO.Path]::GetFullPath($Path).TrimEnd([char[]]@('\', '/'))
    $root = [System.IO.Path]::GetPathRoot($Path).TrimEnd([char[]]@('\', '/'))
    if ($full -ieq $root) {
        throw "$ParameterName no puede ser la raíz de una unidad: $Path"
    }
    foreach ($reserved in @($env:SystemRoot, $env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramData)) {
        if (-not [string]::IsNullOrWhiteSpace($reserved)) {
            $reservedFull = [System.IO.Path]::GetFullPath($reserved).TrimEnd([char[]]@('\', '/'))
            if ($full -ieq $reservedFull) {
                throw "$ParameterName no puede ser $reserved; usa una subcarpeta dedicada."
            }
        }
    }
}

function Assert-PortFree {
    param([Parameter(Mandatory)][int]$Port)

    $listeners = @(Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue)
    if ($listeners.Count -gt 0) {
        $owners = ($listeners | Select-Object -ExpandProperty OwningProcess -Unique) -join ', '
        throw ("El puerto TCP $Port ya está en uso (PID: $owners). " +
            'Libera el puerto o ajusta la configuración antes de continuar.')
    }
}

function Show-ServiceLogTail {
    param([string[]]$Paths)

    foreach ($path in $Paths) {
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            Write-Host "--- $path (últimas 30 líneas) ---" -ForegroundColor DarkYellow
            Get-Content -LiteralPath $path -Tail 30 | ForEach-Object { Write-Host $_ }
        }
    }
}

function Wait-MonitexHealth {
    param(
        [Parameter(Mandatory)][string]$Url,
        [int]$TimeoutSeconds = 30
    )

    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        try {
            $response = Invoke-RestMethod -Uri $Url -TimeoutSec 3
            if ($response.status -eq 'ok') {
                return $response
            }
        }
        catch {
            # El servicio puede tardar en arrancar; reintentar hasta el timeout.
            Write-Verbose "Health aún no responde: $($_.Exception.Message)"
        }
        Start-Sleep -Seconds 1
    }
    throw "El backend no respondió en $Url dentro de $TimeoutSeconds segundos."
}

function New-MonitexAdmin {
    param(
        [Parameter(Mandatory)][string]$Exe,
        [Parameter(Mandatory)][string]$Database,
        [Parameter(Mandatory)][string]$Email,
        [Parameter(Mandatory)][System.Security.SecureString]$Password
    )

    # No crear duplicados si el script se vuelve a ejecutar.
    $usersOutput = & $Exe --db $Database users list 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) {
        throw "No se pudieron listar los usuarios de $Database (código $LASTEXITCODE)."
    }
    $emailPattern = '(?m)(^|\s)' + [regex]::Escape($Email) + '(\s|$)'
    if ($usersOutput -match $emailPattern) {
        Write-Host "El usuario $Email ya existe; no se modifica su contraseña." -ForegroundColor Yellow
        return
    }

    if ($Password.Length -lt 8) {
        throw 'La contraseña del admin debe tener al menos 8 caracteres.'
    }

    $plainPassword = Get-PlainTextFromSecureString -SecureString $Password
    try {
        # Monitex lee la contraseña de MONITEX_PASSWORD. No se pasa por argv
        # para que no quede en el historial de PowerShell ni en la línea de
        # comandos visible en el Administrador de tareas.
        $env:MONITEX_PASSWORD = $plainPassword
        & $Exe --db $Database users add --email $Email
        if ($LASTEXITCODE -ne 0) {
            throw "No se pudo crear el usuario admin (código $LASTEXITCODE)."
        }
    }
    finally {
        Remove-Item -Path 'Env:\MONITEX_PASSWORD' -ErrorAction SilentlyContinue
        $plainPassword = $null
    }
}

# ---------------------------------------------------------------------------
# 0. Comprobaciones previas
# ---------------------------------------------------------------------------
if (-not [Environment]::Is64BitOperatingSystem) {
    throw 'Monitex Server requiere un Windows de 64 bits (x86_64).'
}

Write-Host 'Monitex Server - instalación en Windows con NSSM' -ForegroundColor Green
Write-Host "  Servicio: $ServiceName"
Write-Host "  Backend:  http://$BackendBind (solo loopback)"
Write-Host "  Datos:    $DataDir"

# Normalizar -AdminPassword: SecureString (recomendado) o string (con aviso).
$secureAdminPassword = $null
$passwordWasProvided = $PSBoundParameters.ContainsKey('AdminPassword')
if ($null -ne $AdminPassword) {
    if ($AdminPassword -is [System.Security.SecureString]) {
        if ($AdminPassword.Length -eq 0) {
            Write-Warning '-AdminPassword es un SecureString vacío; no se creará usuario admin.'
        }
        else {
            $secureAdminPassword = $AdminPassword
        }
    }
    elseif ($AdminPassword -is [string]) {
        $plainCandidate = [string]$AdminPassword
        if ([string]::IsNullOrWhiteSpace($plainCandidate)) {
            Write-Warning '-AdminPassword está vacío; no se creará usuario admin.'
        }
        else {
            if ($plainCandidate -eq 'System.Security.SecureString') {
                throw ('-AdminPassword llegó como el texto "System.Security.SecureString": ' +
                    'el SecureString se convirtió a string al pasar entre procesos. ' +
                    'Ejecuta el script desde PowerShell interactivo y pasa la variable ' +
                    'SecureString, no lo hagas con -File desde cmd.exe.')
            }
            Write-Warning ('Has pasado -AdminPassword como texto plano: ' +
                'queda en el historial de PowerShell. Para evitarlo usa ' +
                'Read-Host -AsSecureString y pasa la variable resultante.')
            $secureAdminPassword = ConvertTo-SecureString -String $plainCandidate -AsPlainText -Force
        }
        $plainCandidate = $null
    }
    else {
        throw '-AdminPassword debe ser System.Security.SecureString (recomendado) o string.'
    }
}

if (-not [string]::IsNullOrWhiteSpace($AdminEmail)) {
    if ($AdminEmail -notmatch '^[^@\s]+@[^@\s]+\.[^@\s]+$') {
        throw "El email de admin no parece válido: $AdminEmail"
    }
    if (-not $secureAdminPassword) {
        # Si se pasó una contraseña vacía explícitamente, no se crea usuario.
        if ($passwordWasProvided) {
            Write-Warning 'No se creará usuario admin: la contraseña está vacía.'
        }
        else {
            try {
                $secureAdminPassword = Read-Host -AsSecureString "Contraseña para $AdminEmail (mínimo 8 caracteres)"
            }
            catch {
                throw ('No se pudo pedir la contraseña por consola. ' +
                    'Pasa -AdminPassword con un SecureString o crea el usuario después con el CLI.')
            }
        }
    }
    if ($secureAdminPassword -and $secureAdminPassword.Length -lt 8) {
        throw 'La contraseña del admin debe tener al menos 8 caracteres.'
    }
}
elseif ($null -ne $AdminPassword) {
    Write-Warning 'Se indicó -AdminPassword pero no -AdminEmail; no se creará usuario admin.'
}

$nssm = Resolve-NssmPath -ConfiguredPath $NssmPath
Write-Host "  NSSM:     $nssm"

# ---------------------------------------------------------------------------
# 1. Carpetas y permisos
# ---------------------------------------------------------------------------
Assert-SafeDirectory -Path $InstallDir -ParameterName '-InstallDir'
Assert-SafeDirectory -Path $DataDir -ParameterName '-DataDir'
if ([System.IO.Path]::GetFullPath($InstallDir).TrimEnd([char[]]@('\', '/')) -ieq
    [System.IO.Path]::GetFullPath($DataDir).TrimEnd([char[]]@('\', '/'))) {
    throw '-InstallDir y -DataDir deben ser carpetas distintas.'
}

Write-Step 'Creando carpetas'

$logsDir = Join-Path $DataDir 'logs'
$dbPath = Join-Path $DataDir 'monitex.db'
$secretKeyPath = Join-Path $DataDir 'secrets.key'
$targetExe = Join-Path $InstallDir 'monitex-server.exe'
$stdoutLog = Join-Path $logsDir 'monitex.log'
$stderrLog = Join-Path $logsDir 'monitex-error.log'

foreach ($directory in @($InstallDir, $DataDir, $logsDir)) {
    if (-not (Test-Path -LiteralPath $directory -PathType Container)) {
        New-Item -ItemType Directory -Path $directory -Force | Out-Null
        Write-Host "  creada $directory"
    }
}

# Las ACL se aplican después de parar el servicio (si existe), para no
# intentar cambiar permisos de archivos SQLite abiertos. Ver paso 2.

# ---------------------------------------------------------------------------
# 2. Descargar y extraer el binario
# ---------------------------------------------------------------------------
$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('monitex-install-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tempRoot -Force | Out-Null

try {
    Write-Step 'Descargando el servidor desde GitHub Releases'
    $zipPath = Join-Path $tempRoot 'monitex-windows-x86_64.zip'
    try {
        # Forzar TLS 1.2 en Windows Server/PowerShell 5.1 antiguos.
        $currentProtocol = [Net.ServicePointManager]::SecurityProtocol
        [Net.ServicePointManager]::SecurityProtocol = $currentProtocol -bor [Net.SecurityProtocolType]::Tls12
    }
    catch {
        # En .NET moderno no hace falta; si falla el casteo, se ignora.
        Write-Verbose "No se pudo forzar TLS 1.2: $($_.Exception.Message)"
    }

    try {
        Invoke-WebRequest -Uri $DownloadUrl -OutFile $zipPath -UseBasicParsing
    }
    catch {
        throw ("No se pudo descargar $DownloadUrl. Comprueba Internet, proxy o " +
            "la URL del release. Detalle: $($_.Exception.Message)")
    }

    # Verificación de integridad contra SHA256SUMS del release. Si el asset
    # sumas no está disponible, se avisa y se continúa (igual que el instalador
    # Linux); si está y no coincide, se aborta.
    $sumsUrl = $DownloadUrl -replace '/[^/]+$', '/SHA256SUMS'
    $sumsPath = Join-Path $tempRoot 'SHA256SUMS'
    try {
        Invoke-WebRequest -Uri $sumsUrl -OutFile $sumsPath -UseBasicParsing
        $expected = (Get-Content -LiteralPath $sumsPath |
            Where-Object { $_ -match '\s+monitex-windows-x86_64\.zip$' } |
            Select-Object -First 1)
        if (-not $expected) {
            Write-Warning "SHA256SUMS no incluye monitex-windows-x86_64.zip; continúo sin verificar"
        }
        else {
            $expectedHash = ($expected -split '\s+')[0].ToLowerInvariant()
            $actualHash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($expectedHash -ne $actualHash) {
                throw ("SHA-256 del ZIP no coincide. Esperado $expectedHash, obtenido $actualHash. " +
                    "No se instala nada.")
            }
            Write-Host '  SHA-256 verificado contra SHA256SUMS'
        }
    }
    catch {
        if ($_.Exception.Message -like 'SHA-256 del ZIP no coincide*') { throw }
        Write-Warning "No se pudo verificar SHA256SUMS ($($_.Exception.Message)); continúo sin checksum"
    }

    $zipSize = (Get-Item -LiteralPath $zipPath).Length
    if ($zipSize -le 0) {
        throw "El ZIP descargado está vacío: $zipPath"
    }
    Write-Host ("  ZIP descargado: {0:N1} MB" -f ($zipSize / 1MB))

    $extractDir = Join-Path $tempRoot 'pkg'
    Expand-Archive -LiteralPath $zipPath -DestinationPath $extractDir -Force
    $serverFile = Get-ChildItem -LiteralPath $extractDir -Recurse -File -Filter 'monitex-server.exe' |
        Select-Object -First 1
    if (-not $serverFile) {
        throw ('El ZIP no contiene monitex-server.exe. ¿La URL es la del release ' +
            'monitex-windows-x86_64.zip?')
    }
    Write-Host "  encontrado $($serverFile.FullName)"

    # Detener el servicio antes de reemplazar el ejecutable.
    Write-Step 'Deteniendo el servicio si ya existe'
    $serviceExists = $false
    $existingService = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
    if ($existingService) {
        $serviceExists = $true
        if ($existingService.Status -ne 'Stopped') {
            Stop-Service -Name $ServiceName -Force
            $existingService.WaitForStatus(
                [System.ServiceProcess.ServiceControllerStatus]::Stopped,
                [TimeSpan]::FromSeconds(30)
            )
            Write-Host '  servicio detenido'
        }
        else {
            Write-Host '  el servicio ya estaba detenido'
        }
    }
    else {
        Write-Host '  no había servicio instalado'
    }

    Assert-PortFree -Port 8787
    if ($EnableMetrics) {
        Assert-PortFree -Port 9100
    }

    # Con el servicio detenido no hay archivos en uso: /T puede recorrer la BD
    # y los logs sin errores de compartición.
    Write-Step 'Aplicando permisos NTFS'
    Set-MonitexInstallAcl -Path $InstallDir
    Set-MonitexDataAcl -Path $DataDir

    Write-Step "Copiando monitex-server.exe a $InstallDir"
    if (Test-Path -LiteralPath $targetExe -PathType Leaf) {
        # Copia de seguridad simple para poder volver atrás si la actualización
        # falla. El backup completo de la BD lo hace backup-monitex.ps1.
        Copy-Item -LiteralPath $targetExe -Destination ($targetExe + '.old') -Force
    }
    Copy-Item -LiteralPath $serverFile.FullName -Destination $targetExe -Force
    Write-Host "  instalado $targetExe"
}
finally {
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}

# ---------------------------------------------------------------------------
# 3. Base de datos y usuario admin
# ---------------------------------------------------------------------------
Write-Step 'Inicializando la base de datos SQLite'
Invoke-Native -FilePath $targetExe -ArgumentList @('--db', $dbPath, 'db', 'init') -Action 'db init'
Write-Host "  base de datos lista: $dbPath"

if (-not [string]::IsNullOrWhiteSpace($AdminEmail) -and $secureAdminPassword) {
    Write-Step "Creando usuario admin $AdminEmail"
    New-MonitexAdmin -Exe $targetExe -Database $dbPath -Email $AdminEmail -Password $secureAdminPassword
}
else {
    Write-Host ''
    Write-Host 'No se creó usuario admin (sin -AdminEmail o sin contraseña).' -ForegroundColor Yellow
    Write-Host 'Puedes crearlo después así, sin dejar la contraseña en el historial:'
    Write-Host '  $sec = Read-Host -AsSecureString "Contraseña (mínimo 8 caracteres)"'
    Write-Host '  $bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($sec)'
    Write-Host '  $env:MONITEX_PASSWORD = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)'
    Write-Host '  [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr)'
    Write-Host "  & `"$targetExe`" --db `"$dbPath`" users add --email admin@tudominio.com"
    Write-Host '  Remove-Item Env:\MONITEX_PASSWORD'
    Write-Host '  $sec = $null'
}

# ---------------------------------------------------------------------------
# 4. Servicio NSSM
# ---------------------------------------------------------------------------
Write-Step "Registrando el servicio $ServiceName con NSSM"

if (-not $serviceExists) {
    Invoke-Native -FilePath $nssm -ArgumentList @('install', $ServiceName, $targetExe) -Action "nssm install $ServiceName"
}
else {
    Write-Host '  el servicio ya existe; se actualizan sus parámetros'
}

Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'Application', $targetExe) -Action 'nssm set Application'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppDirectory', $InstallDir) -Action 'nssm set AppDirectory'
Invoke-Native -FilePath $nssm -ArgumentList @(
    'set', $ServiceName, 'AppParameters', "--db `"$dbPath`" --bind $BackendBind run"
) -Action 'nssm set AppParameters'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'DisplayName', 'Monitex Server') -Action 'nssm set DisplayName'
Invoke-Native -FilePath $nssm -ArgumentList @(
    'set', $ServiceName, 'Description', 'Monitex uptime monitor (API en 127.0.0.1:8787, reverse proxy IIS)'
) -Action 'nssm set Description'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'Start', 'SERVICE_AUTO_START') -Action 'nssm set Start'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'ObjectName', $ServiceAccount) -Action 'nssm set ObjectName'

# NSSM sustituye todo el bloque de variables en cada llamada: hay que pasar
# todas juntas, no una por una.
$serviceEnvironment = @(
    "MONITEX_DB=$dbPath",
    "MONITEX_BIND=$BackendBind",
    'MONITEX_LOG=info'
)
if ($EnableMetrics) {
    $serviceEnvironment += 'MONITEX_METRICS_ENABLED=true'
    $serviceEnvironment += "MONITEX_METRICS_BIND=$MetricsBind"
}
$environmentArgs = @('set', $ServiceName, 'AppEnvironmentExtra') + $serviceEnvironment
Invoke-Native -FilePath $nssm -ArgumentList $environmentArgs -Action 'nssm set AppEnvironmentExtra'

# Logs del proceso (stdout/stderr) con rotación. No contienen secretos: la
# aplicación no imprime tokens ni contraseñas.
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppStdout', $stdoutLog) -Action 'nssm set AppStdout'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppStderr', $stderrLog) -Action 'nssm set AppStderr'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppRotateFiles', '1') -Action 'nssm set AppRotateFiles'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppRotateOnline', '1') -Action 'nssm set AppRotateOnline'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppRotateBytes', '1048576') -Action 'nssm set AppRotateBytes'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppStopMethodConsole', '15000') -Action 'nssm set AppStopMethodConsole'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppExit', 'Default', 'Restart') -Action 'nssm set AppExit'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppRestartDelay', '5000') -Action 'nssm set AppRestartDelay'
Invoke-Native -FilePath $nssm -ArgumentList @('set', $ServiceName, 'AppThrottle', '1500') -Action 'nssm set AppThrottle'

Write-Step "Iniciando el servicio $ServiceName"
try {
    Start-Service -Name $ServiceName
}
catch {
    Show-ServiceLogTail -Paths @($stdoutLog, $stderrLog)
    throw "No se pudo iniciar el servicio ${ServiceName}: $($_.Exception.Message)"
}

Write-Step 'Comprobando /api/v1/health en loopback'
try {
    $health = Wait-MonitexHealth -Url "http://$BackendBind/api/v1/health" -TimeoutSeconds 30
}
catch {
    Show-ServiceLogTail -Paths @($stdoutLog, $stderrLog)
    throw ('El servicio está instalado pero no responde en ' +
        "http://$BackendBind/api/v1/health. Revisa los logs anteriores, " +
        'el puerto 8787 y la configuración de NSSM.')
}
Write-Host ("  OK: {0} v{1} ({2})" -f $health.name, $health.version, $health.status) -ForegroundColor Green

# secrets.key se genera en el primer arranque. Restringir su ACL ahora que
# existe (la carpeta ya era privada, esto es defensa en profundidad).
if (Test-Path -LiteralPath $secretKeyPath -PathType Leaf) {
    try {
        Set-MonitexSecretKeyAcl -Path $secretKeyPath
        Write-Host "  ACL restringida en $secretKeyPath"
    }
    catch {
        Write-Warning ("No se pudo restringir la ACL de ${secretKeyPath}: " +
            "$($_.Exception.Message). La carpeta ya es privada, pero revisa " +
            'los permisos manualmente antes de guardar la clave en un backup.')
    }
}
else {
    Write-Warning ("No existe todavía $secretKeyPath. Se creará al usar canales " +
        'de notificación; no lo copies al repositorio y guárdalo en el backup.')
}

# ---------------------------------------------------------------------------
# 5. Resumen y siguientes pasos (IIS no se toca desde aquí)
# ---------------------------------------------------------------------------
Write-Step 'Servicio instalado y comprobado'
Write-Host "  Servicio:  $ServiceName (cuenta $ServiceAccount)"
Write-Host "  Binario:   $targetExe"
Write-Host "  Datos:     $DataDir"
Write-Host "  Backend:   http://$BackendBind (NO exponerlo a Internet)"
Write-Host "  Logs:      $logsDir"
if ($EnableMetrics) {
    Write-Host "  Métricas:  http://$MetricsBind/metrics (solo loopback, NO abrir en firewall)"
}

Write-Host ''
Write-Host 'Siguientes pasos (IIS, ver README.md):' -ForegroundColor Cyan
$nextSteps = @(
    '  1. Instala IIS, Application Request Routing (ARR) 3.0 y URL Rewrite 2.1.',
    '  2. Habilita el proxy de ARR a nivel de servidor y preserveHostHeader.',
    '  3. Crea el sitio api.tudominio.com con bindings 80 y 443 (TLS).',
    '  4. Copia deploy\windows-iis\web.config a la raíz física del sitio.',
    '  5. Permite HTTP_X_FORWARDED_PROTO y HTTP_X_FORWARDED_HOST en',
    '     URL Rewrite -> View Server Variables (a nivel de servidor).',
    '  6. Emite e instala el certificado con win-acme (o Cloudflare).',
    '  7. Abre solo 80/443 en Windows Firewall y en el firewall del VPS.',
    '  8. Verifica https://api.tudominio.com/api/v1/health.'
)
$nextSteps | ForEach-Object { Write-Host $_ }

Write-Host ''
Write-Host 'NO abras 8787 ni 9100 en el firewall: deben quedar solo en 127.0.0.1.' -ForegroundColor Yellow
Write-Host 'Instalación completada.' -ForegroundColor Green
