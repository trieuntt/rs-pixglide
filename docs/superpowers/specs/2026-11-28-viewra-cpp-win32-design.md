# Viewra C++20 / Win32 — Architectural Design Document

**Date:** 2026-11-28  
**Target Directory:** `C:\Users\Ngo Trieu\.gemini\antigravity\scratch\Viewra project`  
**Reference Specifications:** `C:\Users\Ngo Trieu\.gemini\antigravity\scratch\pyture viewer\docs\cpp-win32-spec\` (`README.md`, `01-functions-and-behaviors.md`, `02-layout-and-windows.md`, `03-icons-svg.md`, `04-design-system-colors.md`)  
**Status:** Approved (Builder Check Resolved & Confirmed by User)

---

## 1. Intent & Why

Viewra is an ultra-lightweight native Windows 10/11 desktop image viewer originally built in Python + PySide6. The primary motivation for rebuilding Viewra from scratch in **pure C++20 + Win32** is twofold:

1. **Out-of-the-box `.heic` / `.heif` / `.avif` / `.webp` viewing on every Windows PC:** Windows Photos cannot open `.heic` images without paid/separately installed Microsoft HEVC Store extensions. Viewra must decode all 14 supported image formats — especially `.heic`, `.heif`, `.avif`, and static/animated `.webp` — completely self-contained with zero OS codec dependencies.
2. **True native lightweight performance:** Eliminate the ~60–120 MB Python/Qt6/Nuitka footprint and ~300–700 ms cold startup time in favor of a lean native `Viewra.exe` (~2–3 MB) paired with delay-loaded LGPL-compliant codec DLLs (`heif.dll`, `libde265.dll`, `dav1d.dll` — loaded on demand only when opening `.heic`/`.heif`/`.avif`), `<50 ms` cold start, `~15–30 MB` base RAM, and effortless multi-window viewing (10–20 open image windows sharing one process and one GPU device).

This rewrite intentionally redesigns the internal architecture, concurrency model, codec pipeline, and rendering engine to be idiomatic C++20 + Win32 rather than a literal line-by-line port of Qt abstractions.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- **Guaranteed 14-format support:** `.jpg`, `.jpeg`, `.jfif`, `.png`, `.webp` (static & animated), `.avif`, `.svg`, `.bmp`, `.tif`, `.tiff`, `.gif` (static & animated), `.ico`, `.heic`, `.heif`.
- **Single-process multi-window architecture:** Opening 10–20 images from Explorer coalesces into one process via Win32 Named Pipe IPC with reliable foreground activation, sharing one D3D11/D2D1 GPU device, one thread pool, and one settings/theme controller.
- **Zero-jitter 120–144Hz GPU image canvas:** Log-space inertial zoom anchored to cursor/center, sub-pixel panning, GPU high-quality downscaling + nearest-neighbor pixel-sharp mode at `>= 400%`, and in-memory animation playback with zero disk file locks.
- **Complete feature parity:** Instant visual rotation with 500 ms debounced atomic lossless disk auto-save (JPEG EXIF-only, lossless PNG/BMP/TIFF/WebP), Save As, Resize (Lanczos3), Interactive Crop (8 handles, 11 aspect ratios), Transform (90° turns, screen-space Flip/Mirror, `-180°..+180°` angle slider with largest inscribed auto-crop & 9×9/3×3 guides), InfoPanel with selectable EXIF text, Clipboard copy/paste (files & bitmaps), Recycle Bin delete, Explorer reveal, Fullscreen (`F11`), 23 keyboard shortcuts, live-apply Settings, and HKCU per-user File Association / Open-with integration.
- **Authentic Windows 11 Fluent 2 UI (UI UX Pro Max verified):** Exact 30 Dark & Light color tokens, `Segoe UI Variable Text`, 19 crisp SVG line icons + 4 control glyphs + multi-size `.ico`, real-time OS theme sync + DWM titlebar (`DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_CAPTION_COLOR`, `DWMWA_TEXT_COLOR`), smooth 150 ms state transitions (respecting `SPI_GETCLIENTAREAANIMATION` reduced-motion), visible 2 px keyboard focus rings, and full per-monitor V2 HiDPI support (100%–200%).
- **Drop-in upgrade compatibility:** Preserve `AppUserModelID` (`Viewra.DesktopImageViewer.1`), base/per-format `ProgID` (`Viewra.Image.<ext>`), Settings Registry path (`HKCU\Software\Viewra\Viewra`), Named Pipe naming (`Viewra_IPC_<safe_user>`), and Inno Setup 7 `AppId` (`{8D4F6C2A-9B3E-4E71-A2C5-6E1F8A3B9D40}`).

### Non-Goals
- Cross-platform support (Windows 10 1903+ / Windows 11 x64 only).
- Tabbed multi-image interface inside a single window (single-process multi-window is the intentional UX).
- Non-destructive layer editing, drawing/annotation tools, color grading, or camera RAW (`.cr2`/`.nef`/`.arw`) decoding.
- Encoding/saving to `.heic`/`.heif`/`.avif` (decode-only via `libheif`; Save As outputs the 7 spec formats `PNG, JPEG, WebP, BMP, TIFF, GIF, ICO`, avoiding `x265` GPL-2.0 and +10–15 MB bloat).
- Full COM Windows UI Automation (`IRawElementProviderSimple`) screen-reader tree for custom Direct2D widgets *(builder call: full visual + keyboard Tab/Shift+Tab/Enter/Esc/23 shortcuts + 2 px focus rings are implemented; COM UIA is out of scope for v1)*.
- Auto-updater, telemetry, or network access.

### Anti-Goals (Failure Conditions)
- Depending on Microsoft Store HEIF/HEVC/AV1 extensions to open `.heic`/`.avif` files.
- Shipping heavy GUI frameworks or runtimes (Qt, WebView2, .NET, Python, or VC++ Redistributable installer requirements). Only the minimal native codec DLLs accompany `Viewra.exe`, and `heif.dll` is `/DELAYLOAD`ed so non-HEIF launches never map it.
- Re-encoding JPEG pixels or stripping EXIF tags on `R` / `Shift+R` rotation.
- Holding an open disk file handle during animated GIF/WebP playback (blocking delete/rename).
- White-flash on dark-mode window creation or child-control flicker during window resize.
- Crashing or leaking memory on truncated, malformed, or hostile image files.

---

## 3. Constraints

- **Platform:** Windows 10 (build 18362+) & Windows 11, x64 (`x86_64`), Per-Monitor V2 DPI Aware.
- **Language & Toolchain:** C++20, MSVC 2022 (`v143`), CMake 3.25+, Ninja, `vcpkg` manifest mode (`x64-windows` triplet with delay-loaded `heif.dll` for LGPL-3.0 compliance + automatic DLL copy to build/dist folder), Inno Setup 7 (`ISCC.exe`).
- **Compiler Hygiene:** `/W4 /permissive- /utf-8 /EHsc` with RAII (`Microsoft::WRL::ComPtr`, custom unique handles for `HANDLE`, `HKEY`, `HICON`, `HBRUSH`). Zero raw owning `new`/`delete`.
- **Distribution Deliverable:** `dist/Viewra/Viewra.exe` (~2–3 MB) + accompanying native codec DLLs (`heif.dll`, `libde265.dll`, `dav1d.dll`, `libwebp*.dll`, `lunasvg.dll` as produced by `vcpkg`) + VC++ runtime DLLs bundled or UCRT-linked, packaged cleanly into `Viewra-Setup-1.0.0.exe` via Inno Setup 7.
- **Backward-Compatible Registry Settings:** Must read/write `HKCU\Software\Viewra\Viewra` using the exact subkey/value names from the spec (`appearance\theme`, `window\remember_state`, `window\geometry`, `interaction\wheel_action`, `navigation\loop`, `behavior\confirm_delete`, `session\last_directory`). Because legacy Python stored a Qt `QByteArray` in `window\geometry`, C++ tags its binary `WINDOWPLACEMENT` payload with a 4-byte magic header (`"VRW1"`) and cleanly ignores/replaces untagged legacy blobs.

---

## 4. Approaches Considered

### 4.1 Codec Strategy
1. **Pure Windows API (WIC + Direct2D SVG, zero external libs):** Smallest binary (~1–2 MB), but fails the user's primary goal because Windows WIC requires Microsoft Store HEVC/HEIF extensions to open `.heic` files. *Rejected.*
2. **Hybrid Native + Modular Codec DLLs with `/DELAYLOAD:heif.dll` (Selected):**
   - `libheif` (decode-only: `"default-features": false`, features `["hevc", "av1"]` / `libde265` + `dav1d`) dynamically linked & **delay-loaded (`/DELAYLOAD:heif.dll`)** for LGPL-3.0 compliance and zero cold-start/RAM cost when opening JPG/PNG/WebP. Guarantees `.heic`/`.heif`/`.avif` decoding on any Windows PC without Microsoft Store extensions.
   - `libwebp` (`webp`, `webpdemux`, `webpmux`) guarantees full static + animated `.webp` decode, lossless WebP rotation save, and quality=92 WebP Save As.
   - `lunasvg` (MIT, lightweight CPU SVG engine) inside `viewra_core` renders arbitrary user `.svg` files with full CSS `<style>` and `<text>` fidelity while keeping `viewra_core` 100% headless and GPU-free *(builder call)*.
   - Windows **WIC** (`IWICImagingFactory2`) handles JPEG, PNG, BMP, TIFF, static/animated GIF, ICO, and ICC-to-sRGB color conversion (`IWICColorTransform`).
   - Direct2D **`ID2D1DeviceContext5::CreateSvgDocument`** strictly inside `viewra_ui` renders the 19 embedded UI line icons + 4 control glyphs on GPU.
   - Pure-C++ EXIF parser + lossless JPEG `APP1` patcher avoids heavy metadata libraries while preserving all EXIF tags cleanly.

### 4.2 UI & Rendering Architecture
1. **Unified Direct2D 1.3 / DirectWrite UI + Native Win32 Chrome & Dialogs (Selected):**
   - All main workspace UI (`ImageCanvas`, `BottomToolbar`, `InfoPanel`, `EmptyOverlay`, `LoadingSpinner`, `ToastPill`), interactive edit canvases (`CropCanvas`, `TransformCanvas`, `FlatAngleSlider`), dialogs (`SettingsDialog`, `ResizeDialog`, `CropDialog`, `TransformDialog`, `NoticeDialog`, `ConfirmDialog`), and layered popups (`EditMenu`, `ComboPopup`, `FluentToolTip`) render through one unified **Direct2D 1.3 + DirectWrite + `ID2D1SvgDocument`** mini Fluent 2 toolkit.
   - Native Win32 is used strictly where OS integration excels: native DWM Titlebar, `IFileOpenDialog` / `IFileSaveDialog`, `IFileOperation` Recycle Bin, and 3 flat-styled native `EDIT` controls inside `ResizeDialog` (wrapped in Direct2D rounded focus borders so numeric input gets native caret, clipboard, and selection for free).
   - *Tradeoff:* Requires building and testing a focused ~1,000–1,400 LOC internal Fluent 2 widget/layout layer, in exchange for zero resize flicker, zero `uxtheme`/`WM_CTLCOLOR*` hacks, exact Fluent 2 Dark/Light fidelity, 120–144Hz GPU smoothness, and clean per-monitor HiDPI.
2. **Direct2D Canvas + Win32 Common Controls Owner-Drawn (`BUTTON`, `COMBOBOX`, `TAB`, `LISTVIEW`):**
   - *Rejected:* Prone to child-HWND resize flicker, ugly dark-mode scrollbar/dropdown corner artifacts, and fragile fractional HiDPI behavior.

---

## 5. System Architecture & Component Design

### 5.1 Project Directory & CMake Target Structure
Located at `C:\Users\Ngo Trieu\.gemini\antigravity\scratch\Viewra project`:

```text
Viewra project/
├── CMakeLists.txt
├── CMakePresets.json              # msvc-debug, msvc-release (vcpkg x64-windows)
├── vcpkg.json                     # libheif (decode-only: libde265 + dav1d), libwebp, lunasvg, gtest
├── assets/
│   ├── viewra.ico                 # Multi-res 16..256px (copied from reference project)
│   ├── viewra.rc                  # Embeds IDI_APP_ICON + VERSIONINFO
│   └── viewra.manifest            # Per-Monitor V2 DPI Aware + Win10/11 compatibility
├── installer/
│   └── viewra.iss                 # Inno Setup 7 script (same AppId, packages dist/Viewra/*)
├── src/
│   ├── core/                      # Static lib: viewra_core (headless, 100% unit-testable)
│   │   ├── types.hpp              # ImageBuffer (BGRA/BGRX), ImageMetadata, LoadedImage, SupportedExtensions
│   │   ├── natural_sort.hpp/.cpp  # Explorer StrCmpLogicalW directory scanner
│   │   ├── exif.hpp/.cpp          # TIFF/EXIF IFD0+0x8769 reader + orientation math + JPEG lossless APP1 patcher
│   │   ├── image_ops.hpp/.cpp     # Lanczos3 resize, pixel crop, 90°/flip transpose, rotated_bounding_size, free-angle transform
│   │   ├── codec_wic.hpp/.cpp     # WIC decode/encode (JPG/PNG/BMP/TIF/GIF/ICO) + ICC->sRGB + GIF animation frames
│   │   ├── codec_heif.hpp/.cpp    # libheif decode (HEIC/HEIF/AVIF, delay-loaded heif.dll) + ICC + EXIF extraction
│   │   ├── codec_webp.hpp/.cpp    # libwebp decode (static + animated demux) + lossless/lossy encode + ICC/EXIF mux
│   │   ├── codec_svg.hpp/.cpp     # Headless lunasvg CPU SVG rasterizer (1024..4096 clamp) for .svg files
│   │   ├── image_loader.hpp/.cpp  # Unified magic-byte dispatcher, atomic save, lossless rotation save, can_overwrite_in_place
│   │   ├── image_cache.hpp/.cpp   # Single-image async loader (Win32 Threadpool, generation cancel) + 500ms debounced rotation saver
│   │   └── camera.hpp/.cpp        # Pure math camera engine: fit scale, log-space inertial zoom, pan clamp, viewport clipping
│   ├── win32/                     # Static lib: viewra_win32 (Windows OS integration)
│   │   ├── win_utils.hpp/.cpp     # UTF-8<->UTF-16, RAII handles, Windows build version, atomic MoveFileExW helpers
│   │   ├── settings.hpp/.cpp      # HKCU\Software\Viewra\Viewra persistence + live change callbacks
│   │   ├── file_assoc.hpp/.cpp    # HKCU per-format ProgId, Capabilities, OpenWith, UserChoice detection, SHChangeNotify
│   │   ├── ipc.hpp/.cpp           # Named Pipe server/client (current-user DACL), primary election mutex, AllowSetForegroundWindow
│   │   ├── shell_ops.hpp/.cpp     # IFileOperation Recycle Bin, Explorer /select, IFileOpenDialog/IFileSaveDialog, Clipboard
│   │   └── dwm_theme.hpp/.cpp     # AppsUseLightTheme detection, DwmSetWindowAttribute (Win10+Win11), SPI reduced-motion query
│   ├── ui/                        # Static lib: viewra_ui (Direct3D11/Direct2D 1.3 + Fluent 2)
│   │   ├── theme.hpp/.cpp         # Exact 30 Dark/Light tokens (D2D1_COLOR_F + COLORREF), ThemeManager, live WM_SETTINGCHANGE
│   │   ├── icons.hpp/.cpp         # Embedded 19 UI SVG strings + 4 control SVGs + ID2D1SvgDocument renderer/cache
│   │   ├── render_context.hpp/.cpp# Shared ID3D11Device + ID2D1Device5 + IDWriteFactory3 + device-lost handling
│   │   ├── fluent_widgets.hpp/.cpp# Mini Fluent 2 toolkit: Button, IconButton, PresetChip, Checkbox, ComboBox, TabBar, ScrollArea, Card, FlatAngleSlider, FocusRing, 150ms hover transitions
│   │   ├── layered_popup.hpp/.cpp # WS_EX_LAYERED UpdateLayeredWindow base -> EditMenu, ComboPopup, FluentToolTip
│   │   ├── image_canvas.hpp/.cpp  # GPU D2D1 image renderer, high-quality scaling / nearest >=400%, animated GIF/WebP player, pointer/wheel/pan/drop
│   │   ├── info_panel.hpp/.cpp    # 284px collapsible panel, lazy rebuild, selectable DirectWrite text + Ctrl+C copy
│   │   ├── main_window.hpp/.cpp   # DXGI Flip-Model MainWindow, 42px responsive BottomToolbar, EmptyOverlay, LoadingSpinner, ToastPill, 23 shortcuts, Fullscreen
│   │   ├── settings_dialog.hpp/.cpp# Modal 2-tab SettingsDialog (General + Integration 3-col table) + NoticeDialog + ConfirmDialog
│   │   └── edit_dialogs.hpp/.cpp  # ResizeDialog (with 3 flat native EDIT controls), CropDialog (GPU CropCanvas), TransformDialog (GPU TransformCanvas)
│   └── app/                       # Executable: Viewra.exe (WinMain subsystem:WINDOWS)
│       ├── window_coordinator.hpp/.cpp # Single-process multi-window host, lone-empty-window reuse, IPC dispatch, clean shutdown
│       └── main.cpp               # wWinMain, VIEWRA_SELF_TEST_OUT, primary election, AppUserModelID, COM STA init, message loop
└── tests/                         # Executable: viewra_tests (GoogleTest)
    ├── test_exif_and_jpeg.cpp
    ├── test_image_ops.cpp
    ├── test_codecs_and_loader.cpp
    ├── test_camera_zoom.cpp
    ├── test_image_cache.cpp
    ├── test_settings_and_assoc.cpp
    └── test_ipc.cpp
