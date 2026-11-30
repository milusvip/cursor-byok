@echo off
rem =============================================================
rem  Shortcut entry point. Forwards every argument to dev-start.bat.
rem
rem    dev.bat            launch dev stack
rem    dev.bat rebuild    full tauri dev build
rem    dev.bat check      print state, launch nothing
rem    dev.bat stop       stop Vite and desktop instances
rem
rem  ASCII only, CRLF line endings (cmd.exe requirement).
rem =============================================================
setlocal EnableExtensions

set "HERE=%~dp0"
if "%HERE:~-1%"=="\" set "HERE=%HERE:~0,-1%"

if not exist "%HERE%\dev-start.bat" (
  echo ERROR: dev-start.bat not found next to dev.bat
  exit /b 1
)

call "%HERE%\dev-start.bat" %*
exit /b %errorlevel%
