@echo off
setlocal
set "GHAR_SELF=%~f0"
set "GHAR_ARGS=%*"
powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; try { $lines=Get-Content -LiteralPath $env:GHAR_SELF; $index=[Array]::IndexOf($lines,'# GHAR_PS_BEGIN'); if($index -lt 0){throw 'GHAR_PS_BEGIN marker not found'}; $code=($lines[($index+1)..($lines.Length-1)] -join [Environment]::NewLine); $script=[scriptblock]::Create($code); if($env:GHAR_ARGS){Invoke-Expression ('& $script ' + $env:GHAR_ARGS)}else{& $script} } catch { [Console]::Error.WriteLine($_); exit 1 }"
set "GHAR_RC=%ERRORLEVEL%"
if not "%GHAR_RC%"=="0" (
    echo.
    echo ghar installation failed. Run this file as administrator.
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
    throw "Administrator privileges are required. Right-click install.cmd and run as administrator."
}

$sourceDir = Split-Path -Parent $env:GHAR_SELF
$binary = Join-Path $sourceDir "ghar.exe"
if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) {
    throw "ghar.exe was not found next to install.cmd."
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
New-Item -ItemType Directory -Force -Path $ConfigDir | Out-Null

$configFile = Join-Path $ConfigDir "config.toml"
if (-not (Test-Path -LiteralPath $configFile -PathType Leaf)) {
    $example = Join-Path $sourceDir "ghar.toml.example"
    if (-not (Test-Path -LiteralPath $example -PathType Leaf)) {
        throw "ghar.toml.example is missing."
    }
    Copy-Item -LiteralPath $example -Destination $configFile
    Write-Host "Created $configFile"
} else {
    Write-Host "Keeping existing $configFile"
}

$installedExe = Join-Path $InstallDir "ghar.exe"
& $binary validate --config $configFile
if ($LASTEXITCODE -ne 0) { throw "Configuration validation failed; service was not changed." }

$existing = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
if ($null -ne $existing -and $existing.Status -ne "Stopped") {
    Stop-Service -Name $ServiceName -Force
    $existing.WaitForStatus("Stopped", [TimeSpan]::FromSeconds(45))
}

Copy-Item -LiteralPath $binary -Destination $installedExe -Force

if ($null -ne $existing) {
    sc.exe config $ServiceName binPath= "`"$installedExe`" run --config `"$configFile`"" start= auto | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe config failed with exit code $LASTEXITCODE" }
} else {
    sc.exe create $ServiceName binPath= "`"$installedExe`" run --config `"$configFile`"" start= auto DisplayName= "ghar - GitHub auto resolver" | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe create failed with exit code $LASTEXITCODE" }
    sc.exe description $ServiceName "Resolves github.com through trusted configured DNS servers and maintains a managed hosts block." | Out-Null
}

sc.exe failure $ServiceName reset= 86400 actions= restart/10000/restart/30000/restart/60000 | Out-Null
if ($LASTEXITCODE -ne 0) { throw "sc.exe failure configuration failed with exit code $LASTEXITCODE" }
Start-Service -Name $ServiceName
Start-Sleep -Seconds 2
$service = Get-Service -Name $ServiceName -ErrorAction Stop
$service.Refresh()
if ($service.Status -ne "Running") {
    throw "ghar service did not remain running after startup. Check $ConfigDir\ghar.log and Windows Event Viewer."
}
$service | Format-List Name, Status, StartType
Write-Host "ghar installed and running. Logs: $ConfigDir\ghar.log"
Write-Host "Preview: `"$installedExe`" once --config `"$configFile`" --dry-run"
