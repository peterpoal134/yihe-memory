@echo off
setlocal
chcp 65001 >nul
if not exist "%~dp0bge\runtime\python.exe" (
  echo 此向导需要完整的 Windows 程序包。仅使用源码时，请先查阅 README.md 和 docs\development.md。
  pause
  exit /b 1
)
"%~dp0bge\runtime\python.exe" -I -B -X utf8 "%~dp0agents\migrate.py"
set "result=%errorlevel%"
pause
exit /b %result%
