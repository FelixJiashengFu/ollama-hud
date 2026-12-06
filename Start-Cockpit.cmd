@echo off
rem Ollama Cockpit launcher: prefers the native Rust binary (instant startup, native Win32/PDH
rem telemetry, offline QR, flight recorder & Prometheus /metrics), builds with cargo if available,
rem and gracefully falls back to the legacy Deno server.
title Ollama Cockpit
cd /d "%~dp0"

if exist "%~dp0ollama-hud.exe" (
  "%~dp0ollama-hud.exe" --open --lan %*
  if errorlevel 1 pause
  exit /b %errorlevel%
)

if exist "%~dp0target\release\ollama-hud.exe" (
  "%~dp0target\release\ollama-hud.exe" --open --lan %*
  if errorlevel 1 pause
  exit /b %errorlevel%
)

where ollama-hud >nul 2>nul && (
  ollama-hud --open --lan %*
  if errorlevel 1 pause
  exit /b %errorlevel%
)

where cargo >nul 2>nul && (
  echo [Ollama HUD] Building native Rust engine ^(first run only^)...
  cargo build --release
  if not errorlevel 1 (
    "%~dp0target\release\ollama-hud.exe" --open --lan %*
    if errorlevel 1 pause
    exit /b %errorlevel%
  )
)

where deno >nul 2>nul && (
  echo [Ollama HUD] Rust binary not found; falling back to legacy Deno server...
  deno run --allow-net --allow-read --allow-run --allow-env --allow-sys=networkInterfaces --allow-write=.cockpit-key server.ts --open --lan
  if errorlevel 1 pause
  exit /b %errorlevel%
)

echo Neither ollama-hud.exe, Rust ^(cargo^), nor Deno was found.
echo   Option 1 ^(Recommended^): Download ollama-hud.exe from GitHub Releases
echo   Option 2: Install Rust ^(https://rustup.rs^) and run this script again
echo   Option 3: Install Deno ^(winget install DenoLand.Deno^)
pause
exit /b 1
