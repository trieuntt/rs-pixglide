# Domain Glossary — Photos (C++20) -> rs-photos (Rust)

Maintains consistent naming across all crates and sessions. Add new terms whenever a Wave introduces shared domain types.

| Original C++20 Term / Type | Meaning | Target Rust Name / Location |
|---|---|---|
| `photos::ImageBuffer` | Contiguous 32-bit `PBGRA8888` pixel buffer (premultiplied alpha if `has_alpha`, max `32768px` / `1 GiB`) | `photos_core::ImageBuffer` (`types.rs`) |
| `photos::ExifEntry` / `ExifData` | Parsed EXIF key-value display row + orientation `1..=8` | `photos_core::ExifEntry`, `ExifData` (`types.rs`, `exif.rs`) |
| `photos::ImageMetadata` | File name/path/size, dimensions, format label, color mode, mtime, animation flag, EXIF summary | `photos_core::ImageMetadata` (`types.rs`) |
| `photos::AnimationFrame` | Single decoded animation frame (`ImageBuffer` + `delay_ms`) | `photos_core::AnimationFrame` (`types.rs`) |
| `photos::LoadedImage` | Complete decode payload (`path`, `image`, `metadata`, `raw_bytes`, `anim_frames`, `anim_frames_complete`) | `photos_core::LoadedImage` (`types.rs`) |
| `photos::Camera` | Pure sub-pixel floating-point camera with log-space inertial zoom (`0.05..=20.0`) & pan clamping | `photos_core::Camera` (`camera.rs`) |
| `photos::WheelNavAccumulator` | Accumulates `120`-unit wheel detents into `-1`/`+1` navigation steps with `250 ms` decay | `photos_core::WheelNavAccumulator` (`camera.rs`) |
| `photos::WorkerPool` | Shared background worker pool for image decode, prefetch, and debounced saves | `photos_core::WorkerPool` (`cache.rs`) |
| `photos::ImageCacheManager` | Per-window LRU cache + adjacent prefetch + debounced lossless rotation persistence | `photos_core::ImageCacheManager` (`cache.rs`) |
| `photos::win32::SettingsManager` | Typed HKCU `Software\Photos\Photos` persistence with change subscribers | `photos_win32::SettingsManager` (`settings.rs`) |
| `photos::win32::PrimaryElectionLock` | Named mutex coalescing concurrent Explorer launches into one primary process | `photos_win32::PrimaryElectionLock` (`ipc.rs`) |
| `photos::win32::IpcServer` | Async Named Pipe listener (`Photos_IPC_<safe_user>`) accepting `{"path"}\n` and replying `OK\n` | `photos_win32::IpcServer` (`ipc.rs`) |
| `photos::win32::FileAssociationManager` | Per-user HKCU `Photos.Image.<ext>` + Explorer `Open with` + `UserChoice` inspector | `photos_win32::FileAssociationManager` (`file_assoc.rs`) |
| `photos::ui::ThemePalette` / `ThemeManager` | Calibrated Windows 11 Fluent 2 Dark/Light token set + OS theme sync | `photos_ui::ThemePalette`, `ThemeManager` (`theme.rs`) |
| `photos::ui::RenderContext` / `WindowRenderTarget` | Shared D3D11/DXGI/D2D1Factory6/DWriteFactory3 + per-window swapchain & ClearType params | `photos_ui::RenderContext`, `WindowRenderTarget` (`render_context.rs`) |
| `photos::ui::IconId` / `IconRenderer` | 21 UI icons authored across 5 optical grids (`16, 20, 24, 32, 48 px`) | `photos_ui::IconId`, `IconRenderer` (`icons.rs`) |
| `photos::ui::ImageCanvas` | GPU viewport canvas with zero-copy `ID2D1Bitmap1`, HQ Cubic / Nearest, O(1) visual rot, anim | `photos_ui::ImageCanvas` (`canvas.rs`) |
| `photos::ui::InfoPanel` | Collapsible right-side `Image Properties` panel with selectable EXIF copy | `photos_ui::InfoPanel` (`info_panel.rs`) |
| `photos::ui::FluentToolTip` / `PopupMenu` | Per-pixel alpha `UpdateLayeredWindow` floating popups with grayscale DirectWrite | `photos_ui::FluentToolTip`, `PopupMenu` (`popup.rs`) |
| `photos::ui::MainWindow` | Primary `PhotosMainWindow` (`42 DIP` toolbar, 13 buttons, shortcuts, modal guard, toast) | `photos_ui::MainWindow` (`main_window.rs`) |
| `photos::app::WindowCoordinator` | Single-process multi-window manager owning shared GPU device, worker pool, IPC server & windows | `photos_app::WindowCoordinator` (`coordinator.rs`) |
| `PHOTOS_SELF_TEST_OUT` | Headless CI self-test env hook verifying round-trip save/load, decoders & `mimalloc` | Same env var name in `photos-app/src/main.rs` |
