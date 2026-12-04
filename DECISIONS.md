# Architecture Decision Records (ADRs) — Viewra-rs

Decisions locked with the user during `/rust-anything` Round 1 design interview on `2026-12-02`.
Follows `/rust-anything` ADR numbering rules: never renumber; supersede with a new ADR if a decision changes.

---

## ADR-001: Standalone Rust Workspace Separate from C++ Reference
- **Status:** accepted (2026-12-02)
- **Context:** The original Viewra project (`D:\Project\Viewra project`) is a C++20/CMake/vcpkg Windows desktop application. The user requested a complete, standalone Rust copy while preserving UI/UX and behavior.
- **Decision:** Create an independent Cargo workspace at `D:\Project\Viewra-rs` with 4 crates (`viewra-core`, `viewra-win32`, `viewra-ui`, `viewra-app`). Keep `D:\Project\Viewra project` strictly read-only as the behavioral reference and test oracle.
- **Consequences:** Zero risk of breaking the C++ build; clean Cargo-native project structure; assets (`viewra.ico`, `viewra.png`, `viewra.manifest`) and Inno Setup script are copied and adapted inside `D:\Project\Viewra-rs`.

---

## ADR-002: Native Win32 / Direct3D11 / Direct2D 1.3 / DirectWrite 3 via Official `windows` Crate
- **Status:** accepted (2026-12-02)
- **Context:** Viewra's signature feel depends on calibrated Windows 11 Fluent 2 ClearType pixel-grid hinting (`Segoe UI`), `UpdateLayeredWindow` per-pixel alpha popups, native DWM titlebar dark/light sync, Per-Monitor V2 HiDPI, 5-size optical SVG icons, and zero-copy `ID2D1Bitmap1` GPU canvas rendering. Cross-platform GUI crates (`egui`, `iced`, `wgpu`) or WebView2 cannot reproduce this fidelity or ultra-low memory footprint.
- **Decision:** Write the entire UI and rendering layer in Rust using Microsoft's official `windows` crate (`Win32`, `Direct3D11`, `DXGI`, `Direct2D`, `DirectWrite`, `Dwm`, `Shell`, `WIC`), wrapped behind safe idiomatic Rust RAII abstractions.
- **Consequences:** 100% pixel-faithful UI/UX parity and identical native lightness/startup speed. Requires disciplined `unsafe` isolation with `// SAFETY:` comments inside `viewra-win32` and `viewra-ui`.

---

## ADR-003: Pure-Rust Codecs Maximized (23/25 Formats) + Hybrid Dynamic `libheif`/WIC for HEIC/HEIF
- **Status:** accepted (2026-12-02)
- **Context:** Rust has mature pure-Rust crates for JPEG, PNG, BMP, TIFF, GIF, ICO, WebP, AVIF, JPEG XL, SVG, ICC color management, Lanczos3 resampling, and 10 Camera RAW formats (`rawler`). However, no production-grade pure-Rust HEVC (H.265) decoder exists for out-of-the-box `.heic`/`.heif` without OS extensions.
- **Decision:** Use pure-Rust crates for all app logic and 23/25 image formats (`zune-jpeg`, `jpeg-encoder`, `png`, `tiff`, `gif`, `ico`, `image`, `image-webp`, `rav1d`, `jxl-oxide`, `resvg`/`tiny-skia`, `rawler`, `moxcms`, `fast_image_resize`). For `.heic`/`.heif`, load `heif.dll` dynamically at runtime via `libloading` (preserving LGPL dynamic-DLL compliance and zero hard import dependency) with automatic fallback to Windows WIC.
- **Consequences:** Eliminates 20+ vcpkg C/C++ DLLs from the distribution (dramatically simpler build & smaller footprint) while maintaining full 25/25 out-of-the-box format support.

---

## ADR-004: 100% Feature Scope, 43+ Test Parity & 4-Wave Checkpoints
- **Status:** accepted (2026-12-02)
- **Context:** The user wants a full replacement-grade Rust version of Viewra, including editing tools, lossless rotation, single-process IPC, HKCU file associations, unit tests, and portable/Inno Setup packaging.
- **Decision:** Port 100% of features and mirror all 43+ automated test cases from `D:\Project\Viewra project\tests\`. Execute in 4 Waves (`Wave 1: viewra-core` -> `Wave 2: viewra-win32` -> `Wave 3: viewra-ui` -> `Wave 4: viewra-app & packaging`), stopping after each Wave to report `fmt`, `clippy -D warnings`, `cargo test` results, and any behavioral edge cases for user approval.
- **Consequences:** Structured, verifiable progress across sessions with zero silent regressions.

---

## ADR-005: Methodology Adaptation for C++20 Desktop App
- **Status:** accepted (2026-12-02)
- **Context:** The `rust-anything` CLI supports C (`extern "C"`), TS/JS, Python, Go, etc., for CLI/HTTP/library targets, and does not parse C++20 classes/templates or drive interactive Win32 GUI apps.
- **Decision:** Apply the `rust-anything` whole-app discipline manually without invoking C-only bridge commands: maintain `DECISIONS.md`, `MAP.md`, `GLOSSARY.md`, `HANDOFF.md`; verify every crate against strict quality gates (`cargo fmt`, `cargo clippy -D warnings`, `cargo test`, zero unjustified `unsafe`/`unwrap`); and verify end-to-end parity against the C++ binary's test cases and `VIEWRA_SELF_TEST_OUT`.
- **Consequences:** Retains full rigor and multi-session continuity while avoiding incompatible CLI tooling.

---

## ADR-006: Full External OS & User Data Compatibility
- **Status:** accepted (2026-12-02)
- **Context:** Existing Viewra users expect seamless upgrade, shared settings, identical Explorer file associations, and working single-process IPC.
- **Decision:** Preserve verbatim:
  - Registry root: `HKCU\Software\Viewra\Viewra`
  - ProgID schema: `Viewra.Image.<ext>` and `Software\Viewra\Capabilities`
  - Named pipe name & protocol: `Viewra_IPC_<safe_user>`, `{"path": "..."}\n` -> `OK\n`
  - Inno Setup `AppId={{8D4F6C2A-9B3E-4E71-A2C5-6E1F8A3B9D40}`
  - CI self-test env hook: `VIEWRA_SELF_TEST_OUT`
- **Consequences:** `Viewra-rs` is a drop-in binary replacement for C++ `Viewra.exe`.

---

## ADR-007: Global Memory Allocator (`mimalloc`)
- **Status:** accepted (2026-12-02)
- **Context:** C++ Viewra uses `mimalloc` for fast multi-window/multi-threaded image buffer allocation and lower fragmentation.
- **Decision:** Configure `mimalloc` as `#[global_allocator]` in `viewra-app` (pure Cargo dependency, statically linked—no external `mimalloc.dll` / `mimalloc-redirect.dll` required).
- **Consequences:** Keeps high allocation performance while simplifying the Windows deployment bundle.
