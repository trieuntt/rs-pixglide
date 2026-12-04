# Port Map — Viewra-rs

> **Goal:** 100% pure-Rust native Windows 10/11 port of Viewra (`D:\Project\Viewra project`) at `D:\Project\Viewra-rs`.
> **ADRs:** See [DECISIONS.md](DECISIONS.md) (`ADR-001` .. `ADR-007`).
> **Architecture:** See [DESIGN.md](DESIGN.md).
> **Terminology:** See [GLOSSARY.md](GLOSSARY.md).

## Progress Summary
- **Current Wave:** All 4 Waves Complete — Final Release Built & Verified (`2026-12-02`)
- **Completed Units:** 28 / 28
- **Test Parity:** 52 / 52 workspace tests passing (`37` `viewra-core` + `7` `viewra-win32` + `7` `viewra-ui` + `1` `viewra-app`) + staged `VIEWRA_SELF_TEST_OUT` smoke test **PASS**
- **Release Artifacts (15 formats — Camera RAW removed per user request):**
  - `target/release/Viewra.exe` & `dist/Viewra/Viewra.exe` (`18,867,712` bytes / ~17.99 MB, standalone single `.exe`, 0 external codec/CRT DLLs)
  - `dist/Viewra-1.0.0-portable-x64.zip` (`7,313,041` bytes / ~6.97 MB)
  - `dist/Viewra-Setup-1.0.0.exe` (`7,565,336` bytes / ~7.21 MB, Inno Setup 7)

---

## Wave 1 — `crates/viewra-core` (Headless Core, 25 Codecs & Math)

