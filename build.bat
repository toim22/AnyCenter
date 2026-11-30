@echo off
rem Builds the AnyCenter release artifacts into dist\:
rem   AnyCenter-<version>-windows-x64-setup.exe   Inno Setup installer (per-user by default)
rem   AnyCenter-<version>-windows-x64.zip         portable copy (portable.txt keeps data next to the exe)
rem   SHA256SUMS.txt                              checksums AnyCenter verifies downloads against
rem
rem Needs Rust (stable, MSVC) and Inno Setup 6. Set ISCC to ISCC.exe if it isn't in a standard place.
setlocal enableextensions
cd /d "%~dp0"

set VERSION=
for /f "tokens=2 delims== " %%v in ('findstr /b /r /c:"version *=" Cargo.toml') do if not defined VERSION set "VERSION=%%~v"
if "%VERSION%"=="" (
  echo Couldn't read the version from Cargo.toml.
  exit /b 1
)
echo Building AnyCenter %VERSION%

cargo build --release --locked -p anycenter || exit /b 1

if not defined ISCC (
  if exist "%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe" set "ISCC=%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"
)
if not defined ISCC (
  if exist "%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
)
if not defined ISCC (
  echo Inno Setup 6 wasn't found. Install it or set ISCC to the path of ISCC.exe.
  exit /b 1
)

if exist dist rmdir /s /q dist
mkdir dist

"%ISCC%" /Q /DAppVersion=%VERSION% installer\AnyCenter.iss || exit /b 1

powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Version %VERSION% || exit /b 1

echo.
echo Done:
dir /b dist
