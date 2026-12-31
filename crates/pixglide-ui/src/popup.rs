use std::cell::RefCell;
use std::rc::Rc;

use pixglide_win32::to_wide_null;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_MAP_OPTIONS_READ, ID2D1Bitmap1, ID2D1DeviceContext5,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, PtInRect, ReleaseDC,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, SetFocus, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SPACE,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, HTCLIENT, HTTRANSPARENT,
    IDC_ARROW, IDC_HAND, IsWindow, KillTimer, LoadCursorW, MSG, PostQuitMessage, RegisterClassExW,
    SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, SetCursor, SetTimer,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
    WM_ACTIVATEAPP, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_RBUTTONDOWN, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::dialogs::wake_modal_loop;
use crate::icons::{IconId, IconRenderer};
use crate::render_context::RenderContext;
use crate::theme::ThemePalette;
use crate::widgets::{
    draw_rounded_shadow, draw_text, fill_rounded, make_brush, measure_text_width, rect_contains,
    rect_f, stroke_rounded,
};

const TIP_HIDE_TIMER_ID: usize = 9001;
const TOOLTIP_CLASS: &str = "PixGlideFluentToolTip";
pub const POPUP_MENU_CLASS: &str = "PixGlideFluentPopupMenu";

pub fn dpi_for_hwnd(hwnd: HWND) -> f32 {
    if hwnd.0.is_null() {
        return 96.0;
    }
    // SAFETY: `GetDpiForWindow` accepts any HWND and returns 0 on error.
    let d = unsafe { GetDpiForWindow(hwnd) };
    if d > 0 { d as f32 } else { 96.0 }
}

pub fn monitor_work_area_for_point(pt: POINT) -> RECT {
    // SAFETY: Standard Win32 monitor query.
    let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `mi.cbSize` is initialized before calling `GetMonitorInfoW`.
    if !mon.0.is_null() && unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
        return mi.rcWork;
    }
    // SAFETY: Standard Win32 screen metric fallback.
    unsafe {
        RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(SM_CYSCREEN),
        }
    }
}

#[inline]
pub fn get_x_lparam(lp: LPARAM) -> i32 {
    (lp.0 & 0xFFFF) as i16 as i32
}

#[inline]
pub fn get_y_lparam(lp: LPARAM) -> i32 {
    ((lp.0 >> 16) & 0xFFFF) as i16 as i32
}

/// Native per-pixel alpha layered popup window (`WS_EX_LAYERED` + `UpdateLayeredWindow`).
/// Persists its own `ID2D1DeviceContext5` and offscreen/staging bitmaps across hover repaints.
#[derive(Default)]
pub struct LayeredSurface {
    dc: Option<ID2D1DeviceContext5>,
    target: Option<ID2D1Bitmap1>,
    stage: Option<ID2D1Bitmap1>,
    device_gen: u64,
    cached_w: i32,
    cached_h: i32,
    cached_dpi: f32,
}

