use std::cell::RefCell;
use std::rc::Rc;

use pixglide_win32::{
    BACKDROP_AUTO, BACKDROP_BLACK, BACKDROP_CHECKERBOARD, BACKDROP_GRAY18, BACKDROP_WHITE,
    apply_dwm_borderless_window_frame, apply_dwm_titlebar_theme, get_windows_accent_color,
    is_windows_apps_dark_mode,
};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

pub const fn rgb_f(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    rgba_f(r, g, b, 1.0)
}

pub const fn rgba_f(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub const fn rgb_cr(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

/// Switchable gallery canvas backdrop (`B` key or Settings -> Appearance).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasBackdrop {
    /// True neutral gallery canvas; automatically draws a subtle checkerboard behind alpha images.
    #[default]
    Auto,
    /// Pure black (`#000000`) for OLED / darkroom viewing.
    Black,
    /// Photographic 18% middle gray (`#2E2E2E`) for accurate exposure/white-balance inspection.
    Gray18,
    /// Clean white (`#FFFFFF`) for print / light-background review.
    White,
    /// Always show an alpha transparency checkerboard behind the image.
    Checkerboard,
}

impl CanvasBackdrop {
    pub fn from_setting(s: &str) -> Self {
        match s {
            BACKDROP_BLACK => Self::Black,
            BACKDROP_GRAY18 => Self::Gray18,
            BACKDROP_WHITE => Self::White,
            BACKDROP_CHECKERBOARD => Self::Checkerboard,
            _ => Self::Auto,
        }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            Self::Auto => BACKDROP_AUTO,
            Self::Black => BACKDROP_BLACK,
            Self::Gray18 => BACKDROP_GRAY18,
            Self::White => BACKDROP_WHITE,
            Self::Checkerboard => BACKDROP_CHECKERBOARD,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Black => "Pure Black",
            Self::Gray18 => "18% Gray",
            Self::White => "White",
            Self::Checkerboard => "Checkerboard",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Black,
            Self::Black => Self::Gray18,
            Self::Gray18 => Self::White,
            Self::White => Self::Checkerboard,
            Self::Checkerboard => Self::Auto,
        }
    }
}

/// Content-First True Neutral Gallery color tokens + dynamic Windows System Accent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemePalette {
    pub is_dark: bool,

    pub canvas_bg: D2D1_COLOR_F,
    pub surface_toolbar: D2D1_COLOR_F,
    pub surface_glass: D2D1_COLOR_F,
    pub surface_panel: D2D1_COLOR_F,
    pub surface_card: D2D1_COLOR_F,
    pub surface_hover: D2D1_COLOR_F,
    pub surface_pressed: D2D1_COLOR_F,
    pub border_subtle: D2D1_COLOR_F,
    pub border_hairline: D2D1_COLOR_F,
    pub border_strong: D2D1_COLOR_F,
    pub shadow_color: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub text_disabled: D2D1_COLOR_F,
    pub icon_toolbar: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_hover: D2D1_COLOR_F,
    pub accent_subtle: D2D1_COLOR_F,
    pub accent_text: D2D1_COLOR_F,
    pub success: D2D1_COLOR_F,
    pub danger: D2D1_COLOR_F,
    pub danger_hover: D2D1_COLOR_F,
    pub danger_icon: D2D1_COLOR_F,
    pub danger_subtle: D2D1_COLOR_F,
    pub danger_text: D2D1_COLOR_F,
    pub scrollbar_handle: D2D1_COLOR_F,
    pub scrollbar_handle_hover: D2D1_COLOR_F,
    pub input_bg: D2D1_COLOR_F,
    pub input_hover: D2D1_COLOR_F,
    pub input_focus: D2D1_COLOR_F,
    pub control_bg: D2D1_COLOR_F,
    pub control_hover: D2D1_COLOR_F,
    pub control_pressed: D2D1_COLOR_F,

    // Win32 COLORREF counterparts for DWM titlebar & dialogs
    pub cr_surface_toolbar: COLORREF,
    pub cr_text_primary: COLORREF,
}

