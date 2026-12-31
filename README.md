<div align="center">

<img src="assets/pixglide.png" alt="PixGlide Logo" width="96" height="96">

# PixGlide

**Ultra-lightweight native Rust / Win32 / Direct2D 1.3 image viewer for Windows 10 & 11 — single self-contained executable supporting 15 image formats (including AVIF, HEIC/HEIF, JPEG XL, WebP & SVG) with zero runtime DLL dependencies.**

[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-DEA584.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20(x64)-0078D6.svg)](https://www.microsoft.com/windows)
[![UI](https://img.shields.io/badge/UI-Direct2D%201.3%20Fluent%202-0067C0.svg)](DESIGN.md)
[![Formats](https://img.shields.io/badge/Formats-15%20Image%20Formats-success.svg)](#supported-formats)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)

</div>

---

## Key Features

- **15 Image Formats Out of the Box:** Opens `.jpg`, `.jpeg`, `.jfif`, `.png`, `.webp` (static & animated), `.avif`, `.heic`, `.heif`, `.jxl` (static & animated), `.svg`, `.bmp`, `.tif`, `.tiff`, `.gif` (static & animated), and `.ico`.
- **Single Self-Contained Native Binary:** Rewritten in Rust (Edition 2024) with statically linked decoders (`zune-jpeg`, `av1oxide`, `jxl-oxide`, `resvg`, `moxcms`, `image-webp`, `png`, `gif`, `tiff`, `ico`) and `mimalloc` — zero external runtime or codec DLLs required (with optional dynamic `heif.dll` / Windows WIC fallback for HEIC/HEIF).
- **Zero-Jitter GPU Canvas (Direct3D11 / Direct2D 1.3):** Inertial log-space cursor-anchored zoom, smooth High-Quality Cubic resampling (`10%–2000%`), O(1) GPU visual rotation, accurate ICC v2/v4 → sRGB color management (`moxcms`), backdrop cycling (`B`), and zero-file-lock animated playback.
- **Authentic Windows 11 Fluent 2 Interface:** Real-time OS Dark/Light sync + native DWM titlebar, crisp pixel-aligned ClearType typography, **Command Palette** (`Ctrl+K`) to fuzzy-search commands and folder images, collapsible **Filmstrip Drawer** (`G`), **InfoPanel** (`I`) with selectable EXIF metadata, and Per-Monitor V2 HiDPI support.
- **Inline Editing & Lossless Auto-Save:**
  - `Ctrl+,` / `Ctrl+.` (or `R` / `Shift+R`) rotates immediately on GPU with debounced atomic disk save.
  - **Inline Crop (`C`)** directly on the canvas with aspect-ratio presets, **Inline Straighten & Transform (`T`)** with `-180°..+180°` angle slider & flip/mirror, **Resize (`Ctrl+R`)** with Lanczos3 resampling, and **Save As (`Ctrl+S`)**.
- **Single-Process Multi-Window Architecture:** Opening multiple images from File Explorer coalesces into one lightweight process via Win32 Named Pipe IPC, sharing a single GPU device and `mimalloc` allocator.
- **Dual-Mode Installer:** Choose **Current User** (no UAC admin) or **All Users** (requests UAC only when selected), with Windows File Associations & Explorer *"Open with"* integration for all 15 formats.

---

## Windows integration

In **Settings → Integration**, turn on **Show PixGlide in Open with** to register all supported image types for your account. **Open Default Apps** opens Windows Settings so you can choose which types to open by default. Windows controls the default viewer.

Setup offers one registration checkbox and an optional **Open Windows Default Apps** action on the final page. An all-users registration is managed by the installer. Each user chooses their own defaults.

## Quick Start

PixGlide stores its own preferences under `HKCU\Software\PixGlide\Settings`. Build from the [rs-pixglide repository](https://github.com/trieuntt/rs-pixglide) to create the standalone app or installer.

### Build from Source

Requires **Windows 10/11 x64** and **Rust 1.89+** (`x86_64-pc-windows-msvc`). Optional: **Inno Setup 7** (`ISCC.exe`) for installer compilation.

```powershell
# Run automated tests across all 4 crates
cargo test --workspace

# Build and self-test dist\PixGlide\PixGlide.exe
.\build.cmd

# Build optimized Release binary, run self-test, and compile Inno Setup 7 installer
powershell -ExecutionPolicy Bypass -File scripts\stage_release.ps1
```

---

## Supported Formats

| Category | Extensions | Decoder |
|---|---|---|
| **Standard Raster** | `.jpg`, `.jpeg`, `.jfif`, `.png`, `.bmp`, `.tif`, `.tiff`, `.gif` (animated), `.ico` | `zune-jpeg`, `png`, `tiff`, `gif`, `ico`, `image` (BMP) |
| **Next-Gen & Modern** | `.avif`, `.webp` (animated), `.jxl` (animated), `.heic`, `.heif` | `av1oxide`, `image-webp`, `jxl-oxide`, dynamic `heif.dll` / Windows WIC |
| **Vector** | `.svg` | `resvg` |
| **Color Management** | ICC v2 / v4 → sRGB | `moxcms` |

---

## Keyboard Shortcuts

| Shortcut | Action | Shortcut | Action |
|---|---|---|---|
| `Left` / `Right` | Previous / Next image | `Ctrl+K` | Open Command Palette |
| `Home` / `End` | First / Last image in folder | `Ctrl+O` | Open image |
| `+` / `-` / Wheel | Zoom in / out | `Ctrl+S` | Save As |
| `0` / `1` | Fit to window / 100% actual size | `C` | Inline Crop |
| `Ctrl+,` / `Ctrl+.` | Rotate 90° CCW / CW | `T` | Inline Straighten & Transform |
| `G` | Toggle Filmstrip drawer | `Ctrl+R` | Resize image |
| `B` | Cycle canvas backdrop | `I` | Toggle Image Properties panel |
| `Ctrl+C` / `Ctrl+Shift+C` | Copy image / Copy file path | `F11` / `Esc` | Toggle Fullscreen / Close |
| `Delete` | Move to Recycle Bin | | |

---

## Workspace Structure

```text
├── Cargo.toml                     # 4-crate Rust workspace (LTO release profile)
├── assets/                        # Multi-res pixglide.ico, pixglide.png, Win32 manifest & RC
├── crates/
│   ├── pixglide-core/               # Headless codecs, EXIF, ICC color, Lanczos3/crop/transform, cache
│   ├── pixglide-win32/              # Settings (HKCU), File Associations, Named-Pipe IPC, Shell & DWM
│   ├── pixglide-ui/                 # Direct3D11/Direct2D 1.3 Fluent 2 canvas, Command Palette, Filmstrip, inline edit
│   └── pixglide-app/                # Entry point & single-process multi-window coordinator
├── installer/
│   └── pixglide.iss                 # Inno Setup 7 dual-mode (Per-User / All-Users) script
├── scripts/
│   └── stage_release.ps1          # Release build, self-test & Inno Setup 7 packaging
└── THIRD_PARTY_LICENSES.txt       # Open-source crate license attributions
```

---

## License & Third-Party Notices

The PixGlide source code is licensed under the [MIT License](LICENSE).

See [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt) for complete third-party crate attributions and license texts.
