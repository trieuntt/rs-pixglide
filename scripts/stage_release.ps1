param(
    [switch]$NoBuild,
    [switch]$Fast,
    [switch]$ExeOnly
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

$Profile = if ($Fast) { "release-fast" } else { "release" }

if (-not $NoBuild) {
    Write-Host "[1/4] Running $Profile build for rs-pixglide..."
    Push-Location $Root
    try {
        if ($Fast) {
            cargo build --profile release-fast --workspace
        } else {
            cargo build --release --workspace
        }
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
} else {
    Write-Host "[1/4] Skipping cargo build (-NoBuild)..."
}

$ExeSource = Join-Path $Root "target\$Profile\PixGlide.exe"
if (-not (Test-Path $ExeSource)) {
    throw "Missing release binary: $ExeSource"
}

$DistRoot = Join-Path $Root "dist"
$DistDir = Join-Path $DistRoot "PixGlide"

Write-Host "[2/4] Staging standalone distribution into $DistDir..."
if (-not $ExeOnly -and (Test-Path $DistDir)) {
    Remove-Item -Recurse -Force $DistDir
}
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
Copy-Item -Force $ExeSource (Join-Path $DistDir "PixGlide.exe")
Copy-Item -Force (Join-Path $Root "THIRD_PARTY_LICENSES.txt") (Join-Path $DistDir "THIRD_PARTY_LICENSES.txt")

Write-Host "[3/4] Running PIXGLIDE_SELF_TEST_OUT on staged PixGlide.exe..."
$SelfTestOut = Join-Path $env:TEMP "pixglide_rs_staged_selftest.txt"
if (Test-Path $SelfTestOut) {
    Remove-Item -Force $SelfTestOut
}
try {
    $env:PIXGLIDE_SELF_TEST_OUT = $SelfTestOut
    $proc = Start-Process -FilePath (Join-Path $DistDir "PixGlide.exe") -Wait -PassThru
    if ($proc.ExitCode -ne 0) {
        $msg = if (Test-Path $SelfTestOut) { Get-Content -Raw $SelfTestOut } else { "(no output)" }
        throw "Staged PixGlide.exe self-test failed (exit=$($proc.ExitCode)): $msg"
    }
    $SelfTestText = (Get-Content -Raw $SelfTestOut).Trim()
    Write-Host "Self-test result: $SelfTestText"
    if (-not $SelfTestText.StartsWith("OK:")) {
        throw "Unexpected self-test output: $SelfTestText"
    }
} finally {
    Remove-Item Env:\PIXGLIDE_SELF_TEST_OUT -ErrorAction SilentlyContinue
    Remove-Item -Force $SelfTestOut -ErrorAction SilentlyContinue
}

if ($ExeOnly) {
    Write-Host "Self-test passed."
    return
}

Get-ChildItem -Path $DistRoot -Filter "PixGlide-*-portable-*.zip" -ErrorAction SilentlyContinue | Remove-Item -Force

Write-Host "[4/4] Compiling Inno Setup 7 installer (if installed)..."
$Iscc = "C:\Program Files\Inno Setup 7\ISCC.exe"
if (Test-Path $Iscc) {
    & $Iscc (Join-Path $Root "installer\pixglide.iss")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} else {
    Write-Host "WARNING: Inno Setup 7 not found at $Iscc. Skipping installer compilation."
}

Write-Host ""
Write-Host "=== Release packaging complete ==="
Get-ChildItem $DistDir | Format-Table Name, Length, LastWriteTime
Get-ChildItem $DistRoot -File | Format-Table Name, Length, LastWriteTime
