# Port Map — rs-pixglide

> **Goal:** 100% pure-Rust native Windows 10/11 port of PixGlide (`D:\Project\PixGlide project`) at `D:\Project\rs-pixglide`.
> **ADRs:** See [DECISIONS.md](DECISIONS.md) (`ADR-001` .. `ADR-007`).
> **Architecture:** See [DESIGN.md](DESIGN.md).
> **Terminology:** See [GLOSSARY.md](GLOSSARY.md).

## Progress Summary
- **Current Wave:** All 4 Waves Complete — Final Release Built & Verified (`2026-12-02`)
- **Completed Units:** 28 / 28
- **Test Parity:** 52 / 52 workspace tests passing (`37` `pixglide-core` + `7` `pixglide-win32` + `7` `pixglide-ui` + `1` `pixglide-app`) + staged `PIXGLIDE_SELF_TEST_OUT` smoke test **PASS**
- **Release Artifacts (15 formats — Camera RAW removed per user request):**
  - `target/release/PixGlide.exe` & `dist/PixGlide/PixGlide.exe` (`18,867,712` bytes / ~17.99 MB, standalone single `.exe`, 0 external codec/CRT DLLs)
  - `dist/PixGlide-1.0.0-portable-x64.zip` (`7,313,041` bytes / ~6.97 MB)
  - `dist/PixGlide-Setup-1.0.0.exe` (`7,565,336` bytes / ~7.21 MB, Inno Setup 7)

---

## Wave 1 — `crates/pixglide-core` (Headless Core, 25 Codecs & Math)