static DARK_PALETTE: ThemePalette = ThemePalette {
    is_dark: true,
    canvas_bg: rgb_f(0x0D, 0x0D, 0x0E), // True Neutral #0D0D0E
    surface_toolbar: rgb_f(0x14, 0x14, 0x16), // #141416
    surface_glass: rgba_f(0x1A, 0x1A, 0x1D, 0.92), // Floating Glass Pill
    surface_panel: rgb_f(0x16, 0x16, 0x18), // #161618
    surface_card: rgb_f(0x1F, 0x1F, 0x22), // #1F1F22
    surface_hover: rgba_f(0xFF, 0xFF, 0xFF, 0.08), // Clean white veil hover
    surface_pressed: rgba_f(0xFF, 0xFF, 0xFF, 0.05), // Subtle pressed veil
    border_subtle: rgba_f(0xFF, 0xFF, 0xFF, 0.11), // Translucent 1px hairline
    border_hairline: rgba_f(0xFF, 0xFF, 0xFF, 0.11), // Glass edge highlight
    border_strong: rgba_f(0xFF, 0xFF, 0xFF, 0.22), // Elevated border
    shadow_color: rgba_f(0x00, 0x00, 0x00, 0.44), // Soft ambient elevation shadow
    text_primary: rgb_f(0xF6, 0xF6, 0xF8), // #F6F6F8
    text_secondary: rgb_f(0xA6, 0xA6, 0xB0), // #A6A6B0 (WCAG AAA >= 7:1)
    text_disabled: rgb_f(0x74, 0x74, 0x7E), // #74747E
    icon_toolbar: rgb_f(0xEA, 0xEA, 0xED), // #EAEAED
    accent: rgb_f(0x60, 0xCD, 0xFF),    // Default luminous accent
    accent_hover: rgb_f(0x78, 0xD6, 0xFF),
    accent_subtle: rgba_f(0x60, 0xCD, 0xFF, 0.15),
    accent_text: rgb_f(0x09, 0x0D, 0x12),
    success: rgb_f(0x4C, 0xC3, 0x8A), // Crisp emerald tick
    danger: rgb_f(0xC4, 0x2B, 0x1C),
    danger_hover: rgb_f(0xD6, 0x37, 0x27),
    danger_icon: rgb_f(0xFF, 0x99, 0xA4),
    danger_subtle: rgba_f(0xFF, 0x99, 0xA4, 0.14),
    danger_text: rgb_f(0xFF, 0xFF, 0xFF),
    scrollbar_handle: rgba_f(0xFF, 0xFF, 0xFF, 0.22),
    scrollbar_handle_hover: rgba_f(0xFF, 0xFF, 0xFF, 0.36),
    input_bg: rgb_f(0x1A, 0x1A, 0x1D),
    input_hover: rgb_f(0x23, 0x23, 0x27),
    input_focus: rgb_f(0x13, 0x13, 0x15),
    control_bg: rgb_f(0x24, 0x24, 0x28),
    control_hover: rgb_f(0x2E, 0x2E, 0x33),
    control_pressed: rgb_f(0x1C, 0x1C, 0x20),
    cr_surface_toolbar: rgb_cr(0x14, 0x14, 0x16),
    cr_text_primary: rgb_cr(0xF6, 0xF6, 0xF8),
};

static LIGHT_PALETTE: ThemePalette = ThemePalette {
    is_dark: false,
    canvas_bg: rgb_f(0xF5, 0xF5, 0xF6), // True Neutral #F5F5F6
    surface_toolbar: rgb_f(0xFA, 0xFA, 0xFB), // #FAFAFB
    surface_glass: rgba_f(0xFF, 0xFF, 0xFF, 0.94), // Floating Frosted Pill
    surface_panel: rgb_f(0xFA, 0xFA, 0xFB), // #FAFAFB
    surface_card: rgb_f(0xFF, 0xFF, 0xFF), // #FFFFFF
    surface_hover: rgba_f(0x00, 0x00, 0x00, 0.05), // Clean ink veil hover
    surface_pressed: rgba_f(0x00, 0x00, 0x00, 0.09), // Subtle pressed veil
    border_subtle: rgba_f(0x00, 0x00, 0x00, 0.12), // Crisp visible 1px border
    border_hairline: rgba_f(0x00, 0x00, 0x00, 0.11), // Glass edge line
    border_strong: rgba_f(0x00, 0x00, 0x00, 0.22),
    shadow_color: rgba_f(0x00, 0x00, 0x00, 0.15), // Soft ambient light shadow
    text_primary: rgb_f(0x11, 0x12, 0x14),        // #111214
    text_secondary: rgb_f(0x52, 0x53, 0x5C),      // #52535C (WCAG AAA >= 7:1)
    text_disabled: rgb_f(0x8A, 0x8B, 0x94),       // #8A8B94
    icon_toolbar: rgb_f(0x22, 0x22, 0x26),        // #222226
    accent: rgb_f(0x00, 0x67, 0xC0),
    accent_hover: rgb_f(0x00, 0x59, 0xA8),
    accent_subtle: rgba_f(0x00, 0x67, 0xC0, 0.11),
    accent_text: rgb_f(0xFF, 0xFF, 0xFF),
    success: rgb_f(0x10, 0x7C, 0x41),
    danger: rgb_f(0xC4, 0x2B, 0x1C),
    danger_hover: rgb_f(0xB1, 0x24, 0x16),
    danger_icon: rgb_f(0xC4, 0x2B, 0x1C),
    danger_subtle: rgba_f(0xC4, 0x2B, 0x1C, 0.09),
    danger_text: rgb_f(0xFF, 0xFF, 0xFF),
    scrollbar_handle: rgba_f(0x00, 0x00, 0x00, 0.22),
    scrollbar_handle_hover: rgba_f(0x00, 0x00, 0x00, 0.36),
    input_bg: rgb_f(0xFF, 0xFF, 0xFF),
    input_hover: rgb_f(0xF8, 0xF8, 0xFA),
    input_focus: rgb_f(0xFF, 0xFF, 0xFF),
    control_bg: rgb_f(0xFF, 0xFF, 0xFF),
    control_hover: rgb_f(0xF3, 0xF3, 0xF6),
    control_pressed: rgb_f(0xEA, 0xEA, 0xEE),
    cr_surface_toolbar: rgb_cr(0xFA, 0xFA, 0xFB),
    cr_text_primary: rgb_cr(0x11, 0x12, 0x14),
};

