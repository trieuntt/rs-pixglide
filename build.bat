@echo off
setlocal enabledelayedexpansion
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul
if errorlevel 1 exit /b 1
set "PATH=C:\Program Files\CMake\bin;%LOCALAPPDATA%\Microsoft\WinGet\Links;C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja;!PATH!"

set "PRESET=%~1"
if "%PRESET%"=="" set "PRESET=msvc-release"
set "ACTION=%~2"
if "%ACTION%"=="" set "ACTION=all"

cd /d "%~dp0"
if "%ACTION%"=="configure" (
    cmake --preset %PRESET%
    exit /b !errorlevel!
)
if "%ACTION%"=="build" (
    cmake --build --preset %PRESET%
    exit /b !errorlevel!
)
if "%ACTION%"=="test" (
    ctest --preset %PRESET% --output-on-failure
    exit /b !errorlevel!
)
cmake --preset %PRESET% && cmake --build --preset %PRESET% && ctest --preset %PRESET% --output-on-failure
exit /b !errorlevel!