impl LayeredSurface {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        if let Some(dc) = &self.dc {
            // SAFETY: Detaching target before dropping target/staging bitmaps.
            unsafe {
                dc.SetTarget(None);
            }
        }
        self.stage = None;
        self.target = None;
        self.dc = None;
        self.device_gen = 0;
        self.cached_w = 0;
        self.cached_h = 0;
        self.cached_dpi = 0.0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_to_hwnd<F>(
        &mut self,
        hwnd: HWND,
        rc: &RenderContext,
        screen_x: i32,
        screen_y: i32,
        logical_w: i32,
        logical_h: i32,
        dpi: f32,
        mut paint_fn: F,
    ) -> bool
    where
        F: FnMut(&ID2D1DeviceContext5, f32, f32),
    {
        if hwnd.0.is_null() || !rc.valid() || logical_w <= 0 || logical_h <= 0 {
            return false;
        }

        let scale = dpi / 96.0;
        let px_w = ((logical_w as f32 * scale).round() as i32).max(1);
        let px_h = ((logical_h as f32 * scale).round() as i32).max(1);

        if self.dc.is_none() || self.device_gen != rc.device_generation() {
            self.reset();
            let Some(dev) = rc.d2d_device() else {
                return false;
            };
            // SAFETY: Creating a Direct2D 1.3 device context from the shared `ID2D1Device5`.
            let Ok(dc) = (unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) })
            else {
                return false;
            };
            self.dc = Some(dc);
            self.device_gen = rc.device_generation();
        }

        let need_bitmaps = self.target.is_none()
            || self.stage.is_none()
            || self.cached_w != px_w
            || self.cached_h != px_h
            || (self.cached_dpi - dpi).abs() > 0.01;

        if need_bitmaps {
            let Some(dc) = self.dc.as_ref() else {
                return false;
            };
            // SAFETY: Clearing target before recreating offscreen/staging bitmaps.
            unsafe {
                dc.SetTarget(None);
            }
            self.target = None;
            self.stage = None;

            let sz = D2D_SIZE_U {
                width: px_w as u32,
                height: px_h as u32,
            };
            let target_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            // SAFETY: Creating premultiplied offscreen render target bitmap.
            let Ok(target) = (unsafe { dc.CreateBitmap(sz, None, 0, &target_props) }) else {
                return false;
            };

            let read_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            // SAFETY: Creating CPU-readable staging bitmap matching offscreen target.
            let Ok(stage) = (unsafe { dc.CreateBitmap(sz, None, 0, &read_props) }) else {
                return false;
            };

            self.target = Some(target);
            self.stage = Some(stage);
            self.cached_w = px_w;
            self.cached_h = px_h;
            self.cached_dpi = dpi;
        }

        let (Some(dc), Some(target), Some(stage)) =
            (self.dc.clone(), self.target.clone(), self.stage.clone())
        else {
            return false;
        };

        // SAFETY: Rendering into offscreen target bitmap and configuring grayscale text params.
        unsafe {
            dc.SetTarget(&target);
            dc.SetDpi(dpi, dpi);
        }
        rc.apply_crisp_text_params(&dc, hwnd, dpi, false);

        // SAFETY: Standard BeginDraw / Clear / EndDraw cycle on valid Direct2D DC.
        unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        paint_fn(&dc, logical_w as f32, logical_h as f32);
        // SAFETY: Ending draw batch; reset surface on failure (e.g. D2DERR_RECREATE_TARGET).
        if unsafe { dc.EndDraw(None, None) }.is_err() {
            self.reset();
            return false;
        }

        // SAFETY: Copying rendered pixels from GPU target to CPU-readable staging bitmap.
        if unsafe { stage.CopyFromBitmap(None, &target, None) }.is_err() {
            return false;
        }
        // SAFETY: Mapping staging bitmap for CPU readback into GDI DIB section.
        let Ok(mapped) = (unsafe { stage.Map(D2D1_MAP_OPTIONS_READ) }) else {
            return false;
        };

        let mut presented = false;
        // SAFETY: Creating a top-down 32bpp DIB section and presenting via `UpdateLayeredWindow`.
        // Every created GDI object (`screen_dc`, `mem_dc`, `hbmp`) is unconditionally cleaned up.
        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = if !screen_dc.0.is_null() {
                CreateCompatibleDC(Some(screen_dc))
            } else {
                Default::default()
            };
            if !mem_dc.is_invalid() && !mapped.bits.is_null() {
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: px_w,
                        biHeight: -px_h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut dib_bits: *mut std::ffi::c_void = std::ptr::null_mut();
                if let Ok(hbmp) =
                    CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut dib_bits, None, 0)
                {
                    if !dib_bits.is_null() {
                        let row_bytes = (px_w as usize) * 4;
                        let pitch = mapped.pitch as usize;
                        if pitch >= row_bytes {
                            for y in 0..(px_h as usize) {
                                std::ptr::copy_nonoverlapping(
                                    mapped.bits.add(y * pitch),
                                    dib_bits.cast::<u8>().add(y * row_bytes),
                                    row_bytes,
                                );
                            }
                        }
                        let old_obj = SelectObject(mem_dc, hbmp.into());
                        let dst_pt = POINT {
                            x: screen_x,
                            y: screen_y,
                        };
                        let dst_sz = SIZE { cx: px_w, cy: px_h };
                        let src_pt = POINT { x: 0, y: 0 };
                        let bf = BLENDFUNCTION {
                            BlendOp: AC_SRC_OVER as u8,
                            BlendFlags: 0,
                            SourceConstantAlpha: 255,
                            AlphaFormat: AC_SRC_ALPHA as u8,
                        };
                        presented = UpdateLayeredWindow(
                            hwnd,
                            Some(screen_dc),
                            Some(&dst_pt),
                            Some(&dst_sz),
                            Some(mem_dc),
                            Some(&src_pt),
                            windows::Win32::Foundation::COLORREF(0),
                            Some(&bf),
                            ULW_ALPHA,
                        )
                        .is_ok();
                        let _ = SelectObject(mem_dc, old_obj);
                    }
                    let _ = DeleteObject(hbmp.into());
                }
            }
            let _ = stage.Unmap();
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            if !screen_dc.0.is_null() {
                let _ = ReleaseDC(None, screen_dc);
            }
        }
        presented
    }
}