pub fn dark_palette() -> &'static ThemePalette {
    &DARK_PALETTE
}

pub fn light_palette() -> &'static ThemePalette {
    &LIGHT_PALETTE
}

/// Derives accessible Dark/Light accent tokens from the user's Windows DWM Accent RGB.
/// Falls back cleanly to default Fluent Blue if the OS accent is near-grayscale.
pub fn apply_system_accent(base: ThemePalette, accent_rgb: Option<(u8, u8, u8)>) -> ThemePalette {
    let Some((r, g, b)) = accent_rgb else {
        return base;
    };
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max_c = rf.max(gf).max(bf);
    let min_c = rf.min(gf).min(bf);
    let chroma = max_c - min_c;
    // Skip near-grayscale Windows accent so active highlights remain distinct.
    if chroma < 0.12 {
        return base;
    }

    let luma = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
    let mut out = base;
    if base.is_dark {
        // Lift dark accents toward a luminous pastel-vibrant tone for strong contrast on #0D0D0E.
        let lift = if luma < 0.55 {
            (0.64 - luma).clamp(0.18, 0.48)
        } else {
            0.08
        };
        let ar = (rf + (1.0 - rf) * lift).clamp(0.0, 1.0);
        let ag = (gf + (1.0 - gf) * lift).clamp(0.0, 1.0);
        let ab = (bf + (1.0 - bf) * lift).clamp(0.0, 1.0);
        let hr = (ar + (1.0 - ar) * 0.16).clamp(0.0, 1.0);
        let hg = (ag + (1.0 - ag) * 0.16).clamp(0.0, 1.0);
        let hb = (ab + (1.0 - ab) * 0.16).clamp(0.0, 1.0);
        let out_luma = 0.2126 * ar + 0.7152 * ag + 0.0722 * ab;
        out.accent = D2D1_COLOR_F {
            r: ar,
            g: ag,
            b: ab,
            a: 1.0,
        };
        out.accent_hover = D2D1_COLOR_F {
            r: hr,
            g: hg,
            b: hb,
            a: 1.0,
        };
        out.accent_subtle = D2D1_COLOR_F {
            r: ar,
            g: ag,
            b: ab,
            a: 0.16,
        };
        out.accent_text = if out_luma > 0.45 {
            rgb_f(0x09, 0x0D, 0x12)
        } else {
            rgb_f(0xFF, 0xFF, 0xFF)
        };
    } else {
        // Deepen overly bright accents so white text stays crisp in Light mode.
        let scale = if luma > 0.48 {
            (0.42 / luma).clamp(0.55, 0.90)
        } else {
            1.0
        };
        let ar = (rf * scale).clamp(0.0, 1.0);
        let ag = (gf * scale).clamp(0.0, 1.0);
        let ab = (bf * scale).clamp(0.0, 1.0);
        let hr = (ar * 0.88).clamp(0.0, 1.0);
        let hg = (ag * 0.88).clamp(0.0, 1.0);
        let hb = (ab * 0.88).clamp(0.0, 1.0);
        out.accent = D2D1_COLOR_F {
            r: ar,
            g: ag,
            b: ab,
            a: 1.0,
        };
        out.accent_hover = D2D1_COLOR_F {
            r: hr,
            g: hg,
            b: hb,
            a: 1.0,
        };
        out.accent_subtle = D2D1_COLOR_F {
            r: ar,
            g: ag,
            b: ab,
            a: 0.12,
        };
        out.accent_text = rgb_f(0xFF, 0xFF, 0xFF);
    }
    out
}

pub type ThemeListener = Rc<dyn Fn(&ThemePalette)>;

struct TrackedWindow {
    hwnd: HWND,
    borderless: bool,
}

