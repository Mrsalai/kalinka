@echo off
cd /d "%~dp0"
where pythonw >nul 2>nul
if %errorlevel%==0 (
    start "" pythonw "%~dp0g29-shifter-bridge.py"
) else (
    start "" python "%~dp0g29-shifter-bridge.py"
)
