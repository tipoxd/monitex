#Requires -Version 5.1
<#
.SYNOPSIS
    Backup consistente de la base SQLite de Monitex y de secrets.key.

.DESCRIPTION
    Usa la API de backup en caliente de SQLite desde Python (módulo sqlite3):
    no hace falta el CLI sqlite3 ni parar el servicio. Además:
      - Comprueba PRAGMA integrity_check antes de dar el backup por bueno.
      - Copia secrets.key con ACL restringida (sin imprimir su contenido).
      - Aplica retención: conserva las últimas -Keep copias.
    Si Python no está disponible, falla con un mensaje claro.

    Pensado para ejecutarse como SYSTEM desde el Programador de tareas, o como
    administrador. El destino debe ser una unidad distinta (idealmente cifrada
    y con copia fuera del servidor).

.PARAMETER DbPath
    Ruta de la base SQLite. Por defecto C:\ProgramData\Monitex\monitex.db.

.PARAMETER BackupDir
    Carpeta destino. Por defecto D:\Backups\Monitex.

.PARAMETER Keep
    Número de copias a conservar (las más recientes). Por defecto 14.

.PARAMETER PythonPath
    Ruta explícita a python.exe. Si se omite, se busca python, python3 y el
    lanzador py -3 en PATH.

.EXAMPLE
    .\backup-monitex.ps1

.EXAMPLE
    .\backup-monitex.ps1 -BackupDir 'E:\Backups\Monitex' -Keep 30

.EXAMPLE
    # Programador de tareas: diario a las 03:15 como SYSTEM
    $action = New-ScheduledTaskAction -Execute 'PowerShell.exe' `
        -Argument '-NoProfile -ExecutionPolicy Bypass -File "C:\Monitex\backup-monitex.ps1" -Keep 14'
    $trigger = New-ScheduledTaskTrigger -Daily -At '03:15'
    $principal = New-ScheduledTaskPrincipal -UserId 'NT AUTHORITY\SYSTEM' -LogonType ServiceAccount -RunLevel Highest
    Register-ScheduledTask -TaskName 'Monitex Backup' -Action $action -Trigger $trigger `
        -Principal $principal -Description 'Backup diario de Monitex'

.NOTES
    Python 3.8+ (64 bits). No requiere el CLI sqlite3. El backup de la BD sin
    secrets.key no permite descifrar los canales de notificación: guarda ambos
    juntos y prueba la restauración periódicamente. No imprime secretos.
    Si se ejecuta como SYSTEM y Python está instalado solo para un usuario,
    indica -PythonPath con la ruta absoluta a python.exe.
#>
[System.Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSUseShouldProcessForStateChangingFunctions', '',
    Justification = 'Helpers internos de un instalador/backup; el script no expone -WhatIf.')]
[System.Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSAvoidUsingWriteHost', '',
    Justification = 'Script de backup operativo; la salida va a la consola.')]
