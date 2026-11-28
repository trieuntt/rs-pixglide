# Viewra C++20 / Win32 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebuild Viewra completely in idiomatic C++20 + Win32 + Direct2D 1.3 at `C:\Users\Ngo Trieu\.gemini\antigravity\scratch\Viewra project` with full functional/visual parity to the Python/PySide6 reference app and out-of-the-box `.heic`/`.heif`/`.avif`/`.webp`/`.svg` decoding.

**Architecture:** Clean layered CMake project split into `viewra_core` (headless C++20 codecs, EXIF/JPEG lossless patcher, Lanczos3/crop/transform ops, camera physics, Win32 threadpool async cache), `viewra_win32` (Registry settings, HKCU file associations, Named-Pipe IPC, Shell/Recycle Bin/Clipboard, DWM titlebar), `viewra_ui` (shared D3D11/D2D1.3 GPU renderer, Fluent 2 mini-toolkit with UI UX Pro Max focus rings & 150 ms reduced-motion-aware transitions, SVG icons via `ID2D1SvgDocument`, MainWindow, InfoPanel, layered popups, modal dialogs), and `Viewra.exe` (`wWinMain` + `WindowCoordinator`). `heif.dll` (`libheif` decode-only: `libde265` + `dav1d`) is dynamically linked and `/DELAYLOAD`ed for LGPL-3.0 compliance and zero cold-start penalty on non-HEIF images.

**Tech Stack:** C++20, MSVC 2022 (`v143`), CMake 3.25+, Ninja, `vcpkg` manifest (`x64-windows`: `libheif[libde265,dav1d]`, `libwebp`, `lunasvg`, `gtest`), Win32 API, Direct3D 11, DXGI Flip-Model, Direct2D 1.3 (`ID2D1DeviceContext5` + `ID2D1SvgDocument`), DirectWrite 3, WIC (`IWICImagingFactory2`), DWM, Inno Setup 7.