| Unit ID | Reference C++ Source (`D:\Project\Viewra project\`) | Target Rust Module | State | Verification |
|---|---|---|---|---|
| `core-scaffold` | `CMakeLists.txt`, `src/core/types.hpp` | `Cargo.toml`, `viewra-core/src/{lib,types,error}.rs` | `done` | Unit tests for `ImageBuffer` bounds/caps, extension tables, `format_file_size` |
| `core-natural-sort` | `src/core/natural_sort.{hpp,cpp}` | `viewra-core/src/natural_sort.rs` | `done` | Windows `StrCmpLogicalW` parity tests vs C++ natural sort cases |
| `core-exif` | `src/core/exif.{hpp,cpp}` | `viewra-core/src/exif.rs` | `done` | TIFF/JPEG EXIF parse (LE/BE), orientation cycles, lossless APP1 patch & JFIF offset tests |
| `core-color` | `lcms2` usage across `src/core/` | `viewra-core/src/color.rs` | `done` | ICC v2/v4 `mluc` Display P3 & sRGB XYZ detection + `moxcms` conversion tests |
| `core-ops` | `src/core/image_ops.{hpp,cpp}` | `viewra-core/src/ops.rs` | `done` | Orientation 1..8, rot90, flip, crop, Lanczos3 resize, `rotated_bounding_size`, transform, alpha flatten/premultiply |
| `core-camera` | `src/core/camera.{hpp,cpp}` | `viewra-core/src/camera.rs` | `done` | Sub-pixel anchor zoom, log-space inertia, pan clamp, pixel-sharp threshold, `WheelNavAccumulator` |
| `core-codecs-raster` | `src/core/codec_jpeg.*`, `src/core/codec_wic.*` | `viewra-core/src/codecs/raster.rs` | `done` | Pure-Rust decode/encode JPG (4:4:4/4:2:0), PNG (`iCCP`/`eXIf`/exact IEND), BMP, TIFF (Deflate), GIF (static + anim), ICO |
| `core-codecs-modern` | `src/core/codec_webp.*`, `codec_jxl.*`, `codec_svg.*` | `viewra-core/src/codecs/{webp,avif,jxl,svg}.rs` | `done` | Static/anim WebP (`image-webp`) & JXL (`jxl-oxide`), pure-Rust AVIF (`av1oxide`), SVG (`resvg` + CSS + 1024px clamp) |
| `core-codecs-raw-heif` | `src/core/codec_heif.*` | `viewra-core/src/codecs/heif.rs` | `done` | Dynamic `libheif` (`libloading`) / Windows WIC HEIC fallback (Camera RAW removed per user request) |
| `core-loader-cache` | `src/core/image_loader.*`, `src/core/image_cache.*` | `viewra-core/src/{loader,cache}.rs` | `done` | Magic sniff, zero-lock read, atomic save (`ReplaceFileW`), lossless rotation, `WorkerPool` + `ImageCacheManager` debounce & UAF-free shutdown |

**Wave 1 Checkpoint Gate:** `cargo fmt --all -- --check` (pass), `cargo clippy --workspace --all-targets -- -D warnings` (pass, 0 warnings), `cargo test -p viewra-core` (38/38 passed).

---

## Wave 2 — `crates/viewra-win32` (OS Integration, Settings & IPC)

| Unit ID | Reference C++ Source | Target Rust Module | State | Verification |
|---|---|---|---|---|
| `win32-utils` | `src/win32/win_utils.{hpp,cpp}` | `viewra-win32/src/utils.rs` | `done` | UTF-16 helpers, `RtlGetVersion` build number, exe path, home dir, RAII `OwnedHandle`/`OwnedHKey` |
| `win32-settings` | `src/win32/settings.{hpp,cpp}` | `viewra-win32/src/settings.rs` | `done` | Isolated HKCU test root round-trip for all 7 settings + `VRW1` geometry magic + legacy Qt blob guard + callbacks |
| `win32-dwm` | `src/win32/dwm_theme.{hpp,cpp}` | `viewra-win32/src/dwm.rs` | `done` | `AppsUseLightTheme`, Win10/11 DWM titlebar dark/caption/text apply, reduced motion |
| `win32-ipc` | `src/win32/ipc.{hpp,cpp}` | `viewra-win32/src/ipc.rs` | `done` | Named pipe `{"path"}\n` -> `OK\n` Unicode round-trip, `PrimaryElectionLock`, 8-client burst test, SDDL current-user ACL |
| `win32-file-assoc` | `src/win32/file_assoc.{hpp,cpp}` | `viewra-win32/src/file_assoc.rs` | `done` | Isolated HKCU classes root sync, 25 ProgIDs, Open With, foreign default preservation, `UserChoice`/`UserChoiceLatest` check |
| `win32-shell` | `src/win32/shell_ops.{hpp,cpp}` | `viewra-win32/src/shell.rs` | `done` | Clipboard `CF_UNICODETEXT` & `CF_DIB`/`CF_BITMAP` round-trip, `IFileOpenDialog`/`IFileSaveDialog`, `IFileOperation` Recycle Bin, Explorer reveal |

**Wave 2 Checkpoint Gate:** `cargo fmt --all -- --check` (pass), `cargo clippy --workspace --all-targets -- -D warnings` (pass, 0 warnings), `cargo test -p viewra-win32` (7/7 passed).

---

## Wave 3 — `crates/viewra-ui` (Direct3D11 / Direct2D 1.3 Fluent 2 UI)

| Unit ID | Reference C++ Source | Target Rust Module | State | Verification |
|---|---|---|---|---|
| `ui-theme` | `src/ui/theme.{hpp,cpp}`, `docs/design-system.md` | `viewra-ui/src/theme.rs` | `done` | Exact hex/alpha token parity tests (Dark + Light, all 30 tokens) |
| `ui-render-context` | `src/ui/render_context.{hpp,cpp}` | `viewra-ui/src/render_context.rs` | `done` | D3D11/D2D1Factory6/DWriteFactory3 init, ClearType DPI rules, device-lost listener |
| `ui-icons` | `src/ui/icons.{hpp,cpp}` | `viewra-ui/src/icons.rs` | `done` | All 21 icons × 5 optical grids (`16/20/24/32/48 px` = 105 SVG variants) verified on GPU |
| `ui-widgets` | `src/ui/fluent_widgets.{hpp,cpp}` | `viewra-ui/src/widgets.rs` | `done` | Buttons (`Regular 400`), ZoomPill, PresetChip, ComboBox, Checkbox, Inputs, TabBar, angle slider, focus ring |
| `ui-popup` | `src/ui/layered_popup.{hpp,cpp}` | `viewra-ui/src/popup.rs` | `done` | `UpdateLayeredWindow` grayscale text, PopupMenu mouse-up commit, FluentToolTip |
| `ui-canvas` | `src/ui/image_canvas.{hpp,cpp}` | `viewra-ui/src/canvas.rs` | `done` | Zero-copy PBGRA8888 `ID2D1Bitmap1`, `HIGH_QUALITY_CUBIC` / `LINEAR` / Nearest >=400%, O(1) GPU rot, GPU preview downscale |
| `ui-info-panel` | `src/ui/info_panel.{hpp,cpp}` | `viewra-ui/src/info_panel.rs` | `done` | Collapsible 284 DIP panel, `FILE DETAILS` + `EXIF METADATA`, text selection & copy |
| `ui-dialogs-edit` | `src/ui/edit_dialogs.{hpp,cpp}` | `viewra-ui/src/dialogs/{resize,crop,transform}.rs` | `done` | Resize (Lanczos3+presets+D2D inputs+Tab sync), Crop (8 handles + 11 ratios), Transform (`-180..+180` auto-crop) |
| `ui-dialogs-settings` | `src/ui/settings_dialog.{hpp,cpp}` | `viewra-ui/src/dialogs/settings.rs` | `done` | Tabbed Settings + 25-format Windows Integration table + Notice/Confirm dialogs + orphan `WM_LBUTTONUP` guard |
| `ui-main-window` | `src/ui/main_window.{hpp,cpp}` | `viewra-ui/src/main_window.rs` | `done` | 42 DIP toolbar (13 btns), shortcuts, fullscreen, modal guard, toast, spinner, synchronous `WM_CAPTURECHANGED` parity |

**Wave 3 Checkpoint Gate:** `cargo fmt --all -- --check` (pass), `cargo clippy --workspace --all-targets -- -D warnings` (pass, 0 warnings), `cargo test -p viewra-ui` (7/7 passed).

---

## Wave 4 — `crates/viewra-app` & Packaging

| Unit ID | Reference C++ Source | Target Rust Module | State | Verification |
|---|---|---|---|---|
| `app-coordinator-main` | `src/app/{window_coordinator.*,main.cpp}`, `assets/viewra.rc` | `viewra-app/{build.rs,src/main.rs,src/coordinator.rs}`, `assets/viewra.{rc,ico,png,manifest}` | `done` | `smoke_parity` test passes, `VIEWRA_SELF_TEST_OUT` passes, single-process multi-window coordinator, embedded icon/manifest, static `mimalloc` |
| `app-packaging` | `stage_release.bat`, `installer/viewra.iss`, `THIRD_PARTY_LICENSES.txt` | `scripts/stage_release.ps1`, `installer/viewra.iss`, `THIRD_PARTY_LICENSES.txt` | `done` | Staged `dist\Viewra\Viewra.exe` passes self-test, `Viewra-1.0.0-portable-x64.zip` + Inno Setup 7 `Viewra-Setup-1.0.0.exe` compiled cleanly |

**Wave 4 Final Gate:** `cargo fmt --all -- --check` (PASS), `cargo clippy --workspace --all-targets -- -D warnings` (PASS, 0 warnings), `cargo test --workspace` (53/53 PASS), runtime `unwrap`/`expect`/`panic!` audit (`0` hits), staged `dist\Viewra\Viewra.exe` `VIEWRA_SELF_TEST_OUT` (PASS), portable ZIP & Inno Setup 7 installer built cleanly.
