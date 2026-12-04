# Handoff — Viewra-rs Complete (Waves 1–4 & Final Release)

## Final Status
- **Phase:** **ALL 4 WAVES COMPLETE (`2026-12-02`)** — Final release executable, portable archive, and Inno Setup 7 installer built and verified.
- **Reference C++ Repo (Strictly Unmodified):** `D:\Project\Viewra project`
- **Target Rust Workspace:** `D:\Project\Viewra-rs`
- **Toolchain:** `rustc 1.100.1`, `cargo 1.100.1` (`x86_64-pc-windows-msvc`), Inno Setup 7 (`ISCC.exe`)
- **Completed Units:** **28 / 28** (see [MAP.md](MAP.md))

## Quality Gate Verification
- `cargo fmt --all -- --check`: **PASS**
- `cargo clippy --workspace --all-targets -- -D warnings`: **PASS** (`0` warnings)
- `cargo test --workspace`: **PASS** (**52 / 52 tests**)
  - `viewra-core`: 23 unit tests + 14 parity integration tests = **37 passed**
  - `viewra-win32`: 2 unit tests + 5 parity integration tests = **7 passed**
  - `viewra-ui`: 7 Direct2D/Win32 UI parity integration tests = **7 passed**
  - `viewra-app`: 1 codec/smoke parity integration test = **1 passed**
- Runtime `unwrap()` / `expect()` / `panic!()` audit across `crates/*/src/**/*.rs`: **0 hits**
- Staged release self-test (`VIEWRA_SELF_TEST_OUT` on `dist\Viewra\Viewra.exe`): **PASS**
  - Output: `OK: Image Loader + AVIF + HEIF + JXL + SVG + moxcms + zune-jpeg + mimalloc ready`

## Final Release Artifacts (15 Image Formats — Camera RAW Removed)
- **Release Binary (Cargo):** `D:\Project\Viewra-rs\target\release\Viewra.exe` (`18,867,712` bytes / ~17.99 MB)
- **Staged Standalone Distribution:** `D:\Project\Viewra-rs\dist\Viewra\Viewra.exe` (+ `THIRD_PARTY_LICENSES.txt`)
  - Pure native x64 GUI executable (`#![windows_subsystem = "windows"]`), embedded app icon (`IDI_APP_ICON = 101`), PerMonitorV2 manifest, `VS_VERSION_INFO` 1.0.0.0, statically linked `mimalloc` allocator, zero external codec/CRT DLLs required.
- **Portable Archive:** `D:\Project\Viewra-rs\dist\Viewra-1.0.0-portable-x64.zip` (`7,313,041` bytes / ~6.97 MB)
- **Inno Setup 7 Installer:** `D:\Project\Viewra-rs\dist\Viewra-Setup-1.0.0.exe` (`7,565,336` bytes / ~7.21 MB)
  - Shared `AppId={{8D4F6C2A-9B3E-4E71-A2C5-6E1F8A3B9D40}}` (in-place upgrade compatible with C++ Viewra), interactive Per-User / All-Users mode, all 15 image format associations.

## Rebuild & Restage Command
```powershell
powershell -ExecutionPolicy Bypass -File "D:\Project\Viewra-rs\scripts\stage_release.ps1"
```
