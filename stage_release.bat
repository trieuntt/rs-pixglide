@echo off
setlocal enabledelayedexpansion

set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"

set "SKIP_BUILD=0"
if /I "%~1"=="--no-build" set "SKIP_BUILD=1"

if "%SKIP_BUILD%"=="0" (
    echo [1/4] Building and testing Viewra [msvc-release]...
    call "%ROOT%\build.bat" msvc-release all
    if errorlevel 1 exit /b 1
) else (
    echo [1/4] Skipping build [--no-build]...
)

set "BUILD_DIR=%ROOT%\build\release"
set "DIST_DIR=%ROOT%\dist\Viewra"

echo [2/4] Staging standalone distribution into "%DIST_DIR%"...
if exist "%DIST_DIR%" rmdir /s /q "%DIST_DIR%"
mkdir "%DIST_DIR%" || exit /b 1

copy /Y "%BUILD_DIR%\Viewra.exe" "%DIST_DIR%\" >nul || exit /b 1
copy /Y "%ROOT%\THIRD_PARTY_LICENSES.txt" "%DIST_DIR%\" >nul || exit /b 1

for %%D in (
    heif.dll
    libde265.dll
    dav1d.dll
    libwebp.dll
    libwebpdemux.dll
    libwebpmux.dll
    libsharpyuv.dll
    lunasvg.dll
    plutovg.dll
    lcms2-2.dll
    turbojpeg.dll
    spng.dll
    jxl.dll
    jxl_cms.dll
    jxl_threads.dll
    brotlicommon.dll
    brotlidec.dll
    brotlienc.dll
    hwy.dll
    raw_r.dll
    libz.dll
    mimalloc.dll
    mimalloc-redirect.dll
) do (
    if not exist "%BUILD_DIR%\%%D" (
        echo ERROR: Missing codec DLL "%BUILD_DIR%\%%D"
        exit /b 1
    )
    copy /Y "%BUILD_DIR%\%%D" "%DIST_DIR%\" >nul || exit /b 1
)

rem Locate VC143 CRT redistributable DLLs (for zero-prerequisite execution on fresh Windows)
set "CRT_DIR="
for /d %%V in ("C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Redist\MSVC\14.*") do (
    if exist "%%V\x64\Microsoft.VC143.CRT\vcruntime140.dll" set "CRT_DIR=%%V\x64\Microsoft.VC143.CRT"
)
if not defined CRT_DIR (
    for /d %%V in ("C:\Program Files\Microsoft Visual Studio\2022\*\VC\Redist\MSVC\14.*") do (
        if exist "%%V\x64\Microsoft.VC143.CRT\vcruntime140.dll" set "CRT_DIR=%%V\x64\Microsoft.VC143.CRT"
    )
)

if defined CRT_DIR (
    echo Copying VC143 CRT redistributables from "!CRT_DIR!"...
    for %%C in (vcruntime140.dll vcruntime140_1.dll msvcp140.dll msvcp140_1.dll msvcp140_2.dll concrt140.dll) do (
        if exist "!CRT_DIR!\%%C" copy /Y "!CRT_DIR!\%%C" "%DIST_DIR%\" >nul
    )
) else (
    echo WARNING: VC143 CRT redist folder not found; target PCs will require VC++ 2022 Redistributable.
)

echo [3/4] Running self-test on staged "%DIST_DIR%\Viewra.exe"...
set "VIEWRA_SELF_TEST_OUT=%TEMP%\viewra_staged_selftest.txt"
if exist "%VIEWRA_SELF_TEST_OUT%" del /Q "%VIEWRA_SELF_TEST_OUT%"
"%DIST_DIR%\Viewra.exe"
if errorlevel 1 (
    echo ERROR: Staged Viewra.exe self-test failed!
    exit /b 1
)
type "%VIEWRA_SELF_TEST_OUT%"
echo.
if exist "%VIEWRA_SELF_TEST_OUT%" del /Q "%VIEWRA_SELF_TEST_OUT%"

echo [4/4] Compiling Inno Setup 7 installer...
set "ISCC=C:\Program Files\Inno Setup 7\ISCC.exe"
if not exist "%ISCC%" (
    echo WARNING: Inno Setup 7 not found at "%ISCC%". Skipping installer compilation.
    exit /b 0
)
"%ISCC%" "%ROOT%\installer\viewra.iss"
if errorlevel 1 exit /b 1

echo.
echo === Release packaging complete ===
dir "%DIST_DIR%"
echo.
dir "%ROOT%\dist\Viewra-Setup-*.exe"
endlocal
