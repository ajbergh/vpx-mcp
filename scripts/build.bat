@echo off
setlocal

cd /d "%~dp0.."
if errorlevel 1 exit /b 1

cargo build --release --locked
set "BUILD_EXIT_CODE=%ERRORLEVEL%"
if not "%BUILD_EXIT_CODE%"=="0" exit /b %BUILD_EXIT_CODE%

echo Build succeeded: target\release\vpx-mcp.exe
exit /b 0
