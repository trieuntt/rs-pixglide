<div align="center">

<img src="assets/viewra.png" alt="Viewra Logo" width="96" height="96">

# Viewra

**Ultra-lightweight native C++20 / Win32 / Direct2D 1.3 image viewer for Windows 10 & 11 — supporting 25 image formats (including HEIC, AVIF, JPEG XL, WebP, SVG & 10 Camera RAW formats) out of the box with zero OS codec extensions required.**

[![C++20](https://img.shields.io/badge/C%2B%2B-20-00599C.svg)](https://isocpp.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20(x64)-0078D6.svg)](https://www.microsoft.com/windows)
[![UI](https://img.shields.io/badge/UI-Direct2D%201.3%20Fluent%202-0067C0.svg)](docs/design-system.md)
[![Formats](https://img.shields.io/badge/Formats-25%20Image%20%26%20RAW-success.svg)](#supported-formats)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)

</div>

---

## Key Features

- **25 Formats Out of the Box:** Opens `.jpg`, `.jpeg`, `.jfif`, `.png`, `.webp` (static & animated), `.avif`, `.heic`, `.heif`, `.jxl` (static & animated), `.svg`, `.bmp`, `.tif`, `.tiff`, `.gif` (static & animated), `.ico`, and 10 Camera RAW formats (`.dng`, `.cr2`, `.cr3`, `.nef`, `.arw`, `.raf`, `.orf`, `.rw2`, `.pef`, `.srw`) — no paid Microsoft Store HEVC/HEIF/RAW extensions needed.
- **Zero-Jitter GPU Canvas (Direct3D11 / Direct2D 1.3):** Inertial log-space cursor-anchored zoom, smooth High-Quality Cubic resampling across all zoom levels (`10%–2000%`), O(1) GPU visual rotation, accurate ICC v2/v4 → sRGB color management (`lcms2`), and zero-file-lock animated playback.
- **Authentic Windows 11 Fluent 2 Interface:** Real-time OS Dark/Light sync + native DWM titlebar, 21 hand-crafted 5-size optical SVG icons (`16 / 20 / 24 / 32 / 48 px`), crisp pixel-aligned ClearType typography, collapsible InfoPanel with selectable EXIF metadata, and Per-Monitor V2 HiDPI support (`100%–200%`).
- **Instant Lossless Rotation & Built-in Editing:**
  - `R` / `Shift+R` rotates immediately on GPU and debounces atomic lossless disk save (`TurboJPEG` perfect DCT / EXIF orientation, lossless PNG/BMP/TIFF/WebP).
  - **Resize** (Lanczos3 resampling + aspect ratio lock + presets), **Crop** (8 drag handles + 11 aspect ratios), **Transform** (90° turns, Flip/Mirror, `-180°..+180°` angle slider with largest-inscribed auto-crop), and **Save As** (PNG, JPEG 4:4:4, WebP, BMP, TIFF, GIF, ICO).
- **Single-Process Multi-Window Architecture:** Opening multiple images from File Explorer coalesces into one lightweight process via Win32 Named Pipe IPC, sharing a single GPU device, thread pool, and `mimalloc` allocator.
- **Flexible Installation:** Dual-mode installer (Per-User without UAC admin, or All-Users with UAC), portable ZIP archive, and per-user HKCU File Associations / Explorer *"Open with"* management inside Settings.

---

## Quick Start

### Download Pre-built Release

Download from [GitHub Releases](https://github.com/trieuntt/viewra/releases/latest):

- **`Viewra-Setup-1.0.0.exe`** — Windows 10/11 installer (choose **Current User** without admin or **All Users** with admin on launch).
- **`Viewra-1.0.0-win64-portable.zip`** — Standalone portable folder (extract and run `Viewra.exe`, zero prerequisites).

### Build from Source

Requires **Windows 10/11 x64**, **Visual Studio 2022 Build Tools (`v143`)**, **CMake 3.25+**, **Ninja**, and **vcpkg** (manifest mode). Optional: **Inno Setup 7** for installer compilation.

```bat
:: Configure, compile Release, and run all 43 automated unit tests
build.bat msvc-release all

:: Stage standalone dist\Viewra\, run self-test, and build Inno Setup installer
stage_release.bat
```

---

## Supported Formats

| Category | Extensions | Decoder |
|---|---|---|
| **Standard Raster** | `.jpg`, `.jpeg`, `.jfif`, `.png`, `.bmp`, `.tif`, `.tiff`, `.gif` (animated), `.ico` | TurboJPEG SIMD / libspng / Windows WIC |
| **Next-Gen & Modern** | `.heic`, `.heif`, `.avif`, `.webp` (animated), `.jxl` (animated) | `libheif` (`libde265` + `dav1d`, delay-loaded), `libwebp`, `libjxl` |
| **Vector** | `.svg` | `LunaSVG` + `PlutoVG` |
| **Camera RAW** | `.dng`, `.cr2`, `.cr3`, `.nef`, `.arw`, `.raf`, `.orf`, `.rw2`, `.pef`, `.srw` | `LibRaw` |

---

## Keyboard Shortcuts

| Shortcut | Action | Shortcut | Action |
|---|---|---|---|
| `Left` / `Right` | Previous / Next image | `Ctrl+O` | Open image |
| `Home` / `End` | First / Last image in folder | `Ctrl+Shift+S` | Save As |
| `+` / `-` / Wheel | Zoom in / out | `Ctrl+R` | Resize image |
| `0` / `1` | Fit to window / 100% actual size | `Ctrl+K` | Crop image |
| `R` / `Shift+R` | Rotate 90° CW / CCW (lossless save) | `Ctrl+E` | Transform image |
| `Ctrl+C` / `Ctrl+V` | Copy / Paste image (or EXIF text) | `I` | Toggle Image Properties panel |
| `Delete` | Move to Recycle Bin | `F11` / `Esc` | Toggle Fullscreen / Close |
| `Ctrl+,` | Open Settings | | |

---

## Project Structure

```text
├── CMakeLists.txt               # CMake 3.25+ build (viewra_core, viewra_win32, viewra_ui, Viewra, viewra_tests)
├── CMakePresets.json            # msvc-debug & msvc-release vcpkg presets
├── vcpkg.json                   # Manifest dependencies
├── assets/                      # Multi-res viewra.ico, viewra.png, Win32 manifest & RC
├── docs/
│   ├── design-system.md         # Calibrated Windows 11 Fluent 2 UI/UX specification
│   └── icon-preview.html        # Interactive 105-SVG optical icon inspector
├── installer/
│   └── viewra.iss               # Inno Setup 7 dual-mode (Per-User / All-Users) script
├── src/
│   ├── core/                    # Headless codecs, EXIF, Lanczos3/crop/transform, camera & cache
│   ├── win32/                   # Settings, HKCU file associations, Named-Pipe IPC, Shell & DWM
│   ├── ui/                      # Direct3D11/Direct2D 1.3 Fluent 2 canvas, icons, widgets & dialogs
│   └── app/                     # Entry point & single-process multi-window coordinator
├── tests/                       # 43 GoogleTest automated tests (codecs, EXIF, ops, IPC, D2D UI)
├── build.bat                    # Configure, build & test helper
├── stage_release.bat            # Release bundle staging, self-test & installer packaging
└── THIRD_PARTY_LICENSES.txt     # Open-source notices (including LGPL dynamic DLL compliance)
```

---

## License & Third-Party Notices

Viewra's source code is licensed under the [MIT License](LICENSE).

Viewra dynamically links open-source codec libraries (including LGPL libraries `libheif`, `libde265`, and `LibRaw`) as separate DLLs so users can freely inspect or replace them. See [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt) for complete attributions and license texts.