```

### 5.2 Core Data Model & Memory Ownership
- **Decoded Pixel Representation (`ImageBuffer`):**
  - Stored as contiguous 32-bit `PBGRA8888` (premultiplied alpha, ready for direct zero-conversion upload to `ID2D1Bitmap1` with `DXGI_FORMAT_B8G8R8A8_UNORM` + `D2D1_ALPHA_MODE_PREMULTIPLIED`) alongside `bool has_alpha` (when `false`, alpha is `0xFF` and `D2D1_ALPHA_MODE_IGNORE` is used for fastest blending).
  - Unpremultiplied conversion happens only on the rare path of encoding to disk (Save As / Edit Save).
- **Single-Copy RAM Discipline:**
  - `ImageCacheManager` holds **zero** neighbor cache. Once a decoded `LoadedImage` is uploaded to `ImageCanvas`'s GPU `ID2D1Bitmap1`, the CPU pixel buffer is released unless an edit dialog or Clipboard Copy is invoked (in which case CPU pixels are read back or kept only while needed; note: for `Save As` / `Crop` / `Resize` / `Transform` / `Copy`, keeping either a single staging copy OR reading back via `ID2D1Bitmap1::Map` on a `D2D1_BITMAP_OPTIONS_CPU_READ` staging texture avoids permanent 2× RAM!).
  - **Decision (Builder Call):** Use a GPU `ID2D1Bitmap1` for display + read back via a temporary `D2D1_BITMAP_OPTIONS_CPU_READ` staging bitmap on demand for Copy/SaveAs/Edit — keeping idle RAM strictly 1× image size, matching Viewra's zero-duplicate-RAM principle.
- **Animated GIF / WebP Playback:**
  - Raw file bytes are read completely into a `std::vector<uint8_t>` in RAM on the worker thread, closing the disk handle immediately (zero disk file lock!).
  - Frames are decoded on demand (streaming) if `frame_count * w * h * 4 > 32 MB`, or cached in memory if `<= 32 MB`. Per-frame disposal methods and frame delays (clamping `<= 10 ms` GIF delays to `100 ms` per browser/Qt convention) are respected.

### 5.3 Format Routing & Save Pipeline
- **Magic-Byte First Detection:** Inspect the first 16 bytes before falling back to extension:
  - `ftyp` box (`heic`/`heix`/`hevc`/`mif1`/`msf1`/`avif`/`avis`) → `codec_heif`
  - `RIFF....WEBP` → `codec_webp`
  - `<svg` / `<?xml` (with `.svg` extension) → `codec_svg`
  - JPEG (`FF D8 FF`), PNG (`89 50 4E 47`), GIF (`GIF87a`/`GIF89a`), BMP (`BM`), TIFF (`II*\0`/`MM\0*`), ICO (`00 00 01 00`) → `codec_wic` (with fallback to extension).
- **ICC Color Management:**
  - Every decoder extracts embedded ICC profile bytes (`std::vector<uint8_t>`).
  - If present and not already sRGB, `apply_icc_to_srgb` runs on the worker thread using WIC `IWICColorTransform` from the embedded `IWICColorContext` to standard `sRGB` (`WICColorContextExifColorSpace = 1`).
- **EXIF Auto-Orientation:**
  - Applied during decode only when Orientation `∈ {2..8}` (zero copy when `1` or absent).
- **Lossless Rotation Auto-Save (`save_rotation_lossless`):**
  - `.jpg`/`.jpeg`/`.jfif`: `patch_jpeg_exif_orientation` updates ONLY Tag `0x0112` in `APP1` (or inserts a valid minimal `APP1` right after `SOI`), atomic swap via temp file `.viewra_rot_*` + `MoveFileExW`.
  - `.png`/`.bmp`/`.tif`/`.tiff`/static `.webp`: lossless pixel transpose preserving ICC & EXIF (Orientation reset to `1`), WebP encoded with `WebPEncodeLosslessBGRA`.
  - `.svg`, `.ico`, `.heic`, `.heif`, `.avif`, animated GIF/WebP, or read-only files: skip disk write safely and emit the exact spec toast message.
- **Atomic Save As / Overwrite (`save_image_to_path`):**
  - Supports the 7 spec output formats: `.png`, `.jpg`/`.jpeg`/`.jfif` (`quality=92`, `4:4:4` subsampling via WIC `JpegYCrCbSubsamplingOption = WICJpegYCrCbSubsampling444`, alpha flattened onto `#FFFFFF`), `.webp` (`quality=92`, `method=4` via `libwebp` + EXIF/ICC muxing), `.bmp` (alpha flattened onto `#FFFFFF`), `.tif`/`.tiff` (DEFLATE), `.gif`, `.ico` (Lanczos3 downscale to max 256 px if larger). Attempting to save as `.heic`/`.heif`/`.avif` returns a clean error `"Unsupported output format: <ext>"`.
  - Preserves source EXIF (Orientation normalized to `1`) and preserves source ICC only if source ICC is already sRGB (preventing double-tagging).

