@echo off
setlocal
set "GHAR_SELF=%~f0"
set "GHAR_ARGS=%*"
powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; try { $lines=Get-Content -LiteralPath $env:GHAR_SELF; $index=[Array]::IndexOf($lines,'# GHAR_PS_BEGIN'); if($index -lt 0){throw 'GHAR_PS_BEGIN marker not found'}; $code=($lines[($index+1)..($lines.Length-1)] -join [Environment]::NewLine); $script=[scriptblock]::Create($code); if($env:GHAR_ARGS){Invoke-Expression ('& $script ' + $env:GHAR_ARGS)}else{& $script} } catch { [Console]::Error.WriteLine($_); exit 1 }"
set "GHAR_RC=%ERRORLEVEL%"
if not "%GHAR_RC%"=="0" (
    echo.
    echo ghar uninstallation failed. Run this file as administrator.
    pause
)
endlocal & exit /b %GHAR_RC%

# GHAR_PS_BEGIN
param(
    [string]$InstallDir = "$env:ProgramFiles\ghar",
    [string]$ConfigDir = "$env:ProgramData\ghar",
    [string]$ServiceName = "ghar"
)

$principal = New-Object Security.Principal.WindowsPrincipal(
    [Security.Principal.WindowsIdentity]::GetCurrent()
)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "Administrator privileges are required. Right-click uninstall.cmd and run as administrator."
}

$service = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
if ($null -ne $service) {
    if ($service.Status -ne "Stopped") {
        Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue
        $service.WaitForStatus("Stopped", [TimeSpan]::FromSeconds(45))
    }
    sc.exe delete $ServiceName | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe delete failed with exit code $LASTEXITCODE" }
    Write-Host "Removed service $ServiceName"
}

$binary = Join-Path $InstallDir "ghar.exe"
$sourceDir = Split-Path -Parent $env:GHAR_SELF
$fallbackBinary = Join-Path $sourceDir "ghar.exe"
$configFile = Join-Path $ConfigDir "config.toml"
$cleanupBinary = $null
if (Test-Path -LiteralPath $binary -PathType Leaf) {
    $cleanupBinary = $binary
} elseif (Test-Path -LiteralPath $fallbackBinary -PathType Leaf) {
    $cleanupBinary = $fallbackBinary
    Write-Host "Installed ghar.exe missing; using package copy for hosts cleanup."
}
if ($null -ne $cleanupBinary) {
    if (Test-Path -LiteralPath $configFile -PathType Leaf) {
        & $cleanupBinary remove --config $configFile
    } else {
        Write-Host "Configuration is missing; cleaning only the built-in default hosts path."
        Remove-Item Env:GHAR_CONFIG -ErrorAction SilentlyContinue
        & $cleanupBinary remove
    }
    if ($LASTEXITCODE -ne 0) {
        throw "Hosts cleanup failed. Inspect $env:SystemRoot\System32\drivers\etc\hosts for GHAR markers."
    }
    if (Test-Path -LiteralPath $binary -PathType Leaf) {
        Remove-Item -LiteralPath $binary -Force
    }
} else {
    Write-Warning "ghar.exe not found; skipped hosts cleanup. Remove only the marked GHAR block manually if present."
}

if (Test-Path -LiteralPath $InstallDir) {
    $remaining = Get-ChildItem -LiteralPath $InstallDir -Force
    if ($remaining.Count -eq 0) {
        Remove-Item -LiteralPath $InstallDir -Force
    } else {
        Write-Host "Kept non-empty install directory: $InstallDir"
    }
}
Write-Host "ghar uninstalled. Configuration and backups remain in $ConfigDir"
