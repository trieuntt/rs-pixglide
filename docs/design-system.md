# Viewra Windows 11 Fluent 2 Design System

Authoritative UI/UX tokens and rendering rules for Viewra's Direct2D 1.3 / DirectWrite 3 Fluent 2 interface (`src/ui/`), calibrated for razor-sharp clarity on both 96 DPI (1080p @ 100%) and HiDPI (125%–200%) Windows monitors.

---

## 1. Typography & Font Rendering

- **Primary Font Family:** Classic TrueType-hinted `Segoe UI` (falls back to `Segoe UI Variable Text` only if unavailable) so 12–16 DIP UI text snaps cleanly to the pixel grid at 96–120 DPI.
- **DirectWrite Rendering Parameters (`src/ui/render_context.cpp`):**
  - Opaque windows (`<= 120 DPI`): `DWRITE_RENDERING_MODE_CLEARTYPE_GDI_NATURAL` with `D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE`.
  - Opaque windows (`> 120 DPI`): `DWRITE_RENDERING_MODE_CLEARTYPE_NATURAL_SYMMETRIC`.
  - Per-pixel alpha layered popups (`UpdateLayeredWindow`): `DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC` with `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE`.
  - **EnhancedContrast floor:** `0.50f` (Windows native default — do NOT force `>= 0.65f`, which thickens light-on-dark stems on 1080p monitors).

### Strict Integer Type Ramp (No Fractional DIPs)

Never use fractional font sizes (`11.5`, `12.5`, `13.5`) because `Segoe UI` TrueType hinting aligns best at exact integer pixel sizes.

| Role | Size (DIP) | Weight | Usage |
|---|---|---|---|
| **Empty / Hero Title** | `18` | `SemiBold (600)` | Empty workspace heading (`No Image Open`) |
| **Dialog / Panel Title** | `16` | `SemiBold (600)` | `InfoPanel` header (`Image Properties`), `NoticeDialog` / `ConfirmDialog` titles |
| **Card Title / Active Tab** | `14` | `SemiBold (600)` | Settings card headings (`Appearance`, `Mouse Wheel Action`, ...), active `TabBar` tab |
| **Inactive Tab** | `14` | `Regular (400)` | Unselected `TabBar` tabs |
| **Primary Controls & Body** | `13` | `Regular (400)` | All buttons (`Primary`, `Secondary`, `Danger`), `ComboBox`, `Checkbox`, `PopupMenu` items (including selected), `ToastPill`, `InfoPanel` values, dialog body text, numeric inputs, Integration format rows |
| **Compact Controls & Meta** | `12` | `Regular (400)` | Bottom toolbar metadata (`text_secondary`), `ZoomPill` (`text_primary`), `PresetChip`, `FluentToolTip`, form field labels, Settings helper text, `InfoPanel` keys, footer output dimensions, Transform angle badge |
| **Section Eyebrow / Table Header** | `12` | `SemiBold (600)` | `InfoPanel` section labels (`FILE DETAILS`, `EXIF METADATA`), Integration table column headers (`text_secondary`) |

### Font Weight Rules

1. **No `DWRITE_FONT_WEIGHT_MEDIUM (500)`:** Classic Windows 10 `Segoe UI` lacks a `500` weight and silently promotes `Medium` to `SemiBold (600)`. Use only `Regular (400)` or `SemiBold (600)`.
2. **All Buttons Use `Regular (400)`:** `Primary`, `Secondary`, `Danger`, `ZoomPill`, and `PresetChip` MUST render in `Regular (400)` per Windows 11 Fluent 2 (WinUI 3). Visual hierarchy comes from surface fill (`accent`, `danger`, `control_bg`) and elevation—never bold text inside buttons.
3. **Layered Popup Selection:** Selected items in `PopupMenu` / `ComboBox` dropdowns use `Regular (400)` + `accent_subtle` background + a crisp `3 × 16 px` rounded `accent` vertical pill bar on the left edge (avoiding heavy `SemiBold` on grayscale layered surfaces).

---

## 2. Color Tokens (`src/ui/theme.cpp`)

Calibrated to avoid dark-mode white halation on 1080p LCDs and keep subtle, neutral Fluent 2 surface hierarchy across both themes.

