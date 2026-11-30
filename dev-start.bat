@echo off
rem =============================================================
rem  Cursor BYOK - development launcher
rem
rem    dev-start.bat            Vite (1420) + dev-mode desktop binary
rem    dev-start.bat rebuild    npm run tauri:dev (compiles debug build)
rem    dev-start.bat check      print detection state, launch nothing
rem    dev-start.bat stop       stop Vite and any running desktop instance
rem
rem  ASCII only: cmd.exe parses this file in the ANSI code page.
rem  CRLF line endings are required; bare LF breaks goto :eof.
rem =============================================================
setlocal EnableExtensions EnableDelayedExpansion

set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"
set "APPS=%ROOT%\apps\desktop"
set "EXE_PROD=%ROOT%\target\release\cursor-byok-desktop.exe"
set "EXE_DEV=%ROOT%\target\release\cursor-byok-desktop.dev.exe"
set "EXE=%EXE_DEV%"
if not exist "%EXE_DEV%" set "EXE=%EXE_PROD%"
set "VITE_TITLE=Cursor BYOK Vite"
set "VITE_PORT=1420"
set "STARTED_VITE=0"

if /i "%~1"=="rebuild" goto :rebuild
if /i "%~1"=="check"   goto :check
if /i "%~1"=="stop"    goto :stop

echo [1/5] Checking layout
if not exist "%EXE%" (
  echo   ERROR: binary not found: %EXE%
  echo   Build it with:  dev-start.bat rebuild
  goto :fail
)
if not exist "%APPS%\package.json" (
  echo   ERROR: frontend project not found: %APPS%
  goto :fail
)
if not exist "%APPS%\node_modules" (
  echo   node_modules is missing, running npm install once...
  pushd "%APPS%"
  call npm install
  if errorlevel 1 (
    popd
    echo   ERROR: npm install failed.
    goto :fail
  )
  popd
)

echo [2/5] Detecting how this binary was built
call :detect
echo   mode: !BUILD_MODE!
if /i "!BUILD_MODE!"=="prod" (
  echo   This binary embeds the frontend, so no Vite server is needed.
  call :kill_desktop quiet
  start "" "%EXE%"
  goto :done
)

echo [3/5] Checking for a stale desktop instance
call :desktop_running
if "!RUNNING!"=="1" (
  echo   A desktop instance is already running and would steal the new one.
  set "ANS="
  set /p "ANS=  Terminate it and continue? [Y/n] "
  if /i "!ANS!"=="n" (
    echo   Aborted.
    goto :fail
  )
  call :kill_desktop
)

echo [4/5] Starting Vite on 127.0.0.1:!VITE_PORT!
call :port_open !VITE_PORT!
if "!PORT_OPEN!"=="1" (
  echo   Port !VITE_PORT! is already served, reusing it.
) else (
  start "!VITE_TITLE!" /D "%APPS%" cmd /c "npm run dev"
  set "STARTED_VITE=1"
)
call :wait_port 60
if errorlevel 1 (
  echo   ERROR: Vite did not open port !VITE_PORT! within 60s.
  echo   Start it manually to see the error:
  echo     cd /d "%APPS%" ^&^& npm run dev
  goto :fail
)
echo   Vite is up.

echo [5/5] Launching the desktop shell
echo   Quit it from the tray icon to return here.
start "" /wait "%EXE%"

if "!STARTED_VITE!"=="1" (
  echo Returning: stopping Vite...
  call :kill_vite
)
goto :done

rem -------------------------------------------------------------
rem  Subroutines. Every one must end with exit /b, never goto :eof.
rem -------------------------------------------------------------

:detect
rem Sets BUILD_MODE to dev or prod by looking for the #[cfg(dev)] literal.
set "BUILD_MODE=unknown"
for /f "usebackq delims=" %%M in (`powershell -NoProfile -Command "$s=[IO.File]::ReadAllText('%EXE%'); if($s.Contains('Vite development URL')){'dev'}else{'prod'}"`) do set "BUILD_MODE=%%M"
exit /b 0

:desktop_running
rem Sets RUNNING to 1 when the desktop process exists.
set "RUNNING=0"
for /f "delims=" %%L in ('tasklist /fi "IMAGENAME eq cursor-byok-desktop.exe" /nh') do (
  echo %%L | findstr /i "cursor-byok-desktop.exe" >nul && set "RUNNING=1"
)
exit /b 0

:kill_desktop
taskkill /f /im cursor-byok-desktop.exe >nul 2>nul
taskkill /f /im cursor-byok-desktop.dev.exe >nul 2>nul
if /i not "%~1"=="quiet" (
  if errorlevel 1 (echo   No instance to stop.) else (echo   Instance stopped.)
)
exit /b 0

:port_open
rem Sets PORT_OPEN to 1 when the given local port has a listener.
set "PORT_OPEN=0"
for /f "tokens=*" %%L in ('netstat -ano ^| findstr /c:":%~1 " ^| findstr /c:"LISTENING"') do set "PORT_OPEN=1"
exit /b 0

:wait_port
rem Waits up to %~1 seconds for !VITE_PORT!. Exits 1 on timeout.
set /a WAITED=0
:wait_port_loop
call :port_open !VITE_PORT!
if "!PORT_OPEN!"=="1" exit /b 0
set /a WAITED+=1
if !WAITED! GEQ %~1 exit /b 1
timeout /t 1 /nobreak >nul
goto :wait_port_loop

:kill_vite
taskkill /fi "WINDOWTITLE eq %VITE_TITLE%*" /t /f >nul 2>nul
rem Fallback: whatever is still listening on the Vite port.
for /f "tokens=5" %%P in ('netstat -ano ^| findstr /c:":!VITE_PORT! " ^| findstr /c:"LISTENING"') do taskkill /pid %%P /t /f >nul 2>nul
exit /b 0

:maybe_pause
if not defined NO_PAUSE pause
exit /b 0

rem -------------------------------------------------------------
rem  Extra modes
rem -------------------------------------------------------------

:check
echo Binary : %EXE%
if exist "%EXE%" (
  call :detect
  echo Build  : !BUILD_MODE!
  if /i "!BUILD_MODE!"=="dev"  echo Frontend: proxied to http://127.0.0.1:!VITE_PORT! ^(Vite must run^)
  if /i "!BUILD_MODE!"=="prod" echo Frontend: embedded in the binary ^(Vite not needed^)
) else (
  echo Build  : MISSING
)
call :port_open !VITE_PORT!
if "!PORT_OPEN!"=="1" (echo Vite   : listening on !VITE_PORT!) else (echo Vite   : not running)
call :desktop_running
if "!RUNNING!"=="1" (echo Desktop: running) else (echo Desktop: not running)
if not exist "%APPS%\node_modules" echo Warn   : %APPS%\node_modules is missing
goto :done

:rebuild
echo Running the full dev stack ^(npm run tauri:dev^)
echo   The first run compiles a debug binary and can take a while.
echo   Press Ctrl+C to stop.
pushd "%APPS%"
call npm run tauri:dev
popd
goto :done

:stop
call :kill_vite
echo Vite stopped for port !VITE_PORT!.
call :kill_desktop
goto :done

rem -------------------------------------------------------------

:fail
echo.
echo Failed. Nothing was left running on purpose.
call :maybe_pause
exit /b 1

:done
echo.
echo Done.
call :maybe_pause
exit /b 0
