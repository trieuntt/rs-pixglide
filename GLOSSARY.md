# Domain Glossary — PixGlide (C++20) -> rs-pixglide (Rust)

Maintains consistent naming across all crates and sessions. Add new terms whenever a Wave introduces shared domain types.

| Original C++20 Term / Type | Meaning | Target Rust Name / Location |
|---|---|---|
| `pixglide::ImageBuffer` | Contiguous 32-bit `PBGRA8888` pixel buffer (premultiplied alpha if `has_alpha`, max `32768px` / `1 GiB`) | `pixglide_core::ImageBuffer` (`types.rs`) |
| `pixglide::ExifEntry` / `ExifData` | Parsed EXIF key-value display row + orientation `1..=8` | `pixglide_core::ExifEntry`, `ExifData` (`types.rs`, `exif.rs`) |
| `pixglide::ImageMetadata` | File name/path/size, dimensions, format label, color mode, mtime, animation flag, EXIF summary | `pixglide_core::ImageMetadata` (`types.rs`) |
| `pixglide::AnimationFrame` | Single decoded animation frame (`ImageBuffer` + `delay_ms`) | `pixglide_core::AnimationFrame` (`types.rs`) |
| `pixglide::LoadedImage` | Complete decode payload (`path`, `image`, `metadata`, `raw_bytes`, `anim_frames`, `anim_frames_complete`) | `pixglide_core::LoadedImage` (`types.rs`) |
| `pixglide::Camera` | Pure sub-pixel floating-point camera with log-space inertial zoom (`0.05..=20.0`) & pan clamping | `pixglide_core::Camera` (`camera.rs`) |
| `pixglide::WheelNavAccumulator` | Accumulates `120`-unit wheel detents into `-1`/`+1` navigation steps with `250 ms` decay | `pixglide_core::WheelNavAccumulator` (`camera.rs`) |
| `pixglide::WorkerPool` | Shared background worker pool for image decode, prefetch, and debounced saves | `pixglide_core::WorkerPool` (`cache.rs`) |
| `pixglide::ImageCacheManager` | Per-window LRU cache + adjacent prefetch + debounced lossless rotation persistence | `pixglide_core::ImageCacheManager` (`cache.rs`) |
| `pixglide::win32::SettingsManager` | Typed HKCU `Software\PixGlide\Settings` persistence with change subscribers | `pixglide_win32::SettingsManager` (`settings.rs`) |
| `pixglide::win32::PrimaryElectionLock` | Named mutex coalescing concurrent Explorer launches into one primary process | `pixglide_win32::PrimaryElectionLock` (`ipc.rs`) |
| `pixglide::win32::IpcServer` | Async Named Pipe listener (`PixGlide_IPC_<safe_user>`) accepting `{"path"}\n` and replying `OK\n` | `pixglide_win32::IpcServer` (`ipc.rs`) |
| `pixglide::win32::FileAssociationManager` | Per-user HKCU `PixGlide.Image.<ext>` + Explorer `Open with` + `UserChoice` inspector | `pixglide_win32::FileAssociationManager` (`file_assoc.rs`) |
| `pixglide::ui::ThemePalette` / `ThemeManager` | Calibrated Windows 11 Fluent 2 Dark/Light token set + OS theme sync | `pixglide_ui::ThemePalette`, `ThemeManager` (`theme.rs`) |
| `pixglide::ui::RenderContext` / `WindowRenderTarget` | Shared D3D11/DXGI/D2D1Factory6/DWriteFactory3 + per-window swapchain & ClearType params | `pixglide_ui::RenderContext`, `WindowRenderTarget` (`render_context.rs`) |
| `pixglide::ui::IconId` / `IconRenderer` | 21 UI icons authored across 5 optical grids (`16, 20, 24, 32, 48 px`) | `pixglide_ui::IconId`, `IconRenderer` (`icons.rs`) |
| `pixglide::ui::ImageCanvas` | GPU viewport canvas with zero-copy `ID2D1Bitmap1`, HQ Cubic / Nearest, O(1) visual rot, anim | `pixglide_ui::ImageCanvas` (`canvas.rs`) |
| `pixglide::ui::InfoPanel` | Collapsible right-side `Image Properties` panel with selectable EXIF copy | `pixglide_ui::InfoPanel` (`info_panel.rs`) |
| `pixglide::ui::FluentToolTip` / `PopupMenu` | Per-pixel alpha `UpdateLayeredWindow` floating popups with grayscale DirectWrite | `pixglide_ui::FluentToolTip`, `PopupMenu` (`popup.rs`) |
| `pixglide::ui::MainWindow` | Primary `PixGlideMainWindow` (46 DIP toolbar, 12 controls, titlebar Settings, shortcuts, modal guard, toast) | `pixglide_ui::MainWindow` (`main_window.rs`) |
| `pixglide::app::WindowCoordinator` | Single-process multi-window manager owning shared GPU device, worker pool, IPC server & windows | `pixglide_app::WindowCoordinator` (`coordinator.rs`) |
| `PIXGLIDE_SELF_TEST_OUT` | Headless CI self-test env hook verifying round-trip save/load, decoders & `mimalloc` | Same env var name in `pixglide-app/src/main.rs` |