**Spec:** `docs/superpowers/specs/2026-11-28-viewra-cpp-win32-design.md` and reference specs in `C:\Users\Ngo Trieu\.gemini\antigravity\scratch\pyture viewer\docs\cpp-win32-spec\` (`01`–`04`).

## Global Constraints

- Target OS: Windows 10 (build 18362+) & Windows 11 x64, Per-Monitor V2 DPI Aware.
- Compiler flags: `/W4 /permissive- /utf-8 /EHsc` (C++20); zero raw owning `new`/`delete`; RAII (`ComPtr`, unique handle wrappers).
- Exact compatibility identifiers: AppUserModelID `Viewra.DesktopImageViewer.1`, base ProgID `Viewra.Image` (per-format `Viewra.Image.<ext>`), Settings HKCU `Software\Viewra\Viewra`, Capabilities `Software\Viewra\Capabilities`, Named Pipe `Viewra_IPC_<safe_user>`, Inno Setup AppId `{8D4F6C2A-9B3E-4E71-A2C5-6E1F8A3B9D40}`.
- `libheif` MUST use `"default-features": false` with `["libde265", "dav1d"]` (no GPL `x265`) and `/DELAYLOAD:heif.dll` on `Viewra.exe`.
- Save As supports the 7 spec formats (`PNG, JPEG, WebP, BMP, TIFF, GIF, ICO`); HEIC/HEIF/AVIF are decode-only.
- Exact 30 Dark & Light color tokens (`04-design-system-colors.md`), 19 UI SVG icons + 4 control glyphs (`03-icons-svg.md`), layout dimensions & responsive breakpoints `<720px` / `<560px` (`02-layout-and-windows.md`), and 23 keyboard shortcuts (`01-functions-and-behaviors.md`).

## Review Focus

1. **Truncated / corrupted / misnamed image files** (e.g., 0-byte file, PNG bytes with `.jpg` extension, truncated JPEG/HEIC/WebP): every codec must return a clean `LoadedImage` error without crashing, asserting, or leaking memory.
2. **Legacy Qt `window\geometry` Registry blobs on upgrade:** `SettingsManager` must ignore untagged binary blobs written by the old Python/PySide6 app and fall back safely to Maximized without corrupting window coordinates.
3. **Concurrent rotation + rapid navigation / delete races:** rotating an image 4× (360° net = no disk write), switching away mid-debounce, deleting while a background save is in-flight, or closing the window mid-save must never lose rotations or leave `.viewra_rot_*` temp files behind.
4. **D3D11/D2D1 GPU device-lost & multi-monitor DPI transitions:** moving a window between 100% and 150% DPI monitors or recovering from `DXGI_ERROR_DEVICE_REMOVED` must re-create swapchain/bitmaps cleanly without white flash or blurry icons.
5. **Non-ASCII Unicode paths (Vietnamese, CJK, spaces, long paths) across IPC, EXIF, codecs, Explorer `/select`, and Recycle Bin:** all Win32 paths must remain UTF-16 `std::filesystem::path` / `std::wstring` end-to-end (UTF-8 only inside JSON IPC payloads and `libheif`/UTF-8 APIs via memory buffers rather than ANSI `fopen`).

---

### Task 1: Project Scaffolding, `vcpkg.json`, CMake/Ninja MSVC Build & Assets

**Files:**
- Create: `vcpkg.json`, `CMakeLists.txt`, `CMakePresets.json`, `.gitignore`
- Create: `assets/viewra.ico` (copy from reference), `assets/viewra.rc`, `assets/viewra.manifest`
- Create: `src/app/main.cpp` (minimal WinMain placeholder), `tests/test_smoke.cpp`

**Interfaces:**
- Produces: Buildable CMake targets `viewra_core`, `viewra_win32`, `viewra_ui`, `Viewra`, `viewra_tests` with `vcpkg` manifest dependencies (`libheif[libde265,dav1d]`, `libwebp`, `lunasvg`, `gtest`) and `/DELAYLOAD:heif.dll` + `delayimp.lib` configured on `Viewra`.

- [ ] **Step 1:** Initialize git repository in `C:\Users\Ngo Trieu\.gemini\antigravity\scratch\Viewra project` and copy `assets/viewra.ico` from reference project.
- [ ] **Step 2:** Create `.gitignore`, `vcpkg.json`, `CMakePresets.json`, `CMakeLists.txt`, `assets/viewra.manifest`, `assets/viewra.rc`, stub `src/app/main.cpp`, and `tests/test_smoke.cpp`.
- [ ] **Step 3:** Configure & build with MSVC 2022 DevShell + `cmake --preset msvc-release` + `cmake --build --preset msvc-release`.
- [ ] **Step 4:** Run `ctest --preset msvc-release --output-on-failure` and verify smoke test passes.
- [ ] **Step 5:** Commit scaffolding.

---

### Task 2: `viewra_core` Foundation — Types, Natural Explorer Sort & Pure-C++ EXIF + Lossless JPEG Patcher

**Files:**
- Create: `src/core/types.hpp`
- Create: `src/core/natural_sort.hpp`, `src/core/natural_sort.cpp`
- Create: `src/core/exif.hpp`, `src/core/exif.cpp`
- Test: `tests/test_exif_and_jpeg.cpp`

**Interfaces:**
- Produces:
  - `viewra::ImageBuffer` (`width`, `height`, `stride`, `has_alpha`, `std::vector<uint8_t> pixels` in PBGRA8888)
  - `viewra::ImageMetadata`, `viewra::LoadedImage`, `viewra::AnimationFrame`, `viewra::kSupportedExtensions`, `viewra::is_supported_extension(std::wstring_view)`
  - `viewra::scan_directory(const std::filesystem::path& dir) -> std::vector<std::filesystem::path>` (using `StrCmpLogicalW`)
  - `viewra::rotate_orientation_tag(int current, int steps_cw) -> int`
  - `viewra::parse_exif_tiff(std::span<const uint8_t> tiff_bytes) -> ExifData` (IFD0 + `0x8769`, LE & BE, all 7 formatted display fields + `orientation`)
  - `viewra::extract_jpeg_exif(std::span<const uint8_t> jpeg_bytes) -> ExifData`
  - `viewra::patch_jpeg_exif_orientation(std::span<const uint8_t> jpeg_bytes, int steps_cw, std::vector<uint8_t>& out_jpeg, std::string& error) -> bool`

- [ ] **Step 1:** Write `tests/test_exif_and_jpeg.cpp` covering natural Explorer sort (`img2.jpg < img10.jpg`, Unicode names), orientation CW cycle (normal `1->6->3->8->1` and mirrored `2->7->4->5->2`), LE & BE TIFF EXIF parsing (Make/Model dedup, Exposure `<1s` and `>=1s`, Aperture, ISO, Focal Length, DateTimeOriginal), and lossless JPEG APP1 patching (both existing APP1 and APP1-less JPEG, asserting JPEG `SOS` entropy-coded payload is byte-for-byte identical, plus malformed/truncated JPEG resilience).
- [ ] **Step 2:** Implement `types.hpp`, `natural_sort.cpp`, `exif.cpp`.
- [ ] **Step 3:** Build and run `ctest --preset msvc-release -R ExifAndJpeg --output-on-failure`. Expected: PASS.
- [ ] **Step 4:** Commit.

---

### Task 3: `viewra_core` Image Operations — Lanczos3 Resize, Crop, 90°/Flip & Free-Angle Auto-Crop Transform

**Files:**
- Create: `src/core/image_ops.hpp`, `src/core/image_ops.cpp`
- Test: `tests/test_image_ops.cpp`

**Interfaces:**
- Consumes: `viewra::ImageBuffer`
- Produces:
  - `viewra::apply_exif_orientation(const ImageBuffer& src, int orientation) -> ImageBuffer`
  - `viewra::rotate_buffer_90(const ImageBuffer& src, int steps_cw) -> ImageBuffer`
  - `viewra::flip_buffer(const ImageBuffer& src, bool flip_h, bool flip_v) -> ImageBuffer`
  - `viewra::crop_buffer(const ImageBuffer& src, int x, int y, int w, int h) -> ImageBuffer`
  - `viewra::resize_buffer_lanczos3(const ImageBuffer& src, int target_w, int target_h) -> ImageBuffer`
  - `viewra::rotated_bounding_size(int w, int h, int rot90_steps, double angle_deg) -> std::pair<int, int>`
  - `viewra::transform_buffer(const ImageBuffer& src, int rot90_steps, bool flip_h, bool flip_v, double angle_deg) -> ImageBuffer`
  - `viewra::flatten_alpha_white(const ImageBuffer& src) -> ImageBuffer`

- [ ] **Step 1:** Write `tests/test_image_ops.cpp` pinning exact `rotated_bounding_size` values (`0°/90°/180°/270°`, tilted wide & tall rects, 1px inset), Lanczos3 color/alpha accuracy & clamp `[1..16384]`, crop boundary clamping, EXIF orientation 1..8 transforms, and `transform_buffer` producing zero transparent/black corner triangles on opaque input.
- [ ] **Step 2:** Implement `image_ops.hpp/.cpp` (separable Lanczos3 with premultiplied alpha + Catmull-Rom/bicubic free-angle sampler).
- [ ] **Step 3:** Build and run `ctest --preset msvc-release -R ImageOps --output-on-failure`. Expected: PASS.
- [ ] **Step 4:** Commit.

---

### Task 4: `viewra_core` Hybrid Codecs & Unified Image Loader / Atomic Saver

**Files:**
- Create: `src/core/codec_wic.hpp`, `src/core/codec_wic.cpp`
- Create: `src/core/codec_heif.hpp`, `src/core/codec_heif.cpp`
- Create: `src/core/codec_webp.hpp`, `src/core/codec_webp.cpp`
- Create: `src/core/codec_svg.hpp`, `src/core/codec_svg.cpp`
- Create: `src/core/image_loader.hpp`, `src/core/image_loader.cpp`
- Test: `tests/test_codecs_and_loader.cpp`

**Interfaces:**
- Consumes: `types.hpp`, `exif.hpp`, `image_ops.hpp`
- Produces:
  - `viewra::load_image_sync(const std::filesystem::path& path) -> LoadedImage`
  - `viewra::decode_animation_frames(std::span<const uint8_t> raw_bytes, std::wstring_view ext) -> std::vector<AnimationFrame>` (plus streaming decoder `AnimationPlayer` enforcing 32 MB decoded-frame cache cap)
  - `viewra::can_overwrite_in_place(const std::filesystem::path& path) -> std::pair<bool, std::string>`
  - `viewra::save_image_to_path(const ImageBuffer& img, const std::filesystem::path& dest, int quality = 92, const std::filesystem::path* source_path = nullptr) -> std::pair<bool, std::string>`
  - `viewra::save_rotation_lossless(const std::filesystem::path& path, int steps_cw) -> std::pair<bool, std::string>`
  - `viewra::apply_icc_to_srgb(ImageBuffer& buf, std::span<const uint8_t> icc_profile) -> void`

- [ ] **Step 1:** Write `tests/test_codecs_and_loader.cpp` verifying: PNG/JPEG/BMP/TIFF/GIF/WebP/ICO save+reload round-trips, SVG `<text>`+`<style>` decode with `1024..4096` clamping, animated WebP & GIF multi-frame decode from memory (file deletable while buffer alive), magic-byte misnamed file decode, Unicode path load/save, read-only & SVG & animated overwrite rejection, lossless JPEG & PNG & WebP rotation save, corrupted/0-byte file safety, and `libheif` decoder initialization check.
- [ ] **Step 2:** Implement `codec_wic`, `codec_heif`, `codec_webp`, `codec_svg`, and `image_loader` (all reading via memory buffers so disk handles close immediately; atomic writes via sibling temp files + `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`).
- [ ] **Step 3:** Build and run `ctest --preset msvc-release -R CodecsAndLoader --output-on-failure`. Expected: PASS.
- [ ] **Step 4:** Commit.

---

### Task 5: `viewra_core` Camera Physics & Single-Image Async Cache/Rotation Coordinator

**Files:**
- Create: `src/core/camera.hpp`, `src/core/camera.cpp`
- Create: `src/core/image_cache.hpp`, `src/core/image_cache.cpp`
- Test: `tests/test_camera_zoom.cpp`, `tests/test_image_cache.cpp`

**Interfaces:**
- Consumes: `image_loader.hpp`
- Produces:
  - `viewra::Camera` (`set_viewport`, `set_image_size`, `set_fill_viewport_on_fit`, `fit_to_window`, `zoom_actual_size`, `zoom_in`, `zoom_out`, `toggle_fit_actual`, `wheel_zoom`, `step_animation(dt)`, `pan_by(dx, dy)`, `is_pixel_sharp()`, `image_to_viewport`, `viewport_to_image`, `can_zoom_in`, `can_zoom_out`, `can_pan`)
  - `viewra::WheelNavAccumulator` (`add_delta(delta, now_ms) -> int` returning `-1`, `0`, or `+1`)
  - `viewra::ImageCacheManager` (`load_image`, `request_rotation`, `wait_for_save`, `flush_pending_saves`, `cancel_active_load`, `invalidate`, `shutdown`, callback hooks `on_loaded`, `on_failed`, `on_rotated`)

- [ ] **Step 1:** Write `tests/test_camera_zoom.cpp` (fit scale windowed ≤ 1.0 vs fullscreen > 1.0, log-space animation convergence, cursor anchor invariance, pan clamping, `>= 4.0` nearest-neighbor switch, wheel nav 120-detent + 250 ms reset) and `tests/test_image_cache.cpp` (generation cancellation, 4×90° debounce coalescing to zero write, deferred reload while save active, delete wait, clean shutdown flush).
- [ ] **Step 2:** Implement `camera.hpp/.cpp` and `image_cache.hpp/.cpp` (using Win32 `CreateThreadpool` max `clamp(cpu, 2, 4)` + timer queue / waitable debounce).
- [ ] **Step 3:** Build and run `ctest --preset msvc-release -R "CameraZoom|ImageCache" --output-on-failure`. Expected: PASS.
- [ ] **Step 4:** Commit.

---

### Task 6: `viewra_win32` OS Integration — Settings, HKCU File Assoc, Named-Pipe IPC, Shell Ops & DWM Theme

**Files:**
- Create: `src/win32/win_utils.hpp`, `src/win32/win_utils.cpp`
- Create: `src/win32/settings.hpp`, `src/win32/settings.cpp`
- Create: `src/win32/file_assoc.hpp`, `src/win32/file_assoc.cpp`
- Create: `src/win32/ipc.hpp`, `src/win32/ipc.cpp`
- Create: `src/win32/shell_ops.hpp`, `src/win32/shell_ops.cpp`
- Create: `src/win32/dwm_theme.hpp`, `src/win32/dwm_theme.cpp`
- Test: `tests/test_settings_and_assoc.cpp`, `tests/test_ipc.cpp`

**Interfaces:**
- Produces:
  - `viewra::win32::SettingsManager` (`HKCU\Software\Viewra\Viewra` default or custom test root; all 7 settings + `"VRW1"` tagged `WINDOWPLACEMENT` + change listeners)
  - `viewra::win32::FileAssociationManager` (14 per-format ProgIds, `Capabilities`, `RegisteredApplications`, `Applications\Viewra.exe`, `OpenWithList`, `get_integration_state`, `get_extensions_overridden_by_user_choice`, `open_windows_default_apps`)
  - `viewra::win32::IpcServer`, `try_send_to_primary`, `PrimaryElectionLock`, `default_ipc_server_name`, `activate_windows_window`
  - `viewra::win32::move_to_recycle_bin`, `show_in_explorer`, `open_file_dialog`, `save_file_dialog`, `copy_text_to_clipboard`, `copy_image_to_clipboard`, `read_clipboard_image_or_file`
  - `viewra::win32::is_windows_apps_dark_mode`, `apply_dwm_titlebar_theme`, `is_reduced_motion_enabled`

- [ ] **Step 1:** Write `tests/test_settings_and_assoc.cpp` (using isolated `Software\Viewra_UnitTest` registry root with automatic cleanup; tests all 7 settings, legacy untagged geometry blob fallback, per-format ProgId apply/remove, non-Viewra default preservation) and `tests/test_ipc.cpp` (unique test pipe name, UTF-8 Vietnamese path round-trip + `"OK\n"` ACK, malformed JSON tolerance, primary election lock).
- [ ] **Step 2:** Implement all 6 modules in `src/win32/`.
- [ ] **Step 3:** Build and run `ctest --preset msvc-release -R "SettingsAndAssoc|Ipc" --output-on-failure`. Expected: PASS.
- [ ] **Step 4:** Commit.

---

### Task 7: `viewra_ui` Graphics Core — Shared D3D11/D2D1.3, Fluent 2 Theme, 23 SVG Icons, Mini Widgets & Layered Popups

**Files:**
- Create: `src/ui/theme.hpp`, `src/ui/theme.cpp`
- Create: `src/ui/icons.hpp`, `src/ui/icons.cpp`
- Create: `src/ui/render_context.hpp`, `src/ui/render_context.cpp`
- Create: `src/ui/fluent_widgets.hpp`, `src/ui/fluent_widgets.cpp`
- Create: `src/ui/layered_popup.hpp`, `src/ui/layered_popup.cpp`

**Interfaces:**
- Consumes: `win32/dwm_theme.hpp`, `win32/settings.hpp`
- Produces:
  - `viewra::ui::ThemePalette` (all 30 Dark & Light tokens in `D2D1_COLOR_F` + `COLORREF`), `ThemeManager` (live `WM_SETTINGCHANGE` OS sync + tracked HWNDs)
  - `viewra::ui::IconId` (all 19 UI icons + 4 control glyphs), `IconRenderer` (`ID2D1DeviceContext5::CreateSvgDocument` + cached offscreen `ID2D1Bitmap1` keyed by `(id, rgba, px_size)`)
  - `viewra::ui::RenderContext` (shared `ID3D11Device`, `ID2D1Device5`, `IDWriteFactory3`, `CreateSwapChainForHwnd`, device-lost recovery)
  - `viewra::ui::FluentRenderer` & lightweight widget helpers (`Button`, `IconButton`, `PresetChip`, `CheckBox`, `ComboBox`, `TabBar`, `ScrollBar`, `Card`, `FlatAngleSlider`, `LoadingSpinner`, 150 ms color animation respecting reduced-motion, 2 px keyboard focus ring)
  - `viewra::ui::EditMenuPopup`, `ComboPopup`, `FluentToolTip` (`WS_EX_LAYERED` + `UpdateLayeredWindow` premultiplied D2D bitmap with 6–8 px corners and soft shadow)

- [ ] **Step 1:** Implement `theme.hpp/.cpp` with exact 30 tokens from `04-design-system-colors.md` and `icons.hpp/.cpp` with exact 19+4 SVG definitions from `03-icons-svg.md`.
- [ ] **Step 2:** Implement `render_context.hpp/.cpp`, `fluent_widgets.hpp/.cpp`, and `layered_popup.hpp/.cpp`.
- [ ] **Step 3:** Build `viewra_ui` and verify zero `/W4` warnings and clean link.
- [ ] **Step 4:** Commit.

---

### Task 8: `viewra_ui` Main Viewer — `ImageCanvas`, `InfoPanel`, `MainWindow`, `WindowCoordinator` & `WinMain`

**Files:**
- Create: `src/ui/image_canvas.hpp`, `src/ui/image_canvas.cpp`
- Create: `src/ui/info_panel.hpp`, `src/ui/info_panel.cpp`
- Create: `src/ui/main_window.hpp`, `src/ui/main_window.cpp`
- Create: `src/app/window_coordinator.hpp`, `src/app/window_coordinator.cpp`
- Modify: `src/app/main.cpp`

**Interfaces:**
- Consumes: `core/camera.hpp`, `core/image_cache.hpp`, `win32/*`, `ui/render_context.hpp`, `ui/theme.hpp`, `ui/icons.hpp`, `ui/fluent_widgets.hpp`, `ui/layered_popup.hpp`
- Produces: Complete functioning `Viewra.exe` main viewer window with DXGI Flip-Model SwapChain, GPU `ImageCanvas` (inertial zoom, pan, nearest ≥400%, animated GIF/WebP), 42 px responsive `BottomToolbar` (`<720px`, `<560px`), 284 px collapsible `InfoPanel` (selectable text + Ctrl+C), EmptyOverlay, LoadingSpinner, ToastPill, Fullscreen (`F11`), Drag & Drop (`WM_DROPFILES`), all 23 keyboard shortcuts, single-process multi-window `WindowCoordinator`, and `VIEWRA_SELF_TEST_OUT` smoke harness.

- [ ] **Step 1:** Implement `image_canvas.hpp/.cpp` and `info_panel.hpp/.cpp`.
- [ ] **Step 2:** Implement `main_window.hpp/.cpp`, `window_coordinator.hpp/.cpp`, and full `src/app/main.cpp`.
- [ ] **Step 3:** Build `Viewra.exe` and run `VIEWRA_SELF_TEST_OUT` smoke test to verify executable launches, loads PNG + initializes `libheif`, and exits `0`.
- [ ] **Step 4:** Commit.

---

### Task 9: `viewra_ui` Modal Dialogs — Settings, Notice/Confirm, Resize, Crop & Transform

**Files:**
- Create: `src/ui/settings_dialog.hpp`, `src/ui/settings_dialog.cpp`
- Create: `src/ui/edit_dialogs.hpp`, `src/ui/edit_dialogs.cpp`
- Modify: `src/ui/main_window.cpp` (wire EditMenu, Settings, ConfirmDialog, Resize, Crop, Transform actions)

**Interfaces:**
- Consumes: `core/image_ops.hpp`, `core/image_loader.hpp`, `win32/settings.hpp`, `win32/file_assoc.hpp`, `ui/fluent_widgets.hpp`, `ui/layered_popup.hpp`
- Produces:
  - `show_notice_dialog`, `show_confirm_dialog` (ConfirmDialog for Recycle Bin delete)
  - `show_settings_dialog` (2 tabs: General with 5 cards + live-apply; Integration with 3-column 14-row scrollable table, Select All / Deselect All / Apply / Default Apps + UserChoice warning)
  - `show_resize_dialog` (3 flat themed native `EDIT` controls + aspect lock + 6 percentage chips `25..200%` + Overwrite/Save As)
  - `show_crop_dialog` (GPU `CropCanvas` + 8 handles + 3×3 guides + 11 aspect ratio chips + live Output label + Reset)
  - `show_transform_dialog` (GPU `TransformCanvas` + Rotate Left/Right/Flip/Mirror + 9×9/3×3 guides + `FlatAngleSlider` `-180°..+180°` + live Angle badge & Output label + Reset)

- [ ] **Step 1:** Implement `settings_dialog.hpp/.cpp` (`NoticeDialog`, `ConfirmDialog`, `SettingsDialog`).
- [ ] **Step 2:** Implement `edit_dialogs.hpp/.cpp` (`ResizeDialog`, `CropDialog`, `TransformDialog`).
- [ ] **Step 3:** Wire all dialogs into `main_window.cpp` (including animation pause/resume and synchronous rotation flush before edits).
- [ ] **Step 4:** Build `Viewra.exe` and run full `ctest --preset msvc-release`.
- [ ] **Step 5:** Commit.

---

### Task 10: Release Packaging, `/DELAYLOAD:heif.dll` Verification, Inno Setup 7 Installer & End-to-End QA

**Files:**
- Create: `installer/viewra.iss`
- Create: `build_release.ps1` (reproducible MSVC + Ninja + `dist/Viewra` staging + Inno Setup 7 compile script)

- [ ] **Step 1:** Verify `dumpbin /dependents` and `dumpbin /imports` on Release `Viewra.exe` confirm `heif.dll` is in the **Delay Load Imports** section (never eagerly loaded) and no Qt/Python/WebView2 dependencies exist.
- [ ] **Step 2:** Stage `dist/Viewra/` (`Viewra.exe` + runtime codec DLLs) and run `VIEWRA_SELF_TEST_OUT` + real test images (PNG, JPEG, WebP, SVG, animated GIF, HEIC) verification.
- [ ] **Step 3:** Create `installer/viewra.iss` (preserving AppId `{8D4F6C2A-9B3E-4E71-A2C5-6E1F8A3B9D40}`) and compile `dist/Viewra-Setup-1.0.0.exe` via Inno Setup 7 (`ISCC.exe`).
- [ ] **Step 4:** Run full `ctest --preset msvc-release --output-on-failure`, measure binary sizes & cold-start self-test time, and commit final release packaging.
