@echo off
rem Builds "PointCloud View.exe" from the source in this folder. Needs Rust and the Visual Studio Build Tools (C++).
rem Without Rust, it offers to download the finished program, which needs nothing installed.
setlocal
cd /d "%~dp0"
set "PCV_DIR=%~dp0"
set "PCV_PAGE=https://github.com/MustafaMohammedain/PointCloud-View/releases/latest"

where cargo >nul 2>nul
if errorlevel 1 if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul
if errorlevel 1 goto download

rem Any version of the Build Tools will do.
set "VS="
set "PATH=%PATH%;%ProgramFiles(x86)%\Microsoft Visual Studio\Installer"
where vswhere >nul 2>nul
if not errorlevel 1 for /f "usebackq delims=" %%i in (`vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VS=%%i"
if defined VS if exist "%VS%\VC\Auxiliary\Build\vcvars64.bat" call "%VS%\VC\Auxiliary\Build\vcvars64.bat" >nul

rem Only the first build on a computer downloads the libraries. Later ones work without the internet.
echo Building PointCloud View ...
cargo build --release
if errorlevel 1 (
    echo.
    echo [ERROR] The build failed. "PointCloud View.exe" was not changed.
    if not defined VS echo The Visual Studio Build Tools with C++ were not found on this computer. They are needed to build it.
    echo The finished program is at %PCV_PAGE%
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
exit /b 0

:download
echo This folder holds the source code. Building the program from it needs Rust, which is not on this computer.
echo.
echo You don't need Rust to use PointCloud View. The finished program is on GitHub (about 5 MB)
echo and runs without installing anything.
echo.
set "PCV_ANSWER="
set /p "PCV_ANSWER=Download it into this folder now? [Y/n] "
if /i "%PCV_ANSWER:~0,1%"=="n" (
    echo.
    echo You can get it any time at %PCV_PAGE%
    pause
    exit /b 1
)

echo.
echo Downloading ...
rem GitHub names the latest release and the checksum of its file. The proxy settings of Windows are used.
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
    "$ErrorActionPreference = 'Stop';" ^
    "$ProgressPreference = 'SilentlyContinue';" ^
    "$work = Join-Path ([IO.Path]::GetTempPath()) ('pcv-' + [guid]::NewGuid());" ^
    "try {" ^
    "  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12;" ^
    "  if ([Net.WebRequest]::DefaultWebProxy) { [Net.WebRequest]::DefaultWebProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials };" ^
    "  $release = Invoke-RestMethod -UseBasicParsing 'https://api.github.com/repos/MustafaMohammedain/PointCloud-View/releases/latest';" ^
    "  $file = $release.assets | Where-Object { $_.name -like '*-Windows.zip' } | Select-Object -First 1;" ^
    "  if (-not $file) { throw 'The latest release has no file for Windows.' };" ^
    "  $null = New-Item -ItemType Directory $work;" ^
    "  $zip = Join-Path $work 'download.zip';" ^
    "  Invoke-WebRequest -UseBasicParsing $file.browser_download_url -OutFile $zip;" ^
    "  if ($file.digest -and $file.digest -ne ('sha256:' + (Get-FileHash $zip -Algorithm SHA256).Hash)) { throw 'The download is damaged.' };" ^
    "  Expand-Archive $zip (Join-Path $work 'files');" ^
    "  $exe = Get-ChildItem (Join-Path $work 'files') -Recurse -Filter 'PointCloud View.exe' | Select-Object -First 1;" ^
    "  if (-not $exe) { throw 'The program is not in the download.' };" ^
    "  Copy-Item $exe.FullName (Join-Path $env:PCV_DIR 'PointCloud View.exe') -Force;" ^
    "  Write-Host ('PointCloud View ' + $release.tag_name + ' is ready.')" ^
    "} catch { Write-Host ('[ERROR] ' + $_.Exception.Message); exit 1 }" ^
    "finally { if (Test-Path $work) { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue } }"
if errorlevel 1 (
    echo.
    echo The program could not be downloaded from here. The download page opens in your browser instead.
    echo %PCV_PAGE%
    start "" "%PCV_PAGE%"
    pause
    exit /b 1
)

echo.
echo Done. Double-click "PointCloud View.exe" in this folder to start it.
echo "Create Desktop & Start Menu Shortcut.cmd" adds shortcuts.
pause