struct ThemeState {
    mode: String,
    palette: ThemePalette,
    tracked_windows: Vec<TrackedWindow>,
    listeners: Vec<(usize, ThemeListener)>,
}

/// Manages active Gallery theme (`"system"` / `"dark"` / `"light"`), dynamic Windows Accent Color,
/// DWM window frames, and live theme listeners.
pub struct ThemeManager {
    state: RefCell<ThemeState>,
}

impl ThemeManager {
    pub fn new(initial_mode: &str) -> Self {
        let mode = match initial_mode {
            "dark" | "light" | "system" => initial_mode.to_string(),
            _ => "system".to_string(),
        };
        let palette = resolve_palette(&mode);
        Self {
            state: RefCell::new(ThemeState {
                mode,
                palette,
                tracked_windows: Vec::new(),
                listeners: Vec::new(),
            }),
        }
    }

    pub fn mode(&self) -> String {
        self.state.borrow().mode.clone()
    }

    pub fn is_dark(&self) -> bool {
        self.state.borrow().palette.is_dark
    }

    pub fn palette(&self) -> ThemePalette {
        self.state.borrow().palette
    }

    pub fn set_mode(&self, mode: &str) {
        let norm = match mode {
            "dark" | "light" => mode,
            _ => "system",
        };
        let changed = {
            let mut st = self.state.borrow_mut();
            let prev = st.palette;
            st.mode.clear();
            st.mode.push_str(norm);
            st.palette = resolve_palette(&st.mode);
            st.palette != prev
        };
        if changed {
            self.broadcast();
        }
    }

    pub fn on_system_theme_changed(&self) {
        let changed = {
            let mut st = self.state.borrow_mut();
            let next = resolve_palette(&st.mode);
            if next != st.palette {
                st.palette = next;
                true
            } else {
                false
            }
        };
        if changed {
            self.broadcast();
        }
    }

    pub fn apply_window_titlebar(&self, hwnd: HWND) {
        // SAFETY: `IsWindow` safely validates any HWND handle.
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return;
        }
        let p = self.palette();
        apply_dwm_titlebar_theme(hwnd, p.is_dark, p.cr_surface_toolbar.0, p.cr_text_primary.0);
        let mut st = self.state.borrow_mut();
        st.tracked_windows.retain(|w| w.hwnd != hwnd);
        st.tracked_windows.push(TrackedWindow {
            hwnd,
            borderless: false,
        });
    }

    pub fn apply_borderless_window_frame(&self, hwnd: HWND) {
        // SAFETY: `IsWindow` safely validates any HWND handle.
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return;
        }
        let p = self.palette();
        apply_dwm_borderless_window_frame(hwnd, p.is_dark);
        let mut st = self.state.borrow_mut();
        st.tracked_windows.retain(|w| w.hwnd != hwnd);
        st.tracked_windows.push(TrackedWindow {
            hwnd,
            borderless: true,
        });
    }

    pub fn untrack_window(&self, hwnd: HWND) {
        self.state
            .borrow_mut()
            .tracked_windows
            .retain(|w| w.hwnd != hwnd);
    }

    pub fn add_listener(&self, owner: usize, cb: ThemeListener) {
        let mut st = self.state.borrow_mut();
        st.listeners.retain(|(id, _)| *id != owner);
        st.listeners.push((owner, cb));
    }

    pub fn remove_listener(&self, owner: usize) {
        self.state
            .borrow_mut()
            .listeners
            .retain(|(id, _)| *id != owner);
    }

    fn broadcast(&self) {
        let (palette, windows, listeners) = {
            let mut st = self.state.borrow_mut();
            st.tracked_windows.retain(|w| {
                // SAFETY: `IsWindow` safely validates tracked window handles.
                !w.hwnd.0.is_null() && unsafe { IsWindow(Some(w.hwnd)) }.as_bool()
            });
            let wins: Vec<(HWND, bool)> = st
                .tracked_windows
                .iter()
                .map(|w| (w.hwnd, w.borderless))
                .collect();
            (st.palette, wins, st.listeners.clone())
        };
        for (h, borderless) in windows {
            if borderless {
                apply_dwm_borderless_window_frame(h, palette.is_dark);
            } else {
                apply_dwm_titlebar_theme(
                    h,
                    palette.is_dark,
                    palette.cr_surface_toolbar.0,
                    palette.cr_text_primary.0,
                );
            }
        }
        for (_, cb) in listeners {
            cb(&palette);
        }
    }
}

fn resolve_palette(mode: &str) -> ThemePalette {
    let base = match mode {
        "dark" => DARK_PALETTE,
        "light" => LIGHT_PALETTE,
        _ => {
            if is_windows_apps_dark_mode() {
                DARK_PALETTE
            } else {
                LIGHT_PALETTE
            }
        }
    };
    apply_system_accent(base, get_windows_accent_color())
}
