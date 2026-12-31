@echo off
setlocal
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\stage_release.ps1" -ExeOnly
if errorlevel 1 (
    echo Build failed.
    pause
    exit /b 1
)
echo Built "%~dp0dist\PixGlide\PixGlide.exe"
