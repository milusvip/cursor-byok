@echo off
rem =============================================================
rem  Restore Cursor's product.json from the pristine .bak copy.
rem
rem  Symptom this fixes: Cursor exits immediately after launch
rem  because product.json checksums still list files that a
rem  third-party patch (Vibe / booster tools) rewrote.
rem
rem  Steps: self-elevate -> timestamped backup -> restore from
rem         product.json.bak -> verify both files by SHA256.
rem
rem  ASCII only on purpose: cmd.exe parses this file in the OEM
rem  code page, so non-ASCII text would garble. CRLF required.
rem
rem  Cursor install path is fixed below; adjust if it moves.
rem =============================================================
setlocal EnableExtensions
title Fix Cursor Integrity
if not defined APP set "APP=D:\Program Files\cursor\resources\app"

net session >nul 2>&1
if not "%errorlevel%"=="0" (
  echo.
  echo  Requesting administrator rights, click YES on the UAC prompt...
  echo.
  powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
  exit /b
)

if not exist "%APP%\product.json" (
  echo  [X] Not found: %APP%\product.json
  echo      Check the Cursor install path at the top of this file.
  pause
  exit /b 1
)
if not exist "%APP%\product.json.bak" (
  echo  [X] Not found: %APP%\product.json.bak
  echo      Nothing to restore from. Abort.
  pause
  exit /b 1
)

for /f "usebackq delims=" %%T in (`powershell -NoProfile -Command "Get-Date -Format yyyyMMdd_HHmmss"`) do set "STAMP=%%T"
if not defined STAMP set "STAMP=manual"

echo  [1/4] Backing up the current product.json ...
copy /y "%APP%\product.json" "%APP%\product.json.wxmid.%STAMP%" >nul
if errorlevel 1 (
  echo  [X] Backup failed. Abort.
  pause
  exit /b 1
)
echo        saved as product.json.wxmid.%STAMP%

echo  [2/4] Restoring product.json from product.json.bak ...
copy /y "%APP%\product.json.bak" "%APP%\product.json" >nul
if errorlevel 1 (
  echo  [X] Restore failed. Abort.
  pause
  exit /b 1
)

echo  [3/4] Verifying restore by SHA256 ...
set "H1="
set "H2="
for /f "skip=1 delims=" %%H in ('certutil -hashfile "%APP%\product.json" SHA256') do (
  if not defined H1 set "H1=%%H"
)
for /f "skip=1 delims=" %%H in ('certutil -hashfile "%APP%\product.json.bak" SHA256') do (
  if not defined H2 set "H2=%%H"
)
set "H1=%H1: =%"
set "H2=%H2: =%"
echo        product.json     %H1%
echo        product.json.bak %H2%
if not defined H1 (
  echo  [X] Could not compute hashes. Verify by hand.
  pause
  exit /b 1
)
if /i not "%H1%"=="%H2%" (
  echo  [X] Hash mismatch - restore did not yield the pristine file.
  echo      Cursor may still refuse to start. Inspect both files.
  pause
  exit /b 1
)

echo  [4/4] Done.
echo.
echo  ============================================
echo   product.json restored and verified.
echo   Now start Cursor normally.
echo  ============================================
echo.
pause
exit /b 0