[CmdletBinding()]
param(
    [string]$DbPath = 'C:\ProgramData\Monitex\monitex.db',
    [string]$BackupDir = 'D:\Backups\Monitex',
    [ValidateRange(1, 3650)]
    [int]$Keep = 14,
    [string]$PythonPath = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$AdministratorsSid = '*S-1-5-32-544'  # Administrators
$SystemSid = '*S-1-5-18'              # SYSTEM

# ---------------------------------------------------------------------------
# Funciones auxiliares
# ---------------------------------------------------------------------------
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

function Resolve-Python {
    param([string]$ConfiguredPath)

    $candidates = New-Object System.Collections.Generic.List[object]

    if (-not [string]::IsNullOrWhiteSpace($ConfiguredPath)) {
        if (-not (Test-Path -LiteralPath $ConfiguredPath -PathType Leaf)) {
            throw "No existe -PythonPath: $ConfiguredPath"
        }
        $candidates.Add([pscustomobject]@{ Exe = (Resolve-Path -LiteralPath $ConfiguredPath).Path; Prefix = @() })
    }
    else {
        foreach ($name in @('python', 'python3')) {
            $command = Get-Command -Name $name -CommandType Application -ErrorAction SilentlyContinue |
                Select-Object -First 1
            if ($command) {
                $candidates.Add([pscustomobject]@{ Exe = $command.Source; Prefix = @() })
            }
        }
        $launcher = Get-Command -Name 'py' -CommandType Application -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if ($launcher) {
            $candidates.Add([pscustomobject]@{ Exe = $launcher.Source; Prefix = @('-3') })
        }
    }

    foreach ($candidate in $candidates) {
        try {
            $probeArgs = @($candidate.Prefix) + @('--version')
            & $candidate.Exe @probeArgs 2>&1 | Out-Null
            if ($LASTEXITCODE -eq 0) {
                # Verificar además que el módulo sqlite3 está disponible.
                $sqliteArgs = @($candidate.Prefix) + @(
                    '-c',
                    'import sqlite3, sys; sys.exit(0 if sys.version_info >= (3, 8) else 1)'
                )
                & $candidate.Exe @sqliteArgs 2>&1 | Out-Null
                if ($LASTEXITCODE -eq 0) {
                    return $candidate
                }
            }
        }
        catch {
            # Probar el siguiente candidato.
            Write-Verbose "Candidato Python descartado: $($_.Exception.Message)"
        }
    }

    throw ('No se encontró un Python 3 con el módulo sqlite3. ' +
        'Instala Python 3.8+ de 64 bits (https://www.python.org/downloads/windows/) ' +
        'marcando "Add python.exe to PATH", o pasa -PythonPath "C:\Python312\python.exe". ' +
        'Este backup necesita Python; no usa el CLI sqlite3.')
}

function Set-RestrictedBackupAcl {
    param([Parameter(Mandatory)][string]$Path)

    # Solo administradores y SYSTEM pueden leer las copias. El script debe
    # ejecutarse como SYSTEM o como administrador para poder aplicar la ACL.
    Invoke-Native -FilePath 'icacls.exe' -ArgumentList @(
        $Path,
        '/inheritance:r',
        '/grant:r',
        "${AdministratorsSid}:F",
        "${SystemSid}:F"
    ) -Action "Restringir permisos de $Path"
}

# ---------------------------------------------------------------------------
# 1. Comprobaciones previas
# ---------------------------------------------------------------------------
if (-not (Test-Path -LiteralPath $DbPath -PathType Leaf)) {
    throw "No existe la base de datos: $DbPath. Comprueba -DbPath y que Monitex esté instalado."
}

$backupRoot = [System.IO.Path]::GetPathRoot($BackupDir)
if ([string]::IsNullOrWhiteSpace($backupRoot) -or -not (Test-Path -LiteralPath $backupRoot)) {
    throw "La unidad de destino no existe: $BackupDir. Conecta el disco o usa -BackupDir."
}

$python = Resolve-Python -ConfiguredPath $PythonPath
Write-Host "Python: $($python.Exe)"

if (-not (Test-Path -LiteralPath $BackupDir -PathType Container)) {
    New-Item -ItemType Directory -Path $BackupDir -Force | Out-Null
}

$stamp = (Get-Date).ToUniversalTime().ToString('yyyyMMddTHHmmssZ')
$backupDb = Join-Path $BackupDir "monitex-$stamp.db"
$backupKey = Join-Path $BackupDir "monitex-$stamp.key"
$sourceKey = Join-Path (Split-Path -Parent $DbPath) 'secrets.key'

# ---------------------------------------------------------------------------
# 2. Backup en caliente con la API de SQLite (Python)
# ---------------------------------------------------------------------------
$pythonCode = @'
import sqlite3
import sys

source_path, target_path = sys.argv[1], sys.argv[2]

source = sqlite3.connect(source_path, timeout=30)
target = sqlite3.connect(target_path)
try:
    source.backup(target)  # API de backup en caliente de SQLite
finally:
    target.close()
    source.close()

check = sqlite3.connect(target_path)
try:
    result = check.execute("PRAGMA integrity_check").fetchone()[0]
finally:
    check.close()

if result != "ok":
    print("backup corrupto: " + str(result), file=sys.stderr)
    sys.exit(1)

print("integrity_check = ok")
'@

$pythonScript = Join-Path ([System.IO.Path]::GetTempPath()) ('monitex-backup-' + [Guid]::NewGuid().ToString('N') + '.py')
Set-Content -LiteralPath $pythonScript -Value $pythonCode -Encoding ASCII

try {
    Write-Host "Backup de $DbPath -> $backupDb"
    try {
        $pythonArgs = @($python.Prefix) + @($pythonScript, $DbPath, $backupDb)
        & $python.Exe @pythonArgs
        if ($LASTEXITCODE -ne 0) {
            throw "La API de backup de SQLite falló (código $LASTEXITCODE)."
        }
    }
    catch {
        # No dejar un .db a medias si Python falló.
        if (Test-Path -LiteralPath $backupDb -PathType Leaf) {
            Remove-Item -LiteralPath $backupDb -Force -ErrorAction SilentlyContinue
        }
        throw
    }

    $backupSize = (Get-Item -LiteralPath $backupDb).Length
    if ($backupSize -le 0) {
        throw "El backup quedó vacío: $backupDb"
    }
    # La BD también contiene hashes de usuarios y secretos de canales cifrados:
    # restringir la copia a administradores y SYSTEM, igual que secrets.key.
    try {
        Set-RestrictedBackupAcl -Path $backupDb
    }
    catch {
        Write-Warning ("No se pudo restringir la ACL del backup de la BD: " +
            "$($_.Exception.Message). Revisa los permisos de $BackupDir.")
    }

    Write-Host ("Backup OK: {0} ({1:N1} MB)" -f $backupDb, ($backupSize / 1MB))

    # -----------------------------------------------------------------------
    # 3. Copiar secrets.key con ACL restrictiva
    # -----------------------------------------------------------------------
    if (Test-Path -LiteralPath $sourceKey -PathType Leaf) {
        try {
            Copy-Item -LiteralPath $sourceKey -Destination $backupKey -Force
            Set-RestrictedBackupAcl -Path $backupKey
        }
        catch {
            # No dejar una copia de la clave con permisos amplios.
            if (Test-Path -LiteralPath $backupKey -PathType Leaf) {
                Remove-Item -LiteralPath $backupKey -Force -ErrorAction SilentlyContinue
            }
            throw ("No se pudo copiar/proteger secrets.key en el backup: " +
                "$($_.Exception.Message). Se aborta para no dejar la clave expuesta.")
        }
        Write-Host "Clave copiada con ACL restringida: $backupKey"
    }
    else {
        Write-Warning ("No existe $sourceKey. Se guardó solo la base de datos; " +
            'sin la clave maestra los canales cifrados no se podrán descifrar. ' +
            'Si aún no hay canales, la clave se creará en el primer uso.')
    }
}
finally {
    Remove-Item -LiteralPath $pythonScript -Force -ErrorAction SilentlyContinue
}

# ---------------------------------------------------------------------------
# 4. Retención: conservar las últimas -Keep copias (y sus claves)
# ---------------------------------------------------------------------------
$backups = @(Get-ChildItem -LiteralPath $BackupDir -Filter 'monitex-*.db' -File |
    Sort-Object -Property LastWriteTime -Descending)

if ($backups.Count -gt $Keep) {
    $toDelete = @($backups | Select-Object -Skip $Keep)
    foreach ($old in $toDelete) {
        $oldKey = Join-Path $BackupDir ([System.IO.Path]::GetFileNameWithoutExtension($old.Name) + '.key')
        Remove-Item -LiteralPath $old.FullName -Force
        if (Test-Path -LiteralPath $oldKey -PathType Leaf) {
            Remove-Item -LiteralPath $oldKey -Force
        }
        Write-Host "Retención: eliminado $($old.Name)"
    }
}
else {
    Write-Host "Retención: $($backups.Count) copia(s), máximo $Keep."
}

Write-Host 'Backup completado.' -ForegroundColor Green
