@echo off
rem Builds "PointCloud View.exe" from the source in this folder. Needs Rust and the Visual Studio Build Tools (C++).
setlocal
cd /d "%~dp0"

where cargo >nul 2>nul
if errorlevel 1 if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul
if errorlevel 1 (
    echo [ERROR] Rust is not installed, or "cargo" is not in the PATH. See https://rustup.rs
    pause
    exit /b 1
)

rem Any version of the Build Tools will do.
set "VS="
set "PATH=%PATH%;%ProgramFiles(x86)%\Microsoft Visual Studio\Installer"
where vswhere >nul 2>nul
if not errorlevel 1 for /f "usebackq delims=" %%i in (`vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VS=%%i"
if defined VS if exist "%VS%\VC\Auxiliary\Build\vcvars64.bat" call "%VS%\VC\Auxiliary\Build\vcvars64.bat" >nul

echo Building PointCloud View ...
cargo build --release --offline
if errorlevel 1 (
    echo.
    echo [ERROR] The build failed. "PointCloud View.exe" was not changed.
    pause
    exit /b 1
)

:copy
copy /y "target\release\pointcloud-view.exe" "PointCloud View.exe" >nul
if errorlevel 1 (
    echo.
    echo "PointCloud View.exe" could not be replaced. If the program is running, close it, then
    pause
    goto copy
)

echo.
echo Done. "PointCloud View.exe" is new.
pause