/// Frameless translucent Fluent tooltip (auto-hides after 6000ms, click-through, non-activating).
pub struct FluentToolTip {
    rc: Rc<RenderContext>,
    surface: RefCell<LayeredSurface>,
    hwnd: RefCell<HWND>,
    visible: RefCell<bool>,
}

impl FluentToolTip {
    pub fn new(rc: Rc<RenderContext>) -> Self {
        Self {
            rc,
            surface: RefCell::new(LayeredSurface::new()),
            hwnd: RefCell::new(HWND::default()),
            visible: RefCell::new(false),
        }
    }

    pub fn release_gpu_resources(&self) {
        self.surface.borrow_mut().reset();
    }

    fn ensure_created(&self) {
        if !self.hwnd.borrow().0.is_null() {
            return;
        }
        static REGISTERED: std::sync::Once = std::sync::Once::new();
        let class_wide = to_wide_null(TOOLTIP_CLASS);
        REGISTERED.call_once(|| {
            // SAFETY: Registering the tooltip window class once per process.
            unsafe {
                let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(tooltip_wnd_proc),
                    hInstance: hinst,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: PCWSTR(class_wide.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);
            }
        });

        let empty_wide = [0u16];
        // SAFETY: Creating a layered click-through non-activating popup HWND.
        let hwnd = unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(empty_wide.as_ptr()),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(hinst),
                None,
            )
            .unwrap_or_default()
        };
        if !hwnd.0.is_null() {
            *self.hwnd.borrow_mut() = hwnd;
        }
    }

    pub fn show_for_rect(
        &self,
        owner: HWND,
        text: &str,
        control_screen_rect: RECT,
        palette: &ThemePalette,
    ) {
        if text.is_empty() {
            self.hide();
            return;
        }
        self.ensure_created();
        let hwnd = *self.hwnd.borrow();
        if hwnd.0.is_null() {
            return;
        }

        let dpi = dpi_for_hwnd(owner);
        let scale = dpi / 96.0;
        const MARGIN: f32 = 10.0;
        const PAD_X: f32 = 10.0;
        const PAD_Y: f32 = 5.0;
        const RADIUS: f32 = 6.0;

        let Some(fmt) = self.rc.create_text_format(
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) else {
            return;
        };
        let Some(layout) = self.rc.create_text_layout_str(text, &fmt, 360.0, 120.0) else {
            return;
        };
        let mut tm = DWRITE_TEXT_METRICS::default();
        // SAFETY: Reading metrics from a valid DirectWrite text layout.
        if unsafe { layout.GetMetrics(&mut tm) }.is_err() {
            return;
        }

        let logical_w = (tm.width + PAD_X * 2.0 + MARGIN * 2.0 + 2.0).ceil() as i32;
        let logical_h = (tm.height + PAD_Y * 2.0 + MARGIN * 2.0 + 2.0).ceil() as i32;
        let px_w = (logical_w as f32 * scale).round() as i32;
        let px_h = (logical_h as f32 * scale).round() as i32;
        let margin_px = (MARGIN * scale).round() as i32;
        let gap_px = (6.0 * scale).round() as i32;

        let cx = (control_screen_rect.left + control_screen_rect.right) / 2;
        let mut sx = cx - px_w / 2;
        let mut sy = control_screen_rect.top - px_h + margin_px - gap_px;

        let work = monitor_work_area_for_point(POINT {
            x: cx,
            y: control_screen_rect.top,
        });
        if sy < work.top + 2 {
            sy = control_screen_rect.bottom - margin_px + gap_px;
        }
        let max_sx = (work.right - px_w - 2).max(work.left + 2);
        let max_sy = (work.bottom - px_h - 2).max(work.top + 2);
        sx = sx.clamp(work.left + 2, max_sx);
        sy = sy.clamp(work.top + 2, max_sy);

        let rendered = self.surface.borrow_mut().render_to_hwnd(
            hwnd,
            &self.rc,
            sx,
            sy,
            logical_w,
            logical_h,
            dpi,
            |dc, w, h| {
                let bx = rect_f(
                    MARGIN + 0.5,
                    MARGIN + 0.5,
                    w - MARGIN - 0.5,
                    h - MARGIN - 0.5,
                );
                let sa = if palette.is_dark { 0.42 } else { 0.16 };
                draw_rounded_shadow(dc, &self.rc, bx, RADIUS, 3.0, 1.5, sa);
                fill_rounded(dc, bx, RADIUS, palette.surface_card);
                stroke_rounded(dc, bx, RADIUS, palette.border_strong, 1.0);

                if let Some(fg) = make_brush(dc, palette.text_primary) {
                    let tbox = rect_f(
                        bx.left + PAD_X,
                        bx.top + PAD_Y,
                        bx.right - PAD_X,
                        bx.bottom - PAD_Y,
                    );
                    draw_text(dc, text, &fmt, tbox, &fg, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
            },
        );
        if !rendered {
            return;
        }

        // SAFETY: Showing non-activating tooltip window and arming its 6000ms auto-hide timer.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetTimer(Some(hwnd), TIP_HIDE_TIMER_ID, 6000, None);
        }
        *self.visible.borrow_mut() = true;
    }

    pub fn hide(&self) {
        let hwnd = *self.hwnd.borrow();
        if !hwnd.0.is_null() {
            // SAFETY: Canceling timer and hiding owned tooltip HWND.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIP_HIDE_TIMER_ID);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        *self.visible.borrow_mut() = false;
    }
}

impl Drop for FluentToolTip {
    fn drop(&mut self) {
        self.surface.borrow_mut().reset();
        let hwnd = *self.hwnd.borrow();
        if !hwnd.0.is_null() {
            // SAFETY: Destroying owned tooltip window on drop.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            *self.hwnd.borrow_mut() = HWND::default();
        }
    }
}

unsafe extern "system" fn tooltip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_TIMER && wp.0 == TIP_HIDE_TIMER_ID {
        // SAFETY: Auto-hiding tooltip window when timer expires.
        unsafe {
            let _ = KillTimer(Some(hwnd), TIP_HIDE_TIMER_ID);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        return LRESULT(0);
    }
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    // SAFETY: Forwarding unhandled messages to `DefWindowProcW`.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

// ---------------------------------------------------------------------------
// Modal Fluent Popup Menu (EditMenu & ComboBox Dropdown)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct PopupMenuItem {
    pub label: String,
    pub shortcut: String,
    pub icon: IconId,
    pub has_icon: bool,
    pub enabled: bool,
    pub selected: bool,
}

impl PopupMenuItem {
    pub fn text(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            shortcut: String::new(),
            icon: IconId::Edit,
            has_icon: false,
            enabled: true,
            selected: false,
        }
    }

    pub fn with_icon_shortcut(
        label: impl Into<String>,
        icon: IconId,
        shortcut: impl Into<String>,
        enabled: bool,
    ) -> Self {
        Self {
            label: label.into(),
            shortcut: shortcut.into(),
            icon,
            has_icon: true,
            enabled,
            selected: false,
        }
    }
}