### 5.4 Threading & Synchronization Model
- **UI Thread (Single COM STA Thread):** Owns all `HWND`s, `WindowCoordinator`, `ThemeManager`, `SettingsManager`, DXGI SwapChains, and `ID2D1DeviceContext5` per window. Never performs synchronous disk decode or heavy resampling on the UI thread (except fast explicit modal commits where UI waits with wait cursor/disabled button, or worker + completion message).
- **Worker Thread Pool (Win32 Threadpool, `min(4, max(2, cpu_count))` threads, MTA COM per worker for WIC):**
  - Executes `load_image_sync` and `save_rotation_lossless`.
  - Posts completed results back to the owning `MainWindow` via `PostMessageW(hwnd, WM_APP_IMAGE_LOADED / WM_APP_ROTATION_SAVED, ...)` passing heap-allocated result structs owned by `std::unique_ptr` (reclaimed on `WM_DESTROY` if window closes mid-flight).
- **IPC Listener Thread:** Blocking/overlapped `ConnectNamedPipe` loop; parses UTF-8 NDJSON line, writes `"OK\n"` immediately, flushes, disconnects client, and posts `WM_APP_IPC_OPEN` to the coordinator's message-only `HWND_MESSAGE` window.

### 5.5 UI UX Pro Max Enhancements Integrated into Fluent 2 Direct2D Toolkit
- **Zero-Emoji Rule:** All 19 UI icons + 4 control glyphs rendered strictly from embedded SVG via `ID2D1DeviceContext5::CreateSvgDocument`.
- **Smooth Micro-Transitions:** Hover/press/checked background interpolations animate smoothly over `150 ms` ease-out — automatically snapping to `0 ms` when Windows `SPI_GETCLIENTAREAANIMATION` is disabled (`prefers-reduced-motion`).
- **Visible Keyboard Focus Rings:** Every interactive widget (`Button`, `Checkbox`, `ComboBox`, `Tab`, `Slider`, `PresetChip`) renders a crisp `2 px` `accent` focus ring when focused via keyboard (`Tab`/`Shift+Tab`), hidden during pure mouse clicks (matching native Windows 11 `WM_CHANGEUISTATE` / `UISF_HIDEFOCUS` behavior!).
- **Proper Cursors Everywhere:** Interactive buttons/chips/tabs/checkboxes/combos use `IDC_HAND` or standard crisp feedback; `ImageCanvas` uses `OpenHand` / `ClosedHand` / `Arrow`; `CropCanvas` uses exact directional resize cursors (`IDC_SIZENWSE`, `IDC_SIZENESW`, `IDC_SIZEWE`, `IDC_SIZENS`, `IDC_SIZEALL`, `IDC_CROSS`).
- **Exact Spec Compliance & Refined Design System:** See [docs/design-system.md](../../design-system.md) for the calibrated 30 Dark/Light color tokens, strict integer `Segoe UI` type ramp (`12/13/14/16/18 px`), Regular (`400`) button weights, `1 px` input/combobox focus outlines, `0.50f` ClearType contrast floor, and 5-size optical SVG icon grids (`16/20/24/32/48 px`). Radii (`3/4/6/8px`), toolbar height (`42px`), responsive breakpoints (`<720px`, `<560px`), InfoPanel (`284px`), and dialog dimensions match `docs/cpp-win32-spec/` verbatim.

