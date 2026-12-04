# Domain Glossary — Viewra (C++20) -> Viewra-rs (Rust)

Maintains consistent naming across all crates and sessions. Add new terms whenever a Wave introduces shared domain types.

| Original C++20 Term / Type | Meaning | Target Rust Name / Location |
|---|---|---|
| `viewra::ImageBuffer` | Contiguous 32-bit `PBGRA8888` pixel buffer (premultiplied alpha if `has_alpha`, max `32768px` / `1 GiB`) | `viewra_core::ImageBuffer` (`types.rs`) |
| `viewra::ExifEntry` / `ExifData` | Parsed EXIF key-value display row + orientation `1..=8` | `viewra_core::ExifEntry`, `ExifData` (`types.rs`, `exif.rs`) |
| `viewra::ImageMetadata` | File name/path/size, dimensions, format label, color mode, mtime, animation flag, EXIF summary | `viewra_core::ImageMetadata` (`types.rs`) |
| `viewra::AnimationFrame` | Single decoded animation frame (`ImageBuffer` + `delay_ms`) | `viewra_core::AnimationFrame` (`types.rs`) |
| `viewra::LoadedImage` | Complete decode payload (`path`, `image`, `metadata`, `raw_bytes`, `anim_frames`, `anim_frames_complete`) | `viewra_core::LoadedImage` (`types.rs`) |
| `viewra::Camera` | Pure sub-pixel floating-point camera with log-space inertial zoom (`0.05..=20.0`) & pan clamping | `viewra_core::Camera` (`camera.rs`) |
| `viewra::WheelNavAccumulator` | Accumulates `120`-unit wheel detents into `-1`/`+1` navigation steps with `250 ms` decay | `viewra_core::WheelNavAccumulator` (`camera.rs`) |
| `viewra::WorkerPool` | Shared background worker pool for image decode, prefetch, and debounced saves | `viewra_core::WorkerPool` (`cache.rs`) |
| `viewra::ImageCacheManager` | Per-window LRU cache + adjacent prefetch + debounced lossless rotation persistence | `viewra_core::ImageCacheManager` (`cache.rs`) |
| `viewra::win32::SettingsManager` | Typed HKCU `Software\Viewra\Viewra` persistence with change subscribers | `viewra_win32::SettingsManager` (`settings.rs`) |
| `viewra::win32::PrimaryElectionLock` | Named mutex coalescing concurrent Explorer launches into one primary process | `viewra_win32::PrimaryElectionLock` (`ipc.rs`) |
| `viewra::win32::IpcServer` | Async Named Pipe listener (`Viewra_IPC_<safe_user>`) accepting `{"path"}\n` and replying `OK\n` | `viewra_win32::IpcServer` (`ipc.rs`) |
| `viewra::win32::FileAssociationManager` | Per-user HKCU `Viewra.Image.<ext>` + Explorer `Open with` + `UserChoice` inspector | `viewra_win32::FileAssociationManager` (`file_assoc.rs`) |
| `viewra::ui::ThemePalette` / `ThemeManager` | Calibrated Windows 11 Fluent 2 Dark/Light token set + OS theme sync | `viewra_ui::ThemePalette`, `ThemeManager` (`theme.rs`) |
| `viewra::ui::RenderContext` / `WindowRenderTarget` | Shared D3D11/DXGI/D2D1Factory6/DWriteFactory3 + per-window swapchain & ClearType params | `viewra_ui::RenderContext`, `WindowRenderTarget` (`render_context.rs`) |
| `viewra::ui::IconId` / `IconRenderer` | 21 UI icons authored across 5 optical grids (`16, 20, 24, 32, 48 px`) | `viewra_ui::IconId`, `IconRenderer` (`icons.rs`) |
| `viewra::ui::ImageCanvas` | GPU viewport canvas with zero-copy `ID2D1Bitmap1`, HQ Cubic / Nearest, O(1) visual rot, anim | `viewra_ui::ImageCanvas` (`canvas.rs`) |
| `viewra::ui::InfoPanel` | Collapsible right-side `Image Properties` panel with selectable EXIF copy | `viewra_ui::InfoPanel` (`info_panel.rs`) |
| `viewra::ui::FluentToolTip` / `PopupMenu` | Per-pixel alpha `UpdateLayeredWindow` floating popups with grayscale DirectWrite | `viewra_ui::FluentToolTip`, `PopupMenu` (`popup.rs`) |
| `viewra::ui::MainWindow` | Primary `ViewraMainWindow` (`42 DIP` toolbar, 13 buttons, shortcuts, modal guard, toast) | `viewra_ui::MainWindow` (`main_window.rs`) |
| `viewra::app::WindowCoordinator` | Single-process multi-window manager owning shared GPU device, worker pool, IPC server & windows | `viewra_app::WindowCoordinator` (`coordinator.rs`) |
| `VIEWRA_SELF_TEST_OUT` | Headless CI self-test env hook verifying round-trip save/load, decoders & `mimalloc` | Same env var name in `viewra-app/src/main.rs` |