| Unit ID | Reference C++ Source (`D:\Project\PixGlide project\`) | Target Rust Module | State | Verification |
|---|---|---|---|---|
| `core-scaffold` | `CMakeLists.txt`, `src/core/types.hpp` | `Cargo.toml`, `pixglide-core/src/{lib,types,error}.rs` | `done` | Unit tests for `ImageBuffer` bounds/caps, extension tables, `format_file_size` |
| `core-natural-sort` | `src/core/natural_sort.{hpp,cpp}` | `pixglide-core/src/natural_sort.rs` | `done` | Windows `StrCmpLogicalW` parity tests vs C++ natural sort cases |
| `core-exif` | `src/core/exif.{hpp,cpp}` | `pixglide-core/src/exif.rs` | `done` | TIFF/JPEG EXIF parse (LE/BE), orientation cycles, lossless APP1 patch & JFIF offset tests |
| `core-color` | `lcms2` usage across `src/core/` | `pixglide-core/src/color.rs` | `done` | ICC v2/v4 `mluc` Display P3 & sRGB XYZ detection + `moxcms` conversion tests |
| `core-ops` | `src/core/image_ops.{hpp,cpp}` | `pixglide-core/src/ops.rs` | `done` | Orientation 1..8, rot90, flip, crop, Lanczos3 resize, `rotated_bounding_size`, transform, alpha flatten/premultiply |
| `core-camera` | `src/core/camera.{hpp,cpp}` | `pixglide-core/src/camera.rs` | `done` | Sub-pixel anchor zoom, log-space inertia, pan clamp, pixel-sharp threshold, `WheelNavAccumulator` |
| `core-codecs-raster` | `src/core/codec_jpeg.*`, `src/core/codec_wic.*` | `pixglide-core/src/codecs/raster.rs` | `done` | Pure-Rust decode/encode JPG (4:4:4/4:2:0), PNG (`iCCP`/`eXIf`/exact IEND), BMP, TIFF (Deflate), GIF (static + anim), ICO |
| `core-codecs-modern` | `src/core/codec_webp.*`, `codec_jxl.*`, `codec_svg.*` | `pixglide-core/src/codecs/{webp,avif,jxl,svg}.rs` | `done` | Static/anim WebP (`image-webp`) & JXL (`jxl-oxide`), pure-Rust AVIF (`av1oxide`), SVG (`resvg` + CSS + 1024px clamp) |
| `core-codecs-raw-heif` | `src/core/codec_heif.*` | `pixglide-core/src/codecs/heif.rs` | `done` | Dynamic `libheif` (`libloading`) / Windows WIC HEIC fallback (Camera RAW removed per user request) |
| `core-loader-cache` | `src/core/image_loader.*`, `src/core/image_cache.*` | `pixglide-core/src/{loader,cache}.rs` | `done` | Magic sniff, zero-lock read, atomic save (`ReplaceFileW`), lossless rotation, `WorkerPool` + `ImageCacheManager` debounce & UAF-free shutdown |

**Wave 1 Checkpoint Gate:** `cargo fmt --all -- --check` (pass), `cargo clippy --workspace --all-targets -- -D warnings` (pass, 0 warnings), `cargo test -p pixglide-core` (38/38 passed).

---

## Wave 2 — `crates/pixglide-win32` (OS Integration, Settings & IPC)

| Unit ID | Reference C++ Source | Target Rust Module | State | Verification |
|---|---|---|---|---|
| `win32-utils` | `src/win32/win_utils.{hpp,cpp}` | `pixglide-win32/src/utils.rs` | `done` | UTF-16 helpers, `RtlGetVersion` build number, exe path, home dir, RAII `OwnedHandle`/`OwnedHKey` |
| `win32-settings` | `src/win32/settings.{hpp,cpp}` | `pixglide-win32/src/settings.rs` | `done` | Isolated HKCU test root round-trip for all 7 settings + `PGW1` geometry magic + legacy Qt blob guard + callbacks |
| `win32-dwm` | `src/win32/dwm_theme.{hpp,cpp}` | `pixglide-win32/src/dwm.rs` | `done` | `AppsUseLightTheme`, Win10/11 DWM titlebar dark/caption/text apply, reduced motion |
| `win32-ipc` | `src/win32/ipc.{hpp,cpp}` | `pixglide-win32/src/ipc.rs` | `done` | Named pipe `{"path"}\n` -> `OK\n` Unicode round-trip, `PrimaryElectionLock`, 8-client burst test, SDDL current-user ACL |
| `win32-file-assoc` | `src/win32/file_assoc.{hpp,cpp}` | `pixglide-win32/src/file_assoc.rs` | `done` | Isolated HKCU registration, Open With, foreign default preservation, and scoped Default Apps links |
| `win32-shell` | `src/win32/shell_ops.{hpp,cpp}` | `pixglide-win32/src/shell.rs` | `done` | Clipboard `CF_UNICODETEXT` & `CF_DIB`/`CF_BITMAP` round-trip, `IFileOpenDialog`/`IFileSaveDialog`, `IFileOperation` Recycle Bin, Explorer reveal |

**Wave 2 Checkpoint Gate:** `cargo fmt --all -- --check` (pass), `cargo clippy --workspace --all-targets -- -D warnings` (pass, 0 warnings), `cargo test -p pixglide-win32` (7/7 passed).

---

## Wave 3 — `crates/pixglide-ui` (Direct3D11 / Direct2D 1.3 Fluent 2 UI)

| Unit ID | Reference C++ Source | Target Rust Module | State | Verification |
|---|---|---|---|---|
| `ui-theme` | `src/ui/theme.{hpp,cpp}`, `docs/design-system.md` | `pixglide-ui/src/theme.rs` | `done` | Exact hex/alpha token parity tests (Dark + Light, all 30 tokens) |
| `ui-render-context` | `src/ui/render_context.{hpp,cpp}` | `pixglide-ui/src/render_context.rs` | `done` | D3D11/D2D1Factory6/DWriteFactory3 init, ClearType DPI rules, device-lost listener |
| `ui-icons` | `src/ui/icons.{hpp,cpp}` | `pixglide-ui/src/icons.rs` | `done` | All 21 icons × 5 optical grids (`16/20/24/32/48 px` = 105 SVG variants) verified on GPU |
| `ui-widgets` | `src/ui/fluent_widgets.{hpp,cpp}` | `pixglide-ui/src/widgets.rs` | `done` | Buttons (`Regular 400`), ZoomPill, PresetChip, ComboBox, Checkbox, Inputs, TabBar, angle slider, focus ring |
| `ui-popup` | `src/ui/layered_popup.{hpp,cpp}` | `pixglide-ui/src/popup.rs` | `done` | `UpdateLayeredWindow` grayscale text, PopupMenu mouse-up commit, FluentToolTip |
| `ui-canvas` | `src/ui/image_canvas.{hpp,cpp}` | `pixglide-ui/src/canvas.rs` | `done` | Zero-copy PBGRA8888 `ID2D1Bitmap1`, `HIGH_QUALITY_CUBIC` / `LINEAR` / Nearest >=400%, O(1) GPU rot, GPU preview downscale |
| `ui-info-panel` | `src/ui/info_panel.{hpp,cpp}` | `pixglide-ui/src/info_panel.rs` | `done` | Collapsible 284 DIP panel, `FILE DETAILS` + `EXIF METADATA`, text selection & copy |
| `ui-dialogs-edit` | `src/ui/edit_dialogs.{hpp,cpp}` | `pixglide-ui/src/dialogs/{resize,crop,transform}.rs` | `done` | Resize (Lanczos3+presets+D2D inputs+Tab sync), Crop (8 handles + 11 ratios), Transform (`-180..+180` auto-crop) |
| `ui-dialogs-settings` | `src/ui/settings_dialog.{hpp,cpp}` | `pixglide-ui/src/dialogs/settings.rs` | `done` | Tabbed Settings + Windows integration switch and Default Apps button + Notice/Confirm dialogs + orphan `WM_LBUTTONUP` guard |
| `ui-main-window` | `src/ui/main_window.{hpp,cpp}` | `pixglide-ui/src/main_window.rs` | `done` | 46 DIP toolbar (12 controls), titlebar Settings, shortcuts, fullscreen, modal guard, toast, spinner, synchronous `WM_CAPTURECHANGED` parity |

**Wave 3 Checkpoint Gate:** `cargo fmt --all -- --check` (pass), `cargo clippy --workspace --all-targets -- -D warnings` (pass, 0 warnings), `cargo test -p pixglide-ui` (7/7 passed).

---

## Wave 4 — `crates/pixglide-app` & Packaging

| Unit ID | Reference C++ Source | Target Rust Module | State | Verification |
|---|---|---|---|---|
| `app-coordinator-main` | `src/app/{window_coordinator.*,main.cpp}`, `assets/pixglide.rc` | `pixglide-app/{build.rs,src/main.rs,src/coordinator.rs}`, `assets/pixglide.{rc,ico,png,manifest}` | `done` | `smoke_parity` test passes, `PIXGLIDE_SELF_TEST_OUT` passes, single-process multi-window coordinator, embedded icon/manifest, static `mimalloc` |
| `app-packaging` | `stage_release.bat`, `installer/pixglide.iss`, `THIRD_PARTY_LICENSES.txt` | `scripts/stage_release.ps1`, `installer/pixglide.iss`, `THIRD_PARTY_LICENSES.txt` | `done` | Staged `dist\PixGlide\PixGlide.exe` passes self-test, `PixGlide-1.0.0-portable-x64.zip` + Inno Setup 7 `PixGlide-Setup-1.0.0.exe` compiled cleanly |

**Wave 4 Final Gate:** `cargo fmt --all -- --check` (PASS), `cargo clippy --workspace --all-targets -- -D warnings` (PASS, 0 warnings), `cargo test --workspace` (53/53 PASS), runtime `unwrap`/`expect`/`panic!` audit (`0` hits), staged `dist\PixGlide\PixGlide.exe` `PIXGLIDE_SELF_TEST_OUT` (PASS), portable ZIP & Inno Setup 7 installer built cleanly.
