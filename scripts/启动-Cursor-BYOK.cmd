@echo off
chcp 65001 >nul
set "EXE=%~dp0target\release\cursor-byok-desktop.exe"
if not exist "%EXE%" (
  echo 未找到: %EXE%
  echo 请先在 D:\cursor-byok 执行编译，或安装 NSIS 包:
  echo   target\release\bundle\nsis\Cursor BYOK_1.0.4_x64-setup.exe
  pause
  exit /b 1
)
start "" "%EXE%"
