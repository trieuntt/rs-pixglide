# rs-pixglide — Pure Rust Architecture & Port Design Specification

> **Reference Project (Read-Only):** `D:\Project\PixGlide project` (C++20 / Win32 / Direct3D11 / Direct2D 1.3)
> **Target Project (100% Rust):** `D:\Project\rs-pixglide`
> **Goal:** Standalone native Rust Windows 10/11 (x64) image viewer preserving **100% identical UI/UX, features, keyboard shortcuts, Win32 integration, and runtime behavior**, while adopting idiomatic, memory-safe, optimized Rust architecture and crates.

---

## 1. Guiding Principles (from `/rust-anything` Whole-App Methodology)

1. **Reference stays untouched:** Never modify files in `D:\Project\PixGlide project`. Use it as behavioral ground truth alongside its 43 GoogleTest cases (`tests/*.cpp`) and [design-system.md](file:///D:/Project/PixGlide%20project/docs/design-system.md).
2. **Exact UI/UX & behavior parity first, idiomatic Rust internals:**
   - Every visual token, ClearType rendering mode, 5-size optical SVG icon (`16/20/24/32/48 px`), camera zoom curve, keyboard shortcut, IPC wire protocol, HKCU registry key, and error behavior must follow the PixGlide specification.
   - Internal structure, ownership, concurrency, error types (`thiserror`), traits, and memory management are redesigned natively for Rust.
3. **Minimal, isolated `unsafe`:**
   - `pixglide-core` aims for **0 `unsafe`** (except optional dynamic `libheif` FFI boundary, strictly encapsulated behind a safe module with `// SAFETY:` comments).
   - `pixglide-win32` and `pixglide-ui` wrap Win32 / COM / Direct3D11 / Direct2D 1.3 (`windows` crate) into RAII Rust abstractions so high-level UI code stays clean and safe.
4. **Hard quality gate after every Wave:**
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace` (all unit & parity tests passing)
   - No `unwrap()` / `expect()` / `panic!()` on fallible runtime paths (file I/O, malformed images, IPC, registry, COM calls).

---

## 2. Cargo Workspace Architecture

```text
D:\Project\rs-pixglide\
├── Cargo.toml                       # Cargo workspace root (edition = "2024" or "2021", resolver = "2")
├── DESIGN.md                        # This master technical & UX design document
├── DECISIONS.md                     # Architecture Decision Records (ADR-001 .. ADR-007)
├── MAP.md                           # Unit-by-unit port tracker across Wave 1–4
├── GLOSSARY.md                      # C++ -> Rust domain terminology & type mapping
├── HANDOFF.md                       # Next-session quickstart & execution checklist
├── assets/                          # Copied from reference: pixglide.ico, pixglide.png, pixglide.manifest
├── installer/
│   └── pixglide.iss                   # Inno Setup 7 dual-mode (Per-User / All-Users) script
├── scripts/
│   ├── build.ps1                    # Configure, build release, run fmt + clippy + tests
│   └── stage_release.ps1            # Stage dist\PixGlide\, run PIXGLIDE_SELF_TEST_OUT, compile Inno Setup
└── crates/
    ├── pixglide-core/                 # Headless codecs (25 formats), EXIF, ICC, image ops, camera, cache
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs
    │       ├── types.rs             # ImageBuffer (PBGRA8888), ImageMetadata, AnimationFrame, LoadedImage
    │       ├── error.rs             # PixGlideError (thiserror)
    │       ├── natural_sort.rs      # Explorer-style natural filename ordering
    │       ├── exif.rs              # TIFF/JPEG EXIF parser, orientation math, lossless APP1 patcher
    │       ├── color.rs             # ICC v2/v4 -> sRGB color management (moxcms)
    │       ├── ops.rs               # Orientation, rot90, flip, crop, Lanczos3 resize, free-angle auto-crop
    │       ├── camera.rs            # Sub-pixel log-space inertial Camera & WheelNavAccumulator
    │       ├── cache.rs             # Rayon/std WorkerPool + LRU ImageCacheManager + debounced save
    │       ├── loader.rs            # Magic-byte sniffer, zero-lock load, atomic save, lossless rotation
    │       └── codecs/
    │           ├── mod.rs
    │           ├── raster.rs        # JPG/JPEG/JFIF (zune-jpeg/jpeg-encoder), PNG, BMP, TIFF, GIF (anim), ICO
    │           ├── webp.rs          # Static & animated WebP (image-webp / webp)
    │           ├── avif.rs          # Pure-Rust AVIF (rav1d / avif-decode / image)
    │           ├── jxl.rs           # Static & animated JPEG XL (jxl-oxide)
    │           ├── svg.rs           # Vector SVG rasterization (resvg + tiny-skia)
    │           ├── raw.rs           # 10 Camera RAW formats (rawler: DNG/CR2/CR3/NEF/ARW/RAF/ORF/RW2/PEF/SRW)
    │           └── heif.rs          # HEIC/HEIF: dynamic libheif DLL (libloading) + Windows WIC fallback
    ├── pixglide-win32/                # Windows OS integration (Registry, DWM, IPC, File Assoc, Shell)
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs
    │       ├── utils.rs             # UTF-16 helpers, Windows build number, exe path, home dir
    │       ├── settings.rs          # HKCU\Software\PixGlide\Settings typed settings + observer hooks
    │       ├── dwm.rs               # AppsUseLightTheme, Win10/11 DWM titlebar colors, reduced motion
    │       ├── ipc.rs               # Named Pipe PixGlide_IPC_<user>, PrimaryElectionLock, {"path"}\n + OK\n
    │       ├── file_assoc.rs        # HKCU Software\Classes, Capabilities, ProgIDs, Default Apps links
    │       └── shell.rs             # Open/Save dialogs, Recycle Bin, Reveal in Explorer, Clipboard
    ├── pixglide-ui/                   # Native Win32 + Direct3D11 / Direct2D 1.3 / DirectWrite 3 Fluent 2 UI
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs
    │       ├── theme.rs             # Exact Dark/Light ThemePalette tokens + ThemeManager
    │       ├── render_context.rs    # Shared D3D11/DXGI/D2D1Factory6/DWriteFactory3, ClearType, device-lost
    │       ├── icons.rs             # 21 hand-authored SVGs across 5 optical grids (16/20/24/32/48 px)
    │       ├── widgets.rs           # Buttons, ZoomPill, PresetChip, ComboBox, Checkbox, Inputs, TabBar
    │       ├── popup.rs             # UpdateLayeredWindow popups, PopupMenu, FluentToolTip, Notice/Confirm
    │       ├── canvas.rs            # Zero-copy PBGRA8888 ID2D1Bitmap1 canvas, HQ Cubic, O(1) rot, anim
    │       ├── info_panel.rs        # Collapsible Image Properties panel + selectable EXIF copy
    │       ├── dialogs/
    │       │   ├── mod.rs
    │       │   ├── resize.rs        # Resize dialog (Lanczos3 + aspect lock + presets)
    │       │   ├── crop.rs          # Crop dialog (8 handles + 11 aspect ratios)
    │       │   ├── transform.rs     # Transform dialog (90° turns, flip, -180..+180 slider + auto-crop)
    │       │   └── settings.rs      # Tabbed Settings + Windows integration switch and Default Apps button
    │       └── main_window.rs       # PixGlideMainWindow, 46 DIP toolbar (12 controls), titlebar Settings, shortcuts, modal guard
    └── pixglide-app/                  # Final GUI binary (PixGlide.exe, #![windows_subsystem = "windows"])
        ├── Cargo.toml
        ├── build.rs                 # Embed pixglide.ico, pixglide.manifest, VERSIONINFO (winresource)
        └── src/
            ├── main.rs              # mimalloc global allocator, PIXGLIDE_SELF_TEST_OUT, IPC election, msg loop
            └── coordinator.rs       # Single-process multi-window WindowCoordinator
```

---

## 3. Core Technical Specifications & Crate Mapping

### 3.1 Pixel Buffer & Limits (`pixglide-core::types`)
- **Pixel format:** Contiguous `PBGRA8888` (`Vec<u8>`, 4 bytes/pixel: `B, G, R, A`; premultiplied when `has_alpha == true`, opaque `A = 0xFF` when `false`) for zero-copy upload to Direct2D `ID2D1Bitmap1` (`DXGI_FORMAT_B8G8R8A8_UNORM`, `D2D1_ALPHA_MODE_PREMULTIPLIED` / `IGNORE`).
- **Hard caps:**
  - `MAX_IMAGE_DIMENSION = 32_768`
  - `MAX_IMAGE_BYTES = 1 GiB` (`1024 * 1024 * 1024`)
  - `ANIM_FRAME_CACHE_MAX_BYTES = 32 MiB` (`32 * 1024 * 1024`)
  - Resize clamp: `[1..=16_384]`
- **Zero disk lock:** Read file bytes into memory first (`std::fs::read`), release OS file handle immediately, then sniff magic bytes and decode on worker threads.
- **Atomic disk writes:** Write to sibling temp file in destination directory -> flush/sync -> atomic replace (`ReplaceFileW` / `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`).

### 3.2 25-Format Codec Matrix (ADR-003: Pure Rust First + Hybrid HEIC)

| Category | Extensions (25) | Strategy | Primary Rust Crate(s) | Notes |
|---|---|---|---|---|
| **JPEG** | `.jpg`, `.jpeg`, `.jfif` | 100% Pure Rust | `zune-jpeg` (decode), `jpeg-encoder` (4:4:4 encode) | EXIF APP1 orientation lossless patch (`exif.rs`); lossless 90° DCT or EXIF orientation rotation |
| **PNG** | `.png` | 100% Pure Rust | `png` | ICC chunk extraction (`iCCP`), alpha premultiply, lossless rotate |
| **BMP** | `.bmp` | 100% Pure Rust | `image` (`bmp` feature) | Flatten alpha onto `#FFFFFF` on save |
| **TIFF** | `.tif`, `.tiff` | 100% Pure Rust | `tiff` | Multi-channel / ICC tag / EXIF support |
| **GIF** | `.gif` (static & animated) | 100% Pure Rust | `gif` | Full disposal-method frame compositor within 32 MiB budget |
| **ICO** | `.ico` | 100% Pure Rust | `ico` | Largest-entry decode + multi-size encode |
| **WebP** | `.webp` (static & animated) | 100% Pure Rust | `image-webp` (decode/encode + animation frames) | Validate animated WebP frame disposal & alpha blending |
| **AVIF** | `.avif` | 100% Pure Rust | `rav1d` (pure-Rust dav1d port) + `mp4parse` / `avif-parse` (or `image` `avif-native` / `libavif` check — prefer pure-Rust `rav1d` path) | Verify 8-bit/10-bit/12-bit + alpha + ICC (`colr`/`prof`) |
| **JPEG XL** | `.jxl` (static & animated) | 100% Pure Rust | `jxl-oxide` | Bare codestream (`0xFF 0x0A`) + ISOBMFF container; animated frames within 32 MiB budget |
| **SVG** | `.svg` | 100% Pure Rust | `resvg` + `usvg` + `tiny-skia` | Also powers optional raster fallback if needed; handles viewBox & HiDPI sizing |
| **Camera RAW (10)** | `.dng`, `.cr2`, `.cr3`, `.nef`, `.arw`, `.raf`, `.orf`, `.rw2`, `.pef`, `.srw` | 100% Pure Rust | `rawler` | Supports all 10 formats including Canon CR3 (`ftyp crx `); sRGB/demosaic pipeline + embedded preview fallback for edge cases |
| **HEIC / HEIF** | `.heic`, `.heif` | Dynamic `libheif` DLL + WIC fallback | `libloading` (dynamic `heif.dll` C ABI) + Windows WIC (`windows` crate) | Delay-loaded at runtime (zero hard import); if `heif.dll` present next to `PixGlide.exe`, decodes HEVC out-of-the-box (LGPL compliant); otherwise falls back cleanly to Windows WIC |
| **Color Management** | Embedded ICC v2/v4 | 100% Pure Rust | `moxcms` | Fast SIMD-accelerated ICC v2/v4 -> sRGB transform |
| **Resampling** | Lanczos3 | 100% Pure Rust | `fast_image_resize` (or custom separable Lanczos-3 matching exact C++ kernel) | Clamped `[1..=16384]`, premultiplied-alpha safe |
| **Allocator** | Global heap | Rust crate | `mimalloc` (`#[global_allocator]`) | Single-process memory efficiency matching C++ build |

> **Research verification in Wave 1:** Before locking `Cargo.toml` versions, verify exact crate APIs and Windows MSVC `x86_64-pc-windows-msvc` compilation for `rawler`, `jxl-oxide`, `moxcms`, `image-webp`, and `rav1d` (avoiding any unexpected NASM/C toolchain requirement where pure-Rust exists).

### 3.3 Camera & Navigation Math (`pixglide-core::camera`)
Exact constants from reference `src/core/camera.hpp`:
- `MIN_ZOOM = 0.05`, `MAX_ZOOM = 20.0` (note: UI displays `10%–2000%` or clamped per reference `camera.cpp` — match `camera.cpp` line-for-line!)
- `ZOOM_STEP = 1.25`, `WHEEL_ZOOM_FACTOR = 1.14`
- `ZOOM_TAU_WHEEL_S = 0.060`, `ZOOM_TAU_STEP_S = 0.050`
- `ZOOM_INITIAL_DT_S = 0.008`, `ZOOM_MAX_DT_S = 0.050`, `ZOOM_SETTLE_LOG_EPS = 0.0012`
- `PIXEL_SHARP_THRESHOLD = 4.0` (switches to nearest-neighbor crisp pixel rendering at `>= 400%` zoom)
- `WheelNavAccumulator`: `DETENT = 120`, `RESET_MS = 250`

### 3.4 Image Editing Operations (`pixglide-core::ops` & `exif`)
- `apply_exif_orientation(src, 1..=8)`
- `rotate_buffer_90(src, steps_cw)`
- `flip_buffer(src, flip_h, flip_v)`
- `crop_buffer(src, x, y, w, h)` (clamped)
- `resize_buffer_lanczos3(src, target_w, target_h)` (clamped `[1..=16384]`)
- `rotated_bounding_size(w, h, rot90_steps, angle_deg)` — largest inscribed axis-aligned rectangle with zero empty corners (`1 px` inset)
- `transform_buffer(src, rot90_steps, flip_h, flip_v, angle_deg)` — 90° turns, screen-space mirror/flip, `-180°..+180°` free angle + inscribed auto-crop
- `flatten_alpha_white(src)` — composite premultiplied PBGRA onto `#FFFFFF` for JPEG/BMP save
- `patch_jpeg_exif_orientation` — lossless JPEG orientation update in APP1 (inserts after SOI + JFIF APP0 if absent)

---

## 4. Win32 Integration & IPC Contract (`pixglide-win32`)

PixGlide uses the following Windows integration contracts:

1. **Settings Registry Root:** `HKCU\Software\PixGlide\Settings`
   - Keys: `theme_mode` (`"system" | "dark" | "light"`), `remember_window_state`, `window_placement` (binary `WINDOWPLACEMENT`), `wheel_action` (`"zoom" | "navigate"`), `loop_navigation`, `confirm_delete`, `last_directory`.
2. **Named Pipe IPC (Single-Process Multi-Window):**
   - Pipe name: `\\.\pipe\PixGlide_IPC_<safe_user>` (exact sanitization logic from `src/win32/ipc.cpp`).
   - Primary election: Named Mutex (`PrimaryElectionLock`) coalescing concurrent Explorer launches.
   - Wire protocol: UTF-8 JSON line `{"path": "..."}\n` (or `{}\n` for empty window) -> primary responds `"OK\n"` before secondary exits (`1500 ms` timeout).
3. **File Associations & Explorer Integration:**
   - HKCU `Software\Classes\PixGlide.Image.<ext>`, `Software\PixGlide\Capabilities\FileAssociations`, `Software\RegisteredApplications\PixGlide`, `Software\Classes\Applications\PixGlide.exe\SupportedTypes`, `OpenWithProgids`.
   - Only register supported image types. Windows handles the user’s choice of default app.
   - `open_windows_default_apps()` launches `ms-settings:defaultapps`.
4. **DWM & Shell Ops:**
   - Real-time `WM_SETTINGCHANGE` (`ImmersiveColorSet`) sync via `AppsUseLightTheme`.
   - `DWMWA_USE_IMMERSIVE_DARK_MODE`, Win11 `DWMWA_CAPTION_COLOR` / `DWMWA_TEXT_COLOR`, Win10 NC repaint fallback.
   - `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)` reduced-motion check.
   - Shell: Modern `IFileOpenDialog` / `IFileSaveDialog`, Recycle Bin delete (`IFileOperation` / `SHFileOperationW`), Reveal in Explorer (`SHOpenFolderAndSelectItems`), Win32 Clipboard (DIB/PNG image copy & paste, CF_UNICODETEXT EXIF copy).
5. **CI Self-Test Hook (`PIXGLIDE_SELF_TEST_OUT`):**
   - If environment variable `PIXGLIDE_SELF_TEST_OUT` is set at startup, run headless round-trip PNG save/load + decoder readiness checks (`HEIF`, `JXL`, `RAW`, `mimalloc`), write `OK: ...` or `FAIL: ...` to the path, and exit `0` / `1` without opening a GUI window.

---

## 5. Fluent 2 UI/UX Contract (`pixglide-ui`)

Authoritative pixel specification is [D:\Project\PixGlide project\docs\design-system.md](file:///D:/Project/PixGlide%20project/docs/design-system.md). Every rule below is mandatory:

- **Typography:** Classic TrueType-hinted `Segoe UI` (fallback `Segoe UI Variable Text`), strict integer DIP ramp (`18/600`, `16/600`, `14/600`, `14/400`, `13/400`, `12/400`, `12/600`). Never use `MEDIUM (500)` or bold text inside buttons.
- **DirectWrite Rendering Modes:**
  - Opaque `<= 120 DPI`: `DWRITE_RENDERING_MODE_CLEARTYPE_GDI_NATURAL` + `D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE`.
  - Opaque `> 120 DPI`: `DWRITE_RENDERING_MODE_CLEARTYPE_NATURAL_SYMMETRIC`.
  - Layered popups (`UpdateLayeredWindow`): `DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC` + `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE`.
  - `EnhancedContrast = 0.50f`.
- **Exact Dark & Light Color Tokens:** Copy every hex/alpha token from `src/ui/theme.cpp` verbatim (`#171719` / `#F3F3F3` canvas, `#202022` / `#F9F9F9` toolbar, `#60CDFF` / `#0067C0` accent, etc.).
- **21 Optical SVG Icons (`16 / 20 / 24 / 32 / 48 px`):** Port all 105 hand-crafted SVG geometries verbatim from `src/ui/icons.cpp`, rasterized via Direct2D SVG (`ID2D1DeviceContext5::CreateSvgDocument`) or cached pixel-aligned bitmaps per `(IconId, optical_size, rgba)`.
- **Main Window Layout:**
  - Titlebar: Search (Ctrl+K), Settings, then Minimize, Maximize/Restore and Close. The 46 DIP floating toolbar has 12 controls: zoom out, zoom level, zoom in, rotate left, rotate right, edit, backdrop, Explorer, delete, filmstrip, info and fullscreen. Previous and Next sit at the canvas edges.
  - Empty state overlay (`No Image Open` + Open Image button).
  - Collapsible right-hand `InfoPanel` (`FILE DETAILS` + `EXIF METADATA`, text selection & `Ctrl+C`).
  - Toast notification pill (`2200 ms`), loading spinner arc, modal reentrancy guard (`modal_depth` / `close_pending`), D3D11/D2D device-lost recovery.
- **Dialogs:**
  - `Edit` layered popup menu (`Resize`, `Crop`, `Transform`, `Save As...`).
  - `Resize` dialog (Lanczos3, aspect lock, quick presets, Save / Save As).
  - `Crop` dialog (interactive canvas, 8 drag handles, 11 aspect ratios).
  - `Transform` dialog (90° CW/CCW, Flip H/V, `-180°..+180°` slider with live largest-inscribed auto-crop).
  - `Settings` tabbed dialog (General/Appearance/Wheel/Navigation/Delete + Windows integration switch and Default Apps button).
  - `NoticeDialog` / `ConfirmDialog` (Delete confirmation, registration errors).
- **Complete Keyboard Shortcuts:**
  - `Left`/`Right`, `Home`/`End`, `+`/`-`/Wheel, `0`/`1`, `R`/`Shift+R`, `Ctrl+O`, `Ctrl+Shift+S`, `Ctrl+R`, `Ctrl+K`, `Ctrl+E`, `Ctrl+C`/`Ctrl+V`, `I`, `Delete`, `F11`, `Esc`, `Ctrl+,`.

---

## 6. 4-Wave Execution Plan & Verification Gates

| Wave | Scope | Reference Parity Target | Stop & Review Gate |
|---|---|---|---|
| **Wave 1: `pixglide-core`** | Workspace scaffold, `types`, `natural_sort`, `exif`, `color` (ICC), `ops`, `camera`, `cache`, all 25-format `codecs` (pure Rust + dynamic `libheif`/WIC), `loader` | All core unit tests ported from `tests/` (codecs, EXIF, ops, camera, natural sort, cache, lossless rotation) | `cargo fmt`, `clippy -D warnings`, `cargo test -p pixglide-core` 100% green |
| **Wave 2: `pixglide-win32`** | `utils`, `settings`, `dwm`, `ipc` (`PrimaryElectionLock` + Named Pipe), `file_assoc`, `shell` | All Win32/IPC/Settings/FileAssoc tests ported from `tests/` (using isolated test registry roots & pipe names) | `cargo fmt`, `clippy -D warnings`, `cargo test -p pixglide-win32` 100% green |
| **Wave 3: `pixglide-ui`** | `theme`, `render_context`, `icons` (105 SVGs), `widgets`, `popup`, `canvas`, `info_panel`, `dialogs` (Resize/Crop/Transform/Settings), `main_window` | All UI/D2D/Theme/Icon/MainWindow headless tests ported from `tests/` | `cargo fmt`, `clippy -D warnings`, `cargo test -p pixglide-ui` 100% green |
| **Wave 4: `pixglide-app` & Packaging** | `coordinator`, `main.rs` (`mimalloc`, `PIXGLIDE_SELF_TEST_OUT`, IPC), `build.rs` (icon/manifest/version), `stage_release.ps1`, `installer/pixglide.iss`, live manual UI/UX verification | Full 43+ parity test suite green, `PIXGLIDE_SELF_TEST_OUT` passes on staged `dist\PixGlide\PixGlide.exe`, portable ZIP & Inno Setup 7 build cleanly | Final sign-off report (test counts, binary size, startup/decode benchmark vs C++ original) |
