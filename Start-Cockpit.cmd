@echo off
setlocal
rem Open a local dashboard by default. Forward explicit arguments unchanged.
title Ollama Cockpit
set "HUD_DEFAULT_ARGS="
if "%~1"=="" set "HUD_DEFAULT_ARGS=--open"

set "HUD_BIN=%~dp0ollama-hud.exe"
if exist "%HUD_BIN%" goto run_binary
set "HUD_BIN=%~dp0target\release\ollama-hud.exe"
if exist "%HUD_BIN%" goto run_binary
set "HUD_BIN=ollama-hud.exe"
where "%HUD_BIN%" >nul 2>nul
if not errorlevel 1 goto run_binary

if not exist "%~dp0Cargo.toml" goto try_deno
where cargo >nul 2>nul
if errorlevel 1 goto try_deno
echo [Ollama HUD] Building native Rust engine ^(first run only^)...
cargo run --release --locked --manifest-path "%~dp0Cargo.toml" -- %HUD_DEFAULT_ARGS% %*
goto finish

:run_binary
"%HUD_BIN%" %HUD_DEFAULT_ARGS% %*
goto finish

:try_deno
if not exist "%~dp0server.ts" goto unavailable
where deno >nul 2>nul
if errorlevel 1 goto unavailable
echo [Ollama HUD] Using legacy Deno engine. Available flags: --open, --lan.
deno run --allow-net --allow-read --allow-run=cmd.exe,powershell.exe,nvidia-smi --allow-env --allow-sys=networkInterfaces --allow-write="%~dp0.cockpit-key" "%~dp0server.ts" %HUD_DEFAULT_ARGS% %*
goto finish

:unavailable
echo Ollama HUD needs a release binary, or a source checkout with Rust or Deno.
echo   Option 1 ^(Recommended^): Download ollama-hud.exe from GitHub Releases
echo   Option 2: Install Rust ^(https://rustup.rs^) and run this script again
echo   Option 3: Install Deno ^(winget install DenoLand.Deno^) for the legacy dashboard
if defined HUD_DEFAULT_ARGS pause
exit /b 1

:finish
set "HUD_EXIT=%ERRORLEVEL%"
if not "%HUD_EXIT%"=="0" if defined HUD_DEFAULT_ARGS pause
exit /b %HUD_EXIT%