---

## 6. Decisions Left to the Builder

- Exact internal layout algorithm inside `fluent_widgets.hpp` (simple 2-pass measure/arrange structs vs direct rect helpers) so long as every margin, padding, spacing, min/max size, and responsive rule matches `02-layout-and-windows.md`.
- Exact internal `WM_APP + N` message numbering and Win32 window class names (`ViewraMainWindow`, `ViewraDialog`, `ViewraLayeredPopup`, `ViewraCoordinator`).
- Whether `Save As` / `Resize` / `Crop` / `Transform` final full-resolution encode runs on a worker thread with brief modal spinner or synchronously with `IDC_WAIT` (as long as the UI never freezes on large 50 MP files).
- Exact C++ helper structure for Direct2D bitmap caching of SVG icons keyed by `(icon_id, color_u32, pixel_size)`.

---

## 7. Verification Strategy

- **Automated Headless Unit Tests (`viewra_tests` via GoogleTest + CTest):**
  - `test_exif_and_jpeg`: IFD0 + Exif Sub-IFD parsing (LE & BE), orientation cycle math, lossless JPEG `APP1` patch (both existing EXIF and EXIF-less JPEGs — verifies JPEG compressed scan bytes are byte-for-byte identical!).
  - `test_image_ops`: Lanczos3 resize accuracy & alpha preservation, pixel crop clamping, `rotated_bounding_size` & `transform_image` invariants (zero empty corners, exact 90°/180°/270° dimensions, screen-space flip/mirror).
  - `test_codecs_and_loader`: Decode & round-trip tests across PNG, JPEG, BMP, TIFF, static & animated GIF, static & animated WebP, SVG (1024..4096 clamp), and HEIC/AVIF decode verification (including corrupted/truncated file resilience & ICC-to-sRGB transform).
  - `test_camera_zoom`: Fit scale (windowed vs fullscreen fill), log-space zoom convergence, anchor stability, pan clamping, `>=400%` nearest-neighbor threshold, wheel detent accumulation.
  - `test_image_cache`: Generation cancellation on rapid navigation, 500 ms rotation debounce coalescing (4×90° = no disk write), deferred load waiting for active save, clean shutdown flush.
  - `test_settings_and_assoc`: Isolated HKCU test subkey (`Software\Viewra_Test\...`) verifying round-trip settings, legacy blob tolerance, per-format ProgId write/delete, and non-Viewra `(Default)` preservation.
  - `test_ipc`: Named Pipe primary election, payload + `"OK\n"` ACK round-trip, stale pipe recovery, malformed payload resilience.
- **Built-in Self-Test & Visual/Manual Verification:**
  - `VIEWRA_SELF_TEST_OUT` smoke test verifying compiled `Viewra.exe` loads PNG + HEIC/`libheif` cleanly.
  - Release build verification: `dist/Viewra/Viewra.exe` + expected codec DLLs (`heif.dll`, `libde265.dll`, `dav1d.dll`, `libwebp*.dll`, `lunasvg.dll`) with `dumpbin /dependents` verifying `heif.dll` is in the **delay-load** table (not eager imports) and zero Python/Qt/WebView2 dependencies exist.
  - Benchmark cold start, 1-window RAM, 10-window RAM, and package size + Inno Setup 7 build.
