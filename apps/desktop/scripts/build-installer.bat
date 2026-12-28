@echo off
setlocal
cd /d "%~dp0..\..\.." || exit /b 1

set "npm_config_cache=%CD%\.npm-cache"

where cargo >nul 2>nul
if errorlevel 1 (
    echo [ERROR] Rust stable and MSVC Build Tools are required.
    pause
    exit /b 1
)

where npm >nul 2>nul
if errorlevel 1 (
    echo [ERROR] Node.js and npm are required.
    pause
    exit /b 1
)

echo [1/2] Installing desktop dependencies...
call npm ci
if errorlevel 1 goto :failed

echo [2/2] Building the Windows NSIS installer and portable ZIP...
call npm run dist:installer
if errorlevel 1 goto :failed

echo.
echo Installer build completed successfully.
echo Output directory: release
pause
exit /b 0

:failed
echo.
echo Build failed. Review the output above.
pause
exit /b 1
