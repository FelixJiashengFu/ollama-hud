@echo off
setlocal
pushd "%~dp0"
call "%~dp0Start-Cockpit.cmd" --open --replay "%~dp0demo\demo.json"
set "HUD_EXIT=%ERRORLEVEL%"
popd
exit /b %HUD_EXIT%