struct PopupMenuState<'a> {
    rc: &'a RenderContext,
    palette: &'a ThemePalette,
    items: &'a [PopupMenuItem],
    surface: LayeredSurface,
    icons: IconRenderer,
    hwnd: HWND,
    dpi: f32,
    screen_x: i32,
    screen_y: i32,
    logical_w: i32,
    logical_h: i32,
    item_h: f32,
    margin: f32,
    pad: f32,
    radius: f32,
    hovered: i32,
    chosen: i32,
    lbutton_pressed: bool,
    done: bool,
    cursor: PCWSTR,
}

impl PopupMenuState<'_> {
    fn repaint(&mut self) {
        let margin = self.margin;
        let pad = self.pad;
        let radius = self.radius;
        let item_h = self.item_h;
        let hovered = self.hovered;
        let palette = self.palette;
        let rc = self.rc;
        let items = self.items;
        let icons = &mut self.icons;

        self.surface.render_to_hwnd(
            self.hwnd,
            rc,
            self.screen_x,
            self.screen_y,
            self.logical_w,
            self.logical_h,
            self.dpi,
            |dc, w, h| {
                let bx = rect_f(margin, margin, w - margin, h - margin);
                let sa = if palette.is_dark { 0.44 } else { 0.18 };
                draw_rounded_shadow(dc, rc, bx, radius, 4.0, 2.0, sa);
                fill_rounded(dc, bx, radius, palette.surface_card);
                stroke_rounded(dc, bx, radius, palette.border_strong, 1.0);

                let fmt = rc.create_text_format(
                    13.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                );
                let sc_fmt = rc.create_text_format(
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_TRAILING,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                );
                let fg_b = make_brush(dc, palette.text_primary);
                let sec_b = make_brush(dc, palette.text_secondary);
                let dis_b = make_brush(dc, palette.text_disabled);

                let mut y = bx.top + pad;
                for (idx, it) in items.iter().enumerate() {
                    let i = idx as i32;
                    let row = rect_f(bx.left + pad, y, bx.right - pad, y + item_h);
                    if it.selected {
                        fill_rounded(dc, row, 5.0, palette.accent_subtle);
                        let pill_cy = (row.top + row.bottom) * 0.5;
                        fill_rounded(
                            dc,
                            rect_f(row.left + 2.0, pill_cy - 8.0, row.left + 5.0, pill_cy + 8.0),
                            1.5,
                            palette.accent,
                        );
                    } else if i == hovered && it.enabled {
                        fill_rounded(dc, row, 5.0, palette.surface_hover);
                    }

                    let mut text_left = row.left + 12.0;
                    if it.has_icon {
                        let iy = (row.top + row.bottom) * 0.5 - 8.0;
                        icons.draw_icon(
                            dc,
                            it.icon,
                            rect_f(row.left + 10.0, iy, row.left + 26.0, iy + 16.0),
                            if it.enabled {
                                palette.icon_toolbar
                            } else {
                                palette.text_disabled
                            },
                        );
                        text_left = row.left + 34.0;
                    }

                    let tr = rect_f(text_left, row.top, row.right - 12.0, row.bottom);
                    let brush = if it.enabled {
                        fg_b.as_ref()
                    } else {
                        dis_b.as_ref()
                    };
                    if let (Some(f), Some(b)) = (fmt.as_ref(), brush) {
                        draw_text(dc, &it.label, f, tr, b, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                    if !it.shortcut.is_empty()
                        && let (Some(sf), Some(sb)) = (
                            sc_fmt.as_ref(),
                            if it.enabled {
                                sec_b.as_ref()
                            } else {
                                dis_b.as_ref()
                            },
                        )
                    {
                        draw_text(dc, &it.shortcut, sf, tr, sb, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                    y += item_h;
                }
            },
        );
    }

    fn hit_test_dip(&self, x: f32, y: f32) -> i32 {
        let top = self.margin + self.pad;
        if x < self.margin + self.pad
            || x > (self.logical_w as f32) - self.margin - self.pad
            || y < top
        {
            return -1;
        }
        let idx = ((y - top) / self.item_h) as i32;
        if idx < 0 || idx >= self.items.len() as i32 {
            return -1;
        }
        idx
    }
}

unsafe extern "system" fn popup_menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to boxed `RefCell<PopupMenuState>` for the lifetime of the modal loop.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
        as *const RefCell<PopupMenuState<'static>>;
    if ptr.is_null() {
        // SAFETY: Forwarding messages prior to user-data attachment.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    // SAFETY: Valid UI-thread `RefCell` pointer; borrows are dropped before forwarding to `DefWindowProcW`.
    let cell = unsafe { &*ptr };

    let handled: Option<LRESULT> = {
        let Ok(mut st) = cell.try_borrow_mut() else {
            // SAFETY: Fallback to default window procedure if reentered during a borrow.
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        };
        let scale = st.dpi / 96.0;

        match msg {
            WM_SETCURSOR => {
                if (lp.0 & 0xFFFF) as u32 == HTCLIENT {
                    // SAFETY: Setting cursor to standard Win32 cursor handle.
                    unsafe {
                        if let Ok(cur) = LoadCursorW(None, st.cursor) {
                            SetCursor(Some(cur));
                        }
                    }
                    Some(LRESULT(1))
                } else {
                    None
                }
            }
            WM_MOUSEMOVE => {
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;
                let idx = st.hit_test_dip(x, y);
                if idx != st.hovered {
                    st.hovered = idx;
                    st.repaint();
                }
                st.cursor = if idx >= 0 && st.items[idx as usize].enabled {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                // SAFETY: Updating cursor immediately on hover transition.
                unsafe {
                    if let Ok(cur) = LoadCursorW(None, st.cursor) {
                        SetCursor(Some(cur));
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;
                let bx = rect_f(
                    st.margin,
                    st.margin,
                    st.logical_w as f32 - st.margin,
                    st.logical_h as f32 - st.margin,
                );
                if !rect_contains(bx, x, y) || msg != WM_LBUTTONDOWN {
                    st.lbutton_pressed = false;
                    st.done = true;
                    wake_modal_loop(hwnd);
                    return LRESULT(0);
                }
                // Wait for WM_LBUTTONUP to commit the selection so the popup absorbs the matching
                // mouse-up and never leaks a click-through WM_LBUTTONUP to controls underneath.
                st.lbutton_pressed = true;
                let idx = st.hit_test_dip(x, y);
                if idx != st.hovered {
                    st.hovered = idx;
                    st.repaint();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if !st.lbutton_pressed {
                    return LRESULT(0);
                }
                st.lbutton_pressed = false;
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;
                let idx = st.hit_test_dip(x, y);
                if idx >= 0 && st.items[idx as usize].enabled {
                    st.chosen = idx;
                }
                st.done = true;
                wake_modal_loop(hwnd);
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                st.done = true;
                wake_modal_loop(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let vk = wp.0 as u16;
                if vk == VK_ESCAPE.0 {
                    st.done = true;
                    wake_modal_loop(hwnd);
                    Some(LRESULT(0))
                } else if (vk == VK_RETURN.0 || vk == VK_SPACE.0)
                    && st.hovered >= 0
                    && st.items[st.hovered as usize].enabled
                {
                    st.chosen = st.hovered;
                    st.done = true;
                    wake_modal_loop(hwnd);
                    Some(LRESULT(0))
                } else if vk == VK_DOWN.0 || vk == VK_UP.0 {
                    let n = st.items.len() as i32;
                    if n > 0 {
                        let dir = if vk == VK_DOWN.0 { 1 } else { -1 };
                        let mut cur = if st.hovered < 0 {
                            if dir > 0 { -1 } else { 0 }
                        } else {
                            st.hovered
                        };
                        for _ in 0..n {
                            cur = (cur + dir + n) % n;
                            if st.items[cur as usize].enabled {
                                st.hovered = cur;
                                st.repaint();
                                break;
                            }
                        }
                    }
                    Some(LRESULT(0))
                } else {
                    None
                }
            }
            WM_KILLFOCUS | WM_CANCELMODE | WM_CAPTURECHANGED | WM_ACTIVATEAPP => {
                if msg != WM_ACTIVATEAPP || wp.0 == 0 {
                    st.done = true;
                    wake_modal_loop(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_CLOSE => {
                st.done = true;
                wake_modal_loop(hwnd);
                Some(LRESULT(0))
            }
            WM_DESTROY => {
                st.done = true;
                wake_modal_loop(hwnd);
                None
            }
            _ => None,
        }
    };

    if let Some(res) = handled {
        return res;
    }

    // SAFETY: Forwarding unhandled messages to `DefWindowProcW` with no active `RefCell` borrow.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Shows a modal-loop Fluent rounded popup menu (EditMenu or ComboBox dropdown).
/// Returns chosen item index `0..N-1`, or `-1` if dismissed.
pub fn show_fluent_popup_menu(
    owner: HWND,
    rc: &RenderContext,
    palette: &ThemePalette,
    items: &[PopupMenuItem],
    anchor_screen: POINT,
    open_upwards: bool,
    min_width_dip: i32,
) -> i32 {
    if items.is_empty() {
        return -1;
    }

    static REGISTERED: std::sync::Once = std::sync::Once::new();
    let class_wide = to_wide_null(POPUP_MENU_CLASS);
    REGISTERED.call_once(|| {
        // SAFETY: Registering the popup menu window class once per process.
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(popup_menu_wnd_proc),
                hInstance: hinst,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(class_wide.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        }
    });

    let dpi = dpi_for_hwnd(owner);
    let scale = dpi / 96.0;

    let mut max_label = min_width_dip as f32;
    let mut any_icon = false;
    for it in items {
        if it.has_icon {
            any_icon = true;
        }
        let w = measure_text_width(rc, &it.label, 13.0, DWRITE_FONT_WEIGHT_NORMAL);
        let sc_w = if it.shortcut.is_empty() {
            0.0
        } else {
            24.0 + measure_text_width(rc, &it.shortcut, 12.0, DWRITE_FONT_WEIGHT_NORMAL)
        };
        max_label = max_label.max(w + sc_w + if it.has_icon { 58.0 } else { 28.0 });
    }
    let item_h = if any_icon { 34.0 } else { 32.0 };
    let margin = 12.0_f32;
    let pad = 4.0_f32;
    let logical_w = (max_label + pad * 2.0 + margin * 2.0).ceil() as i32;
    let logical_h = (item_h * items.len() as f32 + pad * 2.0 + margin * 2.0).ceil() as i32;

    let px_w = (logical_w as f32 * scale).round() as i32;
    let px_h = (logical_h as f32 * scale).round() as i32;
    let margin_px = (margin * scale).round() as i32;

    let work = monitor_work_area_for_point(anchor_screen);
    let mut screen_x = anchor_screen.x - margin_px;
    let mut screen_y = if open_upwards {
        anchor_screen.y - px_h + margin_px
    } else {
        anchor_screen.y - margin_px
    };

    if screen_y < work.top + 4 {
        screen_y = anchor_screen.y - margin_px;
    }
    if screen_y + px_h > work.bottom - 4 {
        screen_y = (work.bottom - px_h - 4).max(work.top + 4);
    }
    let max_x = (work.right - px_w - 4).max(work.left + 4);
    screen_x = screen_x.clamp(work.left + 4, max_x);

    let mut st = Box::new(PopupMenuState {
        rc,
        palette,
        items,
        surface: LayeredSurface::new(),
        icons: IconRenderer::new(),
        hwnd: HWND::default(),
        dpi,
        screen_x,
        screen_y,
        logical_w,
        logical_h,
        item_h,
        margin,
        pad,
        radius: 8.0,
        hovered: -1,
        chosen: -1,
        lbutton_pressed: false,
        done: false,
        cursor: IDC_ARROW,
    });

    let empty_wide = [0u16];
    // SAFETY: Creating layered topmost popup menu window.
    let hwnd = unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            PCWSTR(class_wide.as_ptr()),
            PCWSTR(empty_wide.as_ptr()),
            WS_POPUP,
            st.screen_x,
            st.screen_y,
            px_w,
            px_h,
            if owner.0.is_null() { None } else { Some(owner) },
            None,
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    if hwnd.0.is_null() {
        return -1;
    }
    st.hwnd = hwnd;

    let st_cell = Box::new(RefCell::new(*st));
    let st_ptr: *mut RefCell<PopupMenuState<'_>> = Box::into_raw(st_cell);
    // SAFETY: Attaching owned raw `RefCell` pointer; reclaimed via `Box::from_raw` after `DestroyWindow`.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, st_ptr as isize);
        (*st_ptr).borrow_mut().repaint();
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetFocus(Some(hwnd));
        let _ = SetCapture(hwnd);
    }

    let mut msg = MSG::default();
    let mut gm = 1i32;
    // SAFETY: Reading `done` via `RefCell` borrow and checking live HWND without aliasing.
    while !unsafe { (*st_ptr).borrow().done || !IsWindow(Some(hwnd)).as_bool() } {
        // SAFETY: Standard Win32 modal popup message loop.
        gm = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
        if gm <= 0 {
            break;
        }
        if matches!(
            msg.message,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN
        ) {
            let mut pt = POINT::default();
            let mut r = RECT::default();
            // SAFETY: Checking whether click occurred outside popup window bounds.
            unsafe {
                let _ = GetCursorPos(&mut pt);
                let _ = GetWindowRect(hwnd, &mut r);
                if !PtInRect(&r, pt).as_bool() {
                    (*st_ptr).borrow_mut().done = true;
                    break;
                }
            }
        }
        // SAFETY: Standard Win32 message dispatch.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if gm == 0 {
        // SAFETY: Re-posting WM_QUIT so the outer application loop terminates cleanly.
        unsafe {
            PostQuitMessage(msg.wParam.0 as i32);
        }
    }

    // SAFETY: Releasing capture, detaching user data, destroying popup, and reclaiming `st_ptr`.
    let mut st = unsafe {
        if GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
        if IsWindow(Some(hwnd)).as_bool() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        Box::from_raw(st_ptr).into_inner()
    };
    st.icons.clear();
    st.surface.reset();
    if !owner.0.is_null()
        // SAFETY: Validating owner handle before restoring focus.
        && unsafe { IsWindow(Some(owner)) }.as_bool()
    {
        // SAFETY: Restoring focus to valid owner HWND.
        unsafe {
            let _ = SetFocus(Some(owner));
        }
    }
    st.chosen
}
