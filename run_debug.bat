@echo off
setlocal
cd /d "%~dp0"
python "%~dp0main.py" --show %*
if %ERRORLEVEL% NEQ 0 pause