| Token | Dark Mode | Light Mode | Role |
|---|---|---|---|
| `canvas_bg` | `#171719` | `#F3F3F3` | Image viewport backdrop |
| `surface_toolbar` | `#202022` | `#F9F9F9` | Bottom toolbar, InfoPanel, table headers |
| `surface_panel` | `#202022` | `#F3F3F3` | Dialog / panel base background |
| `surface_card` | `#2B2B2E` | `#FFFFFF` | Settings / edit cards, tooltips, popup menus |
| `surface_hover` | `#35353A` | `#EBEBED` | Subtle hover fill (toolbar buttons, list rows) |
| `surface_pressed` | `#2E2E33` | `#E2E2E5` | Subtle pressed fill |
| `border_subtle` | `#323339` | `#E1E2E6` | Dividers, cards, resting controls & inputs |
| `border_strong` | `#484A54` | `#C4C6CE` | Hovered control/input outlines, checkboxes |
| `text_primary` | `#F1F2F4` | `#1B1C1F` | Primary labels, values, active tabs, control text |
| `text_secondary` | `#A6AAB6` | `#5A5D66` | Toolbar metadata, helper copy, field labels, inactive tabs |
| `text_disabled` | `#6E717C` | `#9699A4` | Disabled icons and text |
| `icon_toolbar` | `#E4E6EC` | `#25272C` | Toolbar and menu icons |
| `accent` | `#60CDFF` | `#0067C0` | Primary button fill, active indicators, focus borders |
| `accent_hover` | `#72D2FF` | `#0059A8` | Hovered primary button / checkbox |
| `accent_subtle` | `#60CDFF` @ 14% | `#0067C0` @ 10% | Checked icon buttons, active chips, selected dropdown rows |
| `accent_text` | `#081119` | `#FFFFFF` | Foreground on solid `accent` fills |
| `danger` / `danger_hover` | `#C42B1C` / `#D63727` | `#C42B1C` / `#B12416` | Destructive action fill |
| `danger_icon` / `danger_subtle` | `#FF99A4` / 14% | `#C42B1C` / 9% | Delete hover tint |
| `control_bg` / `hover` / `pressed` | `#2F2F34` / `#38383E` / `#26262A` | `#FFFFFF` / `#F6F6F8` / `#EFEFF2` | Secondary buttons, ComboBoxes, PresetChips |
| `input_bg` / `hover` / `focus` | `#252528` / `#2E2E33` / `#1E1E21` | `#FFFFFF` / `#F9F9FA` / `#FFFFFF` | Text / numeric input surfaces |

---

## 3. Control Borders, Elevation & Focus

- **Resting vs. Hovered Controls (`Secondary` button, `ComboBox`, `PresetChip`, numeric inputs):**
  - Resting border: `1 px` `border_subtle`.
  - Hovered border: `1 px` `border_strong` (with `control_hover` / `input_hover` fill).
- **Focused Input & Open ComboBox Outline:**
  - Crisp **`1 px` (`1.0f`) `accent`** border—never `1.5f`, which snaps to a chunky `2 px` outline at 96 DPI in `stroke_rounded`.
- **Keyboard Accessibility Focus Ring (`draw_focus_ring`):**
  - Outer `2 px` `accent` ring offset `2 px` outside the control, displayed only during keyboard focus navigation.
- **Active Tab Indicator:**
  - Centered `3 px` tall rounded `accent` pill (`10 px` horizontal inset) beneath `text_primary` `SemiBold` label.
- **Checkbox (`draw_checkbox`):**
  - Compact desktop `16 × 16 px` box (`3.5 px` corner radius, `8 px` gap to `13 px` label) so `IconId::Check` renders 1:1 on the exact optical grid (`16 / 20 / 24 / 32 px` across `100%–200%` DPI).

---

## 4. Multi-Size Optical SVG Icons (`src/ui/icons.cpp`)

- All 21 UI icons are hand-authored across **5 optical grids** (`16, 20, 24, 32, 48 px`) selected automatically by `IconRenderer::select_optical_size(physical_px)` from `ID2D1DeviceContext5::GetDpi`.
- Odd strokes (`1 px` @ 16px, `3 px` @ 48px) snap to `.5` pixel centers; even strokes (`2 px` @ 24/32px) snap to integer `.0` coordinates.
- Toolbar icons render at `16 × 16` DIP so Windows `100% / 125% / 150% / 200%` DPI scaling maps 1:1 to `16 / 20 / 24 / 32 px`.
- **Settings Icon (`IconId::Settings`):** Continuous sculpted 6-tooth Windows 11 Fluent gear contour with smooth circular valley arcs (`A`) and centered hollow core across all 5 optical sizes.
