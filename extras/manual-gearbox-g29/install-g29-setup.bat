@echo off
setlocal enabledelayedexpansion
title VODKA Manual-6 G29 + DualSense Setup

echo ============================================================
echo   VODKA Manual-6 Gearbox - Logitech G29 Setup Installer
echo ============================================================
echo.

set "PKG_DIR=%~dp0"
set "VODKA_DIR=%~dp0.."

:: Ask for VODKA folder if vodka.exe is not in parent directory
if not exist "%VODKA_DIR%\vodka.exe" (
    set /p "VODKA_DIR=Enter the full path to your VODKA folder (containing vodka.exe): "
)
if not exist "%VODKA_DIR%\vodka.exe" (
    echo [ERROR] Could not find vodka.exe in "%VODKA_DIR%".
    pause
    exit /b 1
)

echo [1/4] Installing g29-shifter-bridge.py...
copy /Y "%PKG_DIR%g29-shifter-bridge.py" "%VODKA_DIR%\g29-shifter-bridge.py" >nul
copy /Y "%PKG_DIR%start-g29-bridge.bat" "%VODKA_DIR%\start-g29-bridge.bat" >nul
echo       Copied to "%VODKA_DIR%"

echo [2/4] Installing manual-gearbox.ini...
set "DATA_FOUND=0"
for /d %%D in ("%VODKA_DIR%\Data\*") do (
    copy /Y "%PKG_DIR%config\manual-gearbox.ini" "%%D\manual-gearbox.ini" >nul
    echo       Installed to "%%D\manual-gearbox.ini"
    set "DATA_FOUND=1"
)
if "%DATA_FOUND%"=="0" (
    echo       [INFO] No Data\<title-id> folder found yet. Launch VODKA once, then re-run this script.
)

echo [3/4] Optional: Installing x360ce PadSettings.xml...
set /p "X360_DIR=Enter your x360ce folder (or press Enter to skip): "
if not "%X360_DIR%"=="" (
    if exist "%X360_DIR%\x360ce\Settings" (
        if exist "%X360_DIR%\x360ce\Settings\x360ce.PadSettings.xml" (
            copy /Y "%X360_DIR%\x360ce\Settings\x360ce.PadSettings.xml" "%X360_DIR%\x360ce\Settings\x360ce.PadSettings.xml.bak" >nul
        )
        copy /Y "%PKG_DIR%config\x360ce.PadSettings.xml" "%X360_DIR%\x360ce\Settings\x360ce.PadSettings.xml" >nul
        echo       Installed x360ce.PadSettings.xml (backup saved as .bak).
        echo       Restart x360ce if it is currently running.
    ) else if exist "%X360_DIR%\Settings" (
        if exist "%X360_DIR%\Settings\x360ce.PadSettings.xml" (
            copy /Y "%X360_DIR%\Settings\x360ce.PadSettings.xml" "%X360_DIR%\Settings\x360ce.PadSettings.xml.bak" >nul
        )
        copy /Y "%PKG_DIR%config\x360ce.PadSettings.xml" "%X360_DIR%\Settings\x360ce.PadSettings.xml" >nul
        echo       Installed x360ce.PadSettings.xml (backup saved as .bak).
        echo       Restart x360ce if it is currently running.
    ) else (
        echo       [WARN] Could not find Settings folder inside "%X360_DIR%".
        echo       Copy config\x360ce.PadSettings.xml manually into x360ce\Settings\.
    )
) else (
    echo       Skipped. Note: x360ce is required for G29 when using DualSense on SDL simultaneously.
)

echo [4/4] Checking Python...
where pythonw >nul 2>nul
if %errorlevel%==0 (
    echo       Found pythonw. You can start the bridge with start-g29-bridge.bat
) else (
    where python >nul 2>nul
    if %errorlevel%==0 (
        echo       Found python.
    ) else (
        echo       [WARN] Python 3 was not found in PATH. Install Python 3 from python.org to run g29-shifter-bridge.py.
    )
)

echo.
echo Setup complete. Reminders:
echo   1. Install Logitech G HUB and keep Num Lock ON while driving.
echo   2. In VODKA Launcher - Settings - Controls - PlayStation input, select SDL.
echo      (Required for G29 + DualSense to work at the same time.)
echo   3. Run x360ce with your G29 mapped to Xbox 360 Controller 1.
echo   4. Run start-g29-bridge.bat before playing (or add it to Windows Startup).
echo.
pause
