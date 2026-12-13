@echo off
setlocal
set "ROOT=%~dp0"
cd /d "%ROOT%"

set "SKIP_TESTS=0"
set "SKIP_CHECKS=0"
if /I "%~1"=="--skip-tests" set "SKIP_TESTS=1"
if /I "%~1"=="--skip-checks" (set "SKIP_TESTS=1" & set "SKIP_CHECKS=1")
if /I "%~1"=="-h" goto :usage
if /I "%~1"=="--help" goto :usage
if not "%~1"=="" if not "%~1"=="--skip-tests" if not "%~1"=="--skip-checks" (
    echo Unknown option: %~1
    goto :usage_error
)

where cargo.exe >nul 2>nul
if errorlevel 1 (
    echo package.cmd: cargo.exe not found in PATH
    exit /b 1
)

if "%SKIP_CHECKS%"=="0" (
    cargo fmt -- --check
    if errorlevel 1 exit /b 1
    if "%SKIP_TESTS%"=="0" (
        cargo test --all-targets
        if errorlevel 1 exit /b 1
    )
    cargo clippy --all-targets -- -D warnings
    if errorlevel 1 exit /b 1
)

cargo build --release --target x86_64-pc-windows-msvc
if errorlevel 1 (
    echo package.cmd: MSVC target build failed.
    echo Install Visual Studio Build Tools and rustup target x86_64-pc-windows-msvc.
    exit /b 1
)

if not exist "dist\ghar-windows-x86_64" mkdir "dist\ghar-windows-x86_64"
copy /Y "target\x86_64-pc-windows-msvc\release\ghar.exe" "dist\ghar-windows-x86_64\ghar.exe" >nul
if errorlevel 1 exit /b 1
copy /Y "packaging\windows\ghar.toml.example" "dist\ghar-windows-x86_64\ghar.toml.example" >nul
if errorlevel 1 exit /b 1
copy /Y "packaging\windows\install.cmd" "dist\ghar-windows-x86_64\install.cmd" >nul
if errorlevel 1 exit /b 1
copy /Y "packaging\windows\uninstall.cmd" "dist\ghar-windows-x86_64\uninstall.cmd" >nul
if errorlevel 1 exit /b 1

powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; $dist=(Resolve-Path 'dist').Path; $dir=Join-Path $dist 'ghar-windows-x86_64'; $zip=Join-Path $dist 'ghar-windows-x86_64.zip'; if(Test-Path -LiteralPath $zip){Remove-Item -LiteralPath $zip -Force}; Compress-Archive -LiteralPath $dir -DestinationPath $zip -CompressionLevel Optimal; $hash=(Get-FileHash -LiteralPath $zip -Algorithm SHA256); $line=$hash.Hash.ToLowerInvariant()+'  ghar-windows-x86_64.zip'; [IO.File]::WriteAllLines((Join-Path $dist 'SHA256SUMS'), @($line), [Text.UTF8Encoding]::new($false)); Write-Host $line; Write-Host ('Created: '+$zip)"
if errorlevel 1 exit /b 1

echo Done. Linux packages are built by package.sh on Linux.
endlocal & exit /b 0

:usage
echo Usage: package.cmd [--skip-tests^|--skip-checks]
echo Builds Windows x86_64 MSVC binary, ZIP and SHA256SUMS using local Cargo.
echo For Linux and Windows cross-packages, run ./package.sh on Linux.
endlocal & exit /b 0

:usage_error
echo Usage: package.cmd [--skip-tests^|--skip-checks]
endlocal & exit /b 2
