@echo off
rem Puts shortcuts to PointCloud View on the desktop and into the Start menu.
setlocal
set "PCV_DIR=%~dp0"
set "PCV_EXE=%~dp0PointCloud View.exe"

if not exist "%PCV_EXE%" (
    echo [ERROR] There is no "PointCloud View.exe" in this folder. Run "Rebuild Release.cmd" first.
    pause
    exit /b 1
)

rem The paths go through variables, so that any folder name works.
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
    "$ErrorActionPreference = 'Stop';" ^
    "$shell = New-Object -ComObject WScript.Shell;" ^
    "foreach ($place in 'Desktop', 'Programs') {" ^
    "  $file = Join-Path ([Environment]::GetFolderPath($place)) 'PointCloud View.lnk';" ^
    "  $s = $shell.CreateShortcut($file);" ^
    "  $s.TargetPath = $env:PCV_EXE;" ^
    "  $s.WorkingDirectory = $env:PCV_DIR;" ^
    "  $s.IconLocation = $env:PCV_EXE + ',0';" ^
    "  $s.Description = 'Viewer for point clouds';" ^
    "  $s.Save();" ^
    "  Write-Host ('Created ' + $file)" ^
    "}"
if errorlevel 1 (
    echo.
    echo [ERROR] The shortcuts could not be created.
    pause
    exit /b 1
)

echo.
echo Done. PointCloud View is on your desktop and in the Start menu.
pause
