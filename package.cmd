@echo off
setlocal
set "ROOT=%~dp0"
cd /d "%ROOT%"

set "SKIP_TESTS=0"
set "SKIP_CHECKS=0"
set "ARCH=x86_64"
set "TARGET=x86_64-pc-windows-msvc"

:parse_args
if "%~1"=="" goto :args_done
if /I "%~1"=="--arch" (
    if "%~2"=="" (
        echo --arch requires x86_64 or aarch64
        goto :usage_error
    )
    set "ARCH=%~2"
    shift
    shift
    goto :parse_args
)
if /I "%~1"=="--arch=x86_64" set "ARCH=x86_64"
if /I "%~1"=="--arch=aarch64" set "ARCH=aarch64"
if /I "%~1"=="--skip-tests" set "SKIP_TESTS=1"
if /I "%~1"=="--skip-checks" (set "SKIP_TESTS=1" & set "SKIP_CHECKS=1")
if /I "%~1"=="-h" goto :usage
if /I "%~1"=="--help" goto :usage
if /I "%~1"=="--skip-tests" goto :next_arg
if /I "%~1"=="--skip-checks" goto :next_arg
if /I "%~1"=="--arch=x86_64" goto :next_arg
if /I "%~1"=="--arch=aarch64" goto :next_arg
echo Unknown option: %~1
goto :usage_error
:next_arg
shift
goto :parse_args

:args_done
if /I "%ARCH%"=="aarch64" (
    set "TARGET=aarch64-pc-windows-msvc"
) else if /I not "%ARCH%"=="x86_64" (
    echo Unsupported architecture: %ARCH%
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

cargo build --release --target %TARGET%
if errorlevel 1 (
    echo package.cmd: MSVC target build failed for %TARGET%.
    echo Install Visual Studio Build Tools and rustup target %TARGET%.
    exit /b 1
)

if not exist "dist\ghar-windows-%ARCH%" mkdir "dist\ghar-windows-%ARCH%"
copy /Y "target\%TARGET%\release\ghar.exe" "dist\ghar-windows-%ARCH%\ghar.exe" >nul
if errorlevel 1 exit /b 1
copy /Y "packaging\windows\ghar.toml.example" "dist\ghar-windows-%ARCH%\ghar.toml.example" >nul
if errorlevel 1 exit /b 1
copy /Y "packaging\windows\install.cmd" "dist\ghar-windows-%ARCH%\install.cmd" >nul
if errorlevel 1 exit /b 1
copy /Y "packaging\windows\uninstall.cmd" "dist\ghar-windows-%ARCH%\uninstall.cmd" >nul
if errorlevel 1 exit /b 1

set "GHAR_ARCH=%ARCH%"
powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; $arch=$env:GHAR_ARCH; $dist=(Resolve-Path 'dist').Path; $name='ghar-windows-'+$arch; $dir=Join-Path $dist $name; $zip=Join-Path $dist ($name+'.zip'); if(Test-Path -LiteralPath $zip){Remove-Item -LiteralPath $zip -Force}; Compress-Archive -LiteralPath $dir -DestinationPath $zip -CompressionLevel Optimal; $hash=(Get-FileHash -LiteralPath $zip -Algorithm SHA256); $line=$hash.Hash.ToLowerInvariant()+'  '+$name+'.zip'; [IO.File]::WriteAllLines((Join-Path $dist 'SHA256SUMS'), @($line), [Text.UTF8Encoding]::new($false)); Write-Host $line; Write-Host ('Created: '+$zip)"
if errorlevel 1 exit /b 1

echo Done. Linux packages are built by package.sh on Linux.
endlocal & exit /b 0

:usage
echo Usage: package.cmd [--arch x86_64^|aarch64] [--skip-tests^|--skip-checks]
echo Builds a Windows MSVC binary, ZIP and SHA256SUMS using local Cargo.
echo For Linux packages, run ./package.sh --linux-only on Linux.
endlocal & exit /b 0

:usage_error
echo Usage: package.cmd [--arch x86_64^|aarch64] [--skip-tests^|--skip-checks]
endlocal & exit /b 2
