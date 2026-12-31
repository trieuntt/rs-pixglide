use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use photos_core::SUPPORTED_EXTENSIONS;
use photos_win32::{FileAssociationManager, SettingsManager, to_wide_null};
use windows::Win32::Foundation::{
    D2DERR_RECREATE_TARGET, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE,
    ID2D1Brush, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, InvalidateRect, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
    VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetClientRect, GetMessageW, GetWindowLongPtrW, HTCLIENT, IDC_ARROW, IDC_HAND, IsWindow,
    LoadCursorW, MINMAXINFO, MSG, PostQuitMessage, RegisterClassExW, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOZORDER, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    WINDOW_EX_STYLE, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SIZE, WNDCLASSEXW, WS_CAPTION,
    WS_EX_DLGMODALFRAME, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_OVERLAPPEDWINDOW,
    WS_SYSMENU,
};
use windows::core::PCWSTR;

use crate::dialogs::{OwnerModalGuard, center_over_owner, load_app_icon, wake_modal_loop};
use crate::icons::{IconId, IconRenderer};
use crate::popup::{
    PopupMenuItem, dpi_for_hwnd, get_x_lparam, get_y_lparam, show_fluent_popup_menu,
};
use crate::render_context::{RenderContext, WindowRenderTarget};
use crate::theme::{CanvasBackdrop, ThemeManager, ThemePalette};
use crate::widgets::{
    ButtonVariant, WidgetState, draw_button, draw_card, draw_checkbox, draw_combobox,
    draw_scrollbar_v, draw_text, fill_rounded, make_brush, point_f, rect_contains, rect_f,
    stroke_rounded,
};

pub const NOTICE_DIALOG_CLASS: &str = "PhotosNoticeDialog";
pub const SETTINGS_DIALOG_CLASS: &str = "PhotosSettingsDialog";

// ============================================================================
// NoticeDialog & ConfirmDialog
// ============================================================================

struct NoticeState<'a> {
    rc: &'a RenderContext,
    theme_mgr: &'a ThemeManager,
    rt: WindowRenderTarget,
    icons: IconRenderer,
    hwnd: HWND,

    title: String,
    message: String,
    is_error: bool,
    is_confirm: bool,
    icon: IconId,

    btn_ok: D2D_RECT_F,
    btn_no: D2D_RECT_F,
    btn_yes: D2D_RECT_F,
    hovered_btn: i32,
    pressed_btn: i32,
    focused_btn: i32,
    tracking_leave: bool,
    cursor: PCWSTR,
    accepted: bool,
    done: bool,
}

impl NoticeState<'_> {
    fn invalidate(&self) {
        if !self.hwnd.0.is_null() {
            // SAFETY: Invalidating owned dialog window rect.
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn recover_target(&mut self) {
        // SAFETY: Validating dialog HWND before target recovery.
        if self.hwnd.0.is_null() || !unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            return;
        }
        self.icons.clear();
        let generation = self.rt.device_generation;
        self.rt.reset();
        if self.rc.recover_device_lost(generation) {
            let mut cr = RECT::default();
            // SAFETY: Querying client rect of valid dialog HWND.
            unsafe {
                let _ = GetClientRect(self.hwnd, &mut cr);
            }
            self.rc.create_window_target(
                self.hwnd,
                cr.right.max(1) as u32,
                cr.bottom.max(1) as u32,
                dpi_for_hwnd(self.hwnd),
                &mut self.rt,
            );
            self.invalidate();
        }
    }

    fn paint(&mut self) {
        if !self.rt.valid() {
            self.recover_target();
            return;
        }
        let pal = self.theme_mgr.palette();
        let p = &pal;
        let w = self.rt.pixel_width as f32 * 96.0 / self.rt.dpi;
        let h = self.rt.pixel_height as f32 * 96.0 / self.rt.dpi;
        let Some(dc) = self.rt.dc.clone() else {
            return;
        };

        // SAFETY: Beginning Direct2D frame.
        unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&p.surface_panel));
        }

        let ic_col = if self.is_error {
            p.danger_icon
        } else {
            p.accent
        };
        self.icons
            .draw_icon(&dc, self.icon, rect_f(20.0, 18.0, 44.0, 42.0), ic_col);

        let text_x = 18.0 + 28.0 + 12.0;
        let text_w = (w - text_x - 18.0).max(120.0);

        let pri_b = make_brush(&dc, p.text_primary);
        let sec_b = make_brush(&dc, p.text_secondary);

        let t_fmt = self.rc.create_wrapping_text_format(
            16.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let m_fmt = self.rc.create_wrapping_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_WRAP,
        );

        let btn_y = h - 14.0 - 30.0;
        let body_clip = rect_f(0.0, 0.0, w, (btn_y - 8.0).max(16.0));
        // SAFETY: Clipping dialog body text cleanly above footer buttons.
        unsafe {
            dc.PushAxisAlignedClip(&body_clip, D2D1_ANTIALIAS_MODE_ALIASED);
        }

        let mut ty = 16.0_f32;
        if let (Some(tf), Some(pb)) = (&t_fmt, &pri_b)
            && let Some(t_lay) = self
                .rc
                .create_text_layout_str(&self.title, tf, text_w, 200.0)
        {
            let base: ID2D1Brush = pb.clone().into();
            // SAFETY: Drawing dialog title layout.
            unsafe {
                ID2D1RenderTarget::DrawTextLayout(
                    &dc,
                    point_f(text_x, ty),
                    &t_lay,
                    &base,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            let mut tm = DWRITE_TEXT_METRICS::default();
            // SAFETY: Reading metrics from valid layout.
            if unsafe { t_lay.GetMetrics(&mut tm) }.is_ok() {
                ty += tm.height + 6.0;
            }
        }
        if let (Some(mf), Some(sb)) = (&m_fmt, &sec_b)
            && let Some(m_lay) = self
                .rc
                .create_text_layout_str(&self.message, mf, text_w, 400.0)
        {
            let base: ID2D1Brush = sb.clone().into();
            // SAFETY: Drawing dialog message layout.
            unsafe {
                ID2D1RenderTarget::DrawTextLayout(
                    &dc,
                    point_f(text_x, ty),
                    &m_lay,
                    &base,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }

        // SAFETY: Matching `PopAxisAlignedClip` for dialog body.
        unsafe {
            dc.PopAxisAlignedClip();
        }
        if self.is_confirm {
            self.btn_yes = rect_f(w - 18.0 - 74.0, btn_y, w - 18.0, btn_y + 30.0);
            self.btn_no = rect_f(
                self.btn_yes.left - 8.0 - 74.0,
                btn_y,
                self.btn_yes.left - 8.0,
                btn_y + 30.0,
            );
            draw_button(
                &dc,
                self.rc,
                self.btn_no,
                "No",
                ButtonVariant::Secondary,
                &WidgetState {
                    hovered: self.hovered_btn == 1,
                    pressed: self.pressed_btn == 1,
                    focused: self.focused_btn == 1,
                    ..Default::default()
                },
                p,
            );
            draw_button(
                &dc,
                self.rc,
                self.btn_yes,
                "Yes",
                ButtonVariant::Danger,
                &WidgetState {
                    hovered: self.hovered_btn == 0,
                    pressed: self.pressed_btn == 0,
                    focused: self.focused_btn == 0,
                    ..Default::default()
                },
                p,
            );
        } else {
            self.btn_ok = rect_f(w - 18.0 - 76.0, btn_y, w - 18.0, btn_y + 30.0);
            draw_button(
                &dc,
                self.rc,
                self.btn_ok,
                "OK",
                ButtonVariant::Primary,
                &WidgetState {
                    hovered: self.hovered_btn == 0,
                    pressed: self.pressed_btn == 0,
                    focused: self.focused_btn == 0,
                    ..Default::default()
                },
                p,
            );
        }

        // SAFETY: Ending frame and presenting swap chain.
        let end_res = unsafe { dc.EndDraw(None, None) };
        if let Err(e) = end_res {
            if e.code() == D2DERR_RECREATE_TARGET {
                self.recover_target();
            }
        } else {
            let hr = self.rc.present(&self.rt, false);
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                self.recover_target();
            }
        }
    }
}

unsafe extern "system" fn notice_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to boxed `RefCell<NoticeState>` for the lifetime of the modal loop.
    let ptr =
        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<NoticeState<'static>>;
    if ptr.is_null() {
        // SAFETY: Forwarding messages prior to user-data attachment.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    // SAFETY: Valid UI-thread `RefCell` pointer; never held borrowed across reentrant Win32 calls.
    let cell = unsafe { &*ptr };

    if msg == WM_DPICHANGED {
        let new_dpi = ((wp.0 >> 16) & 0xFFFF) as f32;
        // SAFETY: `lp` points to Win32 suggested `RECT`.
        let sug = unsafe { *(lp.0 as *const RECT) };
        let mut cr = RECT::default();
        // SAFETY: Resizing window before borrowing state so synchronous `WM_SIZE` never aliases.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                sug.left,
                sug.top,
                sug.right - sug.left,
                sug.bottom - sug.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = GetClientRect(hwnd, &mut cr);
        }
        if let Ok(mut st) = cell.try_borrow_mut() {
            st.icons.clear();
            if !st.rc.resize_window_target(
                &mut st.rt,
                cr.right.max(1) as u32,
                cr.bottom.max(1) as u32,
                new_dpi,
            ) {
                st.recover_target();
            } else {
                st.invalidate();
            }
        }
        return LRESULT(0);
    }

    let handled: Option<LRESULT> = {
        let Ok(mut st) = cell.try_borrow_mut() else {
            // SAFETY: Fallback to default window procedure if reentered during a borrow.
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        };
        let scale = (if st.rt.dpi > 0.0 { st.rt.dpi } else { 96.0 }) / 96.0;

        match msg {
            WM_SETCURSOR => {
                if (lp.0 & 0xFFFF) as u32 == HTCLIENT {
                    // SAFETY: Setting Win32 cursor handle.
                    unsafe {
                        if let Ok(c) = LoadCursorW(None, st.cursor) {
                            SetCursor(Some(c));
                        }
                    }
                    Some(LRESULT(1))
                } else {
                    None
                }
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                // SAFETY: Standard BeginPaint / EndPaint pair.
                unsafe {
                    let _ = BeginPaint(hwnd, &mut ps);
                }
                st.paint();
                // SAFETY: Matching EndPaint.
                unsafe {
                    let _ = EndPaint(hwnd, &ps);
                }
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_SIZE => {
                let w = (lp.0 & 0xFFFF) as u32;
                let h = ((lp.0 >> 16) & 0xFFFF) as u32;
                if w > 0 && h > 0 {
                    if !st
                        .rc
                        .resize_window_target(&mut st.rt, w, h, dpi_for_hwnd(hwnd))
                    {
                        st.recover_target();
                    } else {
                        st.invalidate();
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if !st.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: Registering `WM_MOUSELEAVE` tracking.
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    st.tracking_leave = true;
                }
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;
                let mut nh = -1;
                if st.is_confirm {
                    if rect_contains(st.btn_yes, x, y) {
                        nh = 0;
                    } else if rect_contains(st.btn_no, x, y) {
                        nh = 1;
                    }
                } else if rect_contains(st.btn_ok, x, y) {
                    nh = 0;
                }
                if nh != st.hovered_btn {
                    st.hovered_btn = nh;
                    st.invalidate();
                }
                st.cursor = if nh >= 0 { IDC_HAND } else { IDC_ARROW };
                // SAFETY: Updating hover cursor.
                unsafe {
                    if let Ok(c) = LoadCursorW(None, st.cursor) {
                        SetCursor(Some(c));
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                st.tracking_leave = false;
                if st.hovered_btn != -1 {
                    st.hovered_btn = -1;
                    st.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;
                st.pressed_btn = -1;
                if st.is_confirm {
                    if rect_contains(st.btn_yes, x, y) {
                        st.pressed_btn = 0;
                    } else if rect_contains(st.btn_no, x, y) {
                        st.pressed_btn = 1;
                    }
                } else if rect_contains(st.btn_ok, x, y) {
                    st.pressed_btn = 0;
                }
                if st.pressed_btn != -1 {
                    st.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let pressed = st.pressed_btn;
                st.pressed_btn = -1;
                if pressed == -1 {
                    return LRESULT(0);
                }
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;
                if st.is_confirm {
                    if pressed == 0 && rect_contains(st.btn_yes, x, y) {
                        st.accepted = true;
                        st.done = true;
                    } else if pressed == 1 && rect_contains(st.btn_no, x, y) {
                        st.accepted = false;
                        st.done = true;
                    }
                } else if pressed == 0 && rect_contains(st.btn_ok, x, y) {
                    st.accepted = true;
                    st.done = true;
                }
                if st.done {
                    wake_modal_loop(hwnd);
                } else {
                    st.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS => {
                if st.pressed_btn != -1 {
                    st.pressed_btn = -1;
                    st.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let vk = wp.0 as u16;
                if vk == VK_ESCAPE.0 {
                    st.accepted = false;
                    st.done = true;
                    wake_modal_loop(hwnd);
                    Some(LRESULT(0))
                } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
                    st.accepted = st.focused_btn != 1;
                    st.done = true;
                    wake_modal_loop(hwnd);
                    Some(LRESULT(0))
                } else if (vk == VK_TAB.0 || vk == VK_LEFT.0 || vk == VK_RIGHT.0) && st.is_confirm {
                    st.focused_btn = if st.focused_btn == 1 { 0 } else { 1 };
                    st.invalidate();
                    Some(LRESULT(0))
                } else {
                    None
                }
            }
            WM_CLOSE => {
                st.accepted = false;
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

#[allow(clippy::too_many_arguments)]
fn run_notice_modal(
    owner: HWND,
    rc: &RenderContext,
    theme_mgr: &ThemeManager,
    title: &str,
    message: &str,
    is_error: bool,
    is_confirm: bool,
    icon: IconId,
) -> bool {
    static REG: std::sync::Once = std::sync::Once::new();
    let class_wide = to_wide_null(NOTICE_DIALOG_CLASS);
    REG.call_once(|| {
        // SAFETY: Registering Notice/Confirm dialog class once per process.
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(notice_wnd_proc),
                hInstance: hinst,
                hIcon: load_app_icon(hinst),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(class_wide.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        }
    });

    let mut st = Box::new(NoticeState {
        rc,
        theme_mgr,
        rt: WindowRenderTarget::new(),
        icons: IconRenderer::new(),
        hwnd: HWND::default(),
        title: title.to_string(),
        message: message.to_string(),
        is_error,
        is_confirm,
        icon,
        btn_ok: D2D_RECT_F::default(),
        btn_no: D2D_RECT_F::default(),
        btn_yes: D2D_RECT_F::default(),
        hovered_btn: -1,
        pressed_btn: -1,
        focused_btn: -1,
        tracking_leave: false,
        cursor: IDC_ARROW,
        accepted: false,
        done: false,
    });

    let dpi = dpi_for_hwnd(owner);
    let scale = dpi / 96.0;
    let min_w = if is_confirm { 380.0_f32 } else { 360.0_f32 };
    let max_w = 480.0_f32;
    let t_fmt = rc.create_wrapping_text_format(
        16.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        DWRITE_WORD_WRAPPING_WRAP,
    );
    let m_fmt = rc.create_wrapping_text_format(
        13.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        DWRITE_WORD_WRAPPING_WRAP,
    );

    let text_w = max_w - (18.0 + 28.0 + 12.0 + 18.0);
    let mut title_h = 22.0_f32;
    let mut msg_h = 22.0_f32;
    let mut need_w = min_w;
    if let Some(tf) = &t_fmt
        && let Some(tl) = rc.create_text_layout_str(&st.title, tf, text_w, 200.0)
    {
        let mut tm = DWRITE_TEXT_METRICS::default();
        // SAFETY: Reading metrics from valid layout.
        if unsafe { tl.GetMetrics(&mut tm) }.is_ok() {
            title_h = tm.height;
            need_w = need_w.max(tm.width + 78.0);
        }
    }
    if let Some(mf) = &m_fmt
        && let Some(ml) = rc.create_text_layout_str(&st.message, mf, text_w, 400.0)
    {
        let mut tm = DWRITE_TEXT_METRICS::default();
        // SAFETY: Reading metrics from valid layout.
        if unsafe { ml.GetMetrics(&mut tm) }.is_ok() {
            msg_h = tm.height + 4.0;
            need_w = need_w.max(tm.width + 78.0);
        }
    }

    let dip_w = need_w.ceil().clamp(min_w, max_w);
    let dip_h = (16.0 + title_h + 6.0 + msg_h + 18.0 + 30.0 + 14.0)
        .ceil()
        .clamp(132.0, 520.0);

    let mut wr = RECT {
        left: 0,
        top: 0,
        right: (dip_w * scale).round() as i32,
        bottom: (dip_h * scale).round() as i32,
    };
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    // SAFETY: Computing outer window rect for the desired DIP client dimensions.
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut wr, style, false, WS_EX_DLGMODALFRAME, dpi as u32);
    }

    let title_wide = to_wide_null(&st.title);
    // SAFETY: Creating modal Notice/Confirm dialog HWND.
    let hwnd = unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            PCWSTR(class_wide.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            wr.right - wr.left,
            wr.bottom - wr.top,
            if owner.0.is_null() { None } else { Some(owner) },
            None,
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    if hwnd.0.is_null() {
        return false;
    }
    st.hwnd = hwnd;

    let st_cell = Box::new(RefCell::new(*st));
    let st_ptr: *mut RefCell<NoticeState<'_>> = Box::into_raw(st_cell);
    let listener_key = st_ptr as usize;
    // SAFETY: Attaching owned raw `RefCell` pointer; reclaimed via `Box::from_raw` after `DestroyWindow`.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, st_ptr as isize);
    }
    theme_mgr.apply_window_titlebar(hwnd);
    theme_mgr.add_listener(
        listener_key,
        Rc::new(move |_| {
            // SAFETY: Invalidating live dialog HWND on theme change.
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
        }),
    );
    center_over_owner(hwnd, owner, wr.right - wr.left, wr.bottom - wr.top);

    let mut cr = RECT::default();
    // SAFETY: Initializing window target, painting initial frame, and showing modal dialog.
    unsafe {
        let _ = GetClientRect(hwnd, &mut cr);
        {
            let mut s = (*st_ptr).borrow_mut();
            rc.create_window_target(
                hwnd,
                cr.right.max(1) as u32,
                cr.bottom.max(1) as u32,
                dpi,
                &mut s.rt,
            );
        }
        (*st_ptr).borrow_mut().paint();
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
    let mut owner_guard = OwnerModalGuard::disable(owner);

    let mut msg = MSG::default();
    let mut gm = 1i32;
    loop {
        // SAFETY: Reading `done` via `RefCell` borrow and checking live HWND without aliasing.
        if unsafe { (*st_ptr).borrow().done || !IsWindow(Some(hwnd)).as_bool() } {
            break;
        }
        // SAFETY: Standard modal message loop.
        gm = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
        if gm <= 0 {
            break;
        }
        // SAFETY: Dispatching modal dialog message.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if gm == 0 {
        // SAFETY: Re-posting WM_QUIT.
        unsafe {
            PostQuitMessage(msg.wParam.0 as i32);
        }
    }

    theme_mgr.remove_listener(listener_key);
    theme_mgr.untrack_window(hwnd);
    owner_guard.restore_before_destroy(hwnd);
    // SAFETY: Destroying dialog window after owner re-enable/activation and reclaiming boxed state.
    let mut st = unsafe {
        if IsWindow(Some(hwnd)).as_bool() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        Box::from_raw(st_ptr).into_inner()
    };
    st.icons.clear();
    st.rt.reset();
    st.accepted
}

pub fn show_notice_dialog(
    owner: HWND,
    rc: &RenderContext,
    theme_mgr: &ThemeManager,
    title: &str,
    message: &str,
    is_error: bool,
    icon: IconId,
) {
    let _ = run_notice_modal(owner, rc, theme_mgr, title, message, is_error, false, icon);
}

/// Theme-synced Yes/No confirmation dialog (No Secondary + Yes Danger default, delete icon).
pub fn show_confirm_dialog(
    owner: HWND,
    rc: &RenderContext,
    theme_mgr: &ThemeManager,
    title: &str,
    message: &str,
) -> bool {
    run_notice_modal(
        owner,
        rc,
        theme_mgr,
        title,
        message,
        true,
        true,
        IconId::Delete,
    )
}

// ============================================================================
// SettingsDialog (2 Tabs: General + Windows Integration)
// ============================================================================

struct SettingsState<'a> {
    rc: &'a RenderContext,
    theme_mgr: &'a ThemeManager,
    settings: &'a SettingsManager,
    file_assoc: &'a FileAssociationManager,
    rt: WindowRenderTarget,
    icons: IconRenderer,
    hwnd: HWND,

    active_tab: i32,
    hover_tab: i32,
    pressed_tab: i32,
    tab_rects: Vec<D2D_RECT_F>,

    // Tab 0 (Appearance) & Tab 1 (Viewer)
    gen_scroll_y: f32,
    gen_content_h: f32,
    gen_view_rect: D2D_RECT_F,
    gen_thumb_rect: D2D_RECT_F,
    theme_combo_rect: D2D_RECT_F,
    backdrop_combo_rect: D2D_RECT_F,
    filmstrip_cb_rect: D2D_RECT_F,
    clear_recent_btn_rect: D2D_RECT_F,
    has_recent_files: bool,
    wheel_combo_rect: D2D_RECT_F,
    loop_cb_rect: D2D_RECT_F,
    confirm_cb_rect: D2D_RECT_F,
    remember_cb_rect: D2D_RECT_F,
    hover_gen: i32,
    pressed_gen: i32,
    dragging_gen_thumb: bool,
    gen_thumb_offset: f32,

    // Tab 1 (Integration)
    assoc_checked: BTreeSet<String>,
    ow_checked: BTreeSet<String>,
    int_scroll_y: f32,
    int_content_h: f32,
    int_body_rect: D2D_RECT_F,
    int_thumb_rect: D2D_RECT_F,
    hover_row: i32,
    hover_int_col: i32,
    hover_int_btn: i32,
    pressed_int_btn: i32,
    pressed_int_row: i32,
    pressed_int_col: i32,
    btn_default_apps: D2D_RECT_F,
    btn_select_all: D2D_RECT_F,
    btn_deselect_all: D2D_RECT_F,
    btn_apply: D2D_RECT_F,
    dragging_int_thumb: bool,
    int_thumb_offset: f32,

    tracking_leave: bool,
    cursor: PCWSTR,
    done: bool,
}

impl SettingsState<'_> {
    fn invalidate(&self) {
        if !self.hwnd.0.is_null() {
            // SAFETY: Invalidating owned Settings dialog HWND.
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn integration_checkbox_rect(&self, row: i32, col: i32) -> D2D_RECT_F {
        let tw = (self.int_body_rect.right - self.int_body_rect.left) - 34.0;
        let col2_w = tw * 0.25;
        let c2_x = self.int_body_rect.left + 13.0 + tw * 0.50;
        let c3_x = c2_x + col2_w;
        let cell_l = if col == 0 { c2_x } else { c3_x };
        let cx = cell_l + col2_w * 0.5;
        let cy = self.int_body_rect.top + (row as f32) * 34.0 - self.int_scroll_y + 17.0;
        rect_f(cx - 8.0, cy - 8.0, cx + 8.0, cy + 8.0)
    }

    fn hit_test_integration_checkbox(&self, row: i32, x: f32, y: f32) -> i32 {
        if row < 0 || row >= SUPPORTED_EXTENSIONS.len() as i32 {
            return -1;
        }
        if rect_contains(self.integration_checkbox_rect(row, 0), x, y) {
            return 0;
        }
        if rect_contains(self.integration_checkbox_rect(row, 1), x, y) {
            return 1;
        }
        -1
    }

    fn clear_press_state(&mut self) {
        self.pressed_tab = -1;
        self.pressed_gen = -1;
        self.pressed_int_btn = -1;
        self.pressed_int_row = -1;
        self.pressed_int_col = -1;
    }

    fn recover_target(&mut self) {
        // SAFETY: Validating dialog HWND before target recovery.
        if self.hwnd.0.is_null() || !unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            return;
        }
        self.icons.clear();
        let generation = self.rt.device_generation;
        self.rt.reset();
        if self.rc.recover_device_lost(generation) {
            let mut cr = RECT::default();
            // SAFETY: Querying client rect of valid dialog HWND.
            unsafe {
                let _ = GetClientRect(self.hwnd, &mut cr);
            }
            self.rc.create_window_target(
                self.hwnd,
                cr.right.max(1) as u32,
                cr.bottom.max(1) as u32,
                dpi_for_hwnd(self.hwnd),
                &mut self.rt,
            );
            self.invalidate();
        }
    }

    fn paint(&mut self) {
        if !self.rt.valid() {
            self.recover_target();
            return;
        }
        let pal = self.theme_mgr.palette();
        let p = &pal;
        let w = self.rt.pixel_width as f32 * 96.0 / self.rt.dpi;
        let h = self.rt.pixel_height as f32 * 96.0 / self.rt.dpi;
        let Some(dc) = self.rt.dc.clone() else {
            return;
        };

        // SAFETY: Beginning Direct2D frame.
        unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&p.surface_panel));
        }

        // Left Windows 11 Navigation Sidebar
        let sidebar_w = 166.0_f32;
        let sidebar = rect_f(0.0, 0.0, sidebar_w, h);
        if let Some(sb_bg) = make_brush(&dc, p.surface_toolbar) {
            // SAFETY: Filling left sidebar rail.
            unsafe {
                dc.FillRectangle(&sidebar, &sb_bg);
            }
        }
        if let Some(div_b) = make_brush(&dc, p.border_subtle) {
            // SAFETY: Drawing crisp 1px sidebar divider.
            unsafe {
                dc.FillRectangle(&rect_f(sidebar_w, 0.0, sidebar_w + 1.0, h), &div_b);
            }
        }

        let nav_items: [(&str, IconId); 4] = [
            ("Appearance", IconId::Backdrop),
            ("Viewer", IconId::Settings),
            ("Integration", IconId::Explorer),
            ("Shortcuts", IconId::Info),
        ];
        self.tab_rects.clear();
        let nav_fmt = self.rc.create_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        let nav_active_fmt = self.rc.create_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        let nav_pri = make_brush(&dc, p.text_primary);
        let nav_sec = make_brush(&dc, p.text_secondary);

        let mut ny = 16.0_f32;
        for (i, &(label, icon)) in nav_items.iter().enumerate() {
            let idx = i as i32;
            let row = rect_f(10.0, ny, sidebar_w - 10.0, ny + 36.0);
            self.tab_rects.push(row);
            let is_active = self.active_tab == idx;
            let is_hover = self.hover_tab == idx;
            if is_active {
                fill_rounded(&dc, row, 7.0, p.accent_subtle);
                fill_rounded(
                    &dc,
                    rect_f(
                        row.left + 2.0,
                        row.top + 8.0,
                        row.left + 5.0,
                        row.bottom - 8.0,
                    ),
                    1.5,
                    p.accent,
                );
            } else if is_hover {
                fill_rounded(&dc, row, 7.0, p.surface_hover);
            }
            let iy = (row.top + row.bottom) * 0.5 - 8.0;
            self.icons.draw_icon(
                &dc,
                icon,
                rect_f(row.left + 12.0, iy, row.left + 28.0, iy + 16.0),
                if is_active { p.accent } else { p.icon_toolbar },
            );
            if let (Some(fmt), Some(b)) = (
                if is_active {
                    nav_active_fmt.as_ref()
                } else {
                    nav_fmt.as_ref()
                },
                if is_active {
                    nav_pri.as_ref()
                } else {
                    nav_sec.as_ref()
                },
            ) {
                draw_text(
                    &dc,
                    label,
                    fmt,
                    rect_f(row.left + 36.0, row.top, row.right - 8.0, row.bottom),
                    b,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            ny += 40.0;
        }

        // Subtle version badge at bottom of sidebar
        if let (Some(vf), Some(sb)) = (
            self.rc.create_text_format(
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ),
            nav_sec.as_ref(),
        ) {
            draw_text(
                &dc,
                concat!("Photos ", env!("CARGO_PKG_VERSION"), "  ·  Rust"),
                &vf,
                rect_f(18.0, h - 30.0, sidebar_w - 10.0, h - 10.0),
                sb,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }

        let pane = rect_f(sidebar_w + 20.0, 18.0, w - 18.0, h - 16.0);
        match self.active_tab {
            0 => self.paint_appearance(&dc, pane, p),
            1 => self.paint_viewer(&dc, pane, p),
            2 => self.paint_integration(&dc, pane, p),
            _ => self.paint_shortcuts(&dc, pane, p),
        }

        // SAFETY: Ending frame and presenting swap chain.
        let end_res = unsafe { dc.EndDraw(None, None) };
        if let Err(e) = end_res {
            if e.code() == D2DERR_RECREATE_TARGET {
                self.recover_target();
            }
        } else {
            let hr = self.rc.present(&self.rt, false);
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                self.recover_target();
            }
        }
    }

    fn paint_appearance(
        &mut self,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5,
        pane: D2D_RECT_F,
        p: &ThemePalette,
    ) {
        self.gen_view_rect = pane;
        // Reset Viewer-only hit rects
        self.wheel_combo_rect = D2D_RECT_F::default();
        self.loop_cb_rect = D2D_RECT_F::default();
        self.confirm_cb_rect = D2D_RECT_F::default();
        self.remember_cb_rect = D2D_RECT_F::default();

        // SAFETY: Clipping Appearance pane content to scroll viewport.
        unsafe {
            dc.PushAxisAlignedClip(&pane, D2D1_ANTIALIAS_MODE_ALIASED);
        }

        let pri_b = make_brush(dc, p.text_primary);
        let sec_b = make_brush(dc, p.text_secondary);
        let hdr_fmt = self.rc.create_text_format(
            20.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        );
        let title_fmt = self.rc.create_text_format(
            14.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        );
        let help_fmt = self.rc.create_wrapping_text_format(
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_WRAP,
        );

        let cw = (pane.right - pane.left) - 10.0;
        let mut y = pane.top - self.gen_scroll_y;
        let start_y = y;

        if let (Some(hf), Some(pb)) = (&hdr_fmt, &pri_b) {
            draw_text(
                dc,
                "Appearance",
                hf,
                rect_f(pane.left, y, pane.left + cw, y + 30.0),
                pb,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        y += 38.0;

        let mut draw_row_card =
            |title: &str, helper: &str, combo_text: &str, id: i32| -> D2D_RECT_F {
                let text_w = (cw - 28.0 - 16.0 - 156.0).max(120.0);
                let mut hh = 32.0_f32;
                let hl = help_fmt
                    .as_ref()
                    .and_then(|f| self.rc.create_text_layout_str(helper, f, text_w, 100.0));
                if let Some(l) = &hl {
                    let mut tm = DWRITE_TEXT_METRICS::default();
                    // SAFETY: Reading metrics from valid layout.
                    if unsafe { l.GetMetrics(&mut tm) }.is_ok() {
                        hh = tm.height;
                    }
                }
                let card_h = (22.0 + 20.0 + 4.0 + hh).max(68.0);
                let card = rect_f(pane.left, y, pane.left + cw, y + card_h);
                draw_card(dc, card, p, 8.0);

                if let (Some(tf), Some(pb)) = (&title_fmt, &pri_b) {
                    draw_text(
                        dc,
                        title,
                        tf,
                        rect_f(
                            card.left + 14.0,
                            card.top + 11.0,
                            card.left + 14.0 + text_w,
                            card.top + 32.0,
                        ),
                        pb,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
                if let (Some(l), Some(sb)) = (&hl, &sec_b) {
                    let base: ID2D1Brush = sb.clone().into();
                    // SAFETY: Drawing helper text layout.
                    unsafe {
                        ID2D1RenderTarget::DrawTextLayout(
                            dc,
                            point_f(card.left + 14.0, card.top + 33.0),
                            l,
                            &base,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }

                let cy = (card.top + card.bottom) * 0.5;
                let out_combo = rect_f(
                    card.right - 14.0 - 156.0,
                    cy - 15.0,
                    card.right - 14.0,
                    cy + 15.0,
                );
                draw_combobox(
                    dc,
                    self.rc,
                    &mut self.icons,
                    out_combo,
                    combo_text,
                    false,
                    &WidgetState {
                        hovered: self.hover_gen == id,
                        pressed: self.pressed_gen == id,
                        ..Default::default()
                    },
                    p,
                );
                y += card_h + 12.0;
                out_combo
            };

        let tm = self.settings.theme_mode();
        let tm_lbl = match tm.as_str() {
            "dark" => "Dark",
            "light" => "Light",
            _ => "System",
        };
        self.theme_combo_rect = draw_row_card(
            "Color Theme",
            "Live preview. System syncs both Dark/Light mode and Windows Accent Color.",
            tm_lbl,
            0,
        );

        let bd = CanvasBackdrop::from_setting(&self.settings.canvas_backdrop());
        self.backdrop_combo_rect = draw_row_card(
            "Canvas Backdrop",
            "Auto uses true-neutral charcoal/white and shows a checkerboard behind alpha images (B to cycle).",
            bd.label(),
            5,
        );

        // Filmstrip toggle card
        {
            let card_h = 74.0;
            let card = rect_f(pane.left, y, pane.left + cw, y + card_h);
            draw_card(dc, card, p, 8.0);
            if let (Some(tf), Some(pb)) = (&title_fmt, &pri_b) {
                draw_text(
                    dc,
                    "Filmstrip Drawer",
                    tf,
                    rect_f(
                        card.left + 14.0,
                        card.top + 11.0,
                        card.right - 14.0,
                        card.top + 31.0,
                    ),
                    pb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            let cb = rect_f(
                card.left + 14.0,
                card.top + 38.0,
                card.right - 14.0,
                card.top + 62.0,
            );
            draw_checkbox(
                dc,
                self.rc,
                &mut self.icons,
                cb,
                "Show bottom thumbnail filmstrip by default (toggle anytime with G)",
                &WidgetState {
                    hovered: self.hover_gen == 6,
                    checked: self.settings.show_filmstrip(),
                    ..Default::default()
                },
                p,
            );
            self.filmstrip_cb_rect = cb;
            y += card_h + 12.0;
        }

        // Recent Files card with Clear button
        {
            let recents = self.settings.recent_files();
            let card_h = 68.0;
            let card = rect_f(pane.left, y, pane.left + cw, y + card_h);
            draw_card(dc, card, p, 8.0);
            if let (Some(tf), Some(pb)) = (&title_fmt, &pri_b) {
                draw_text(
                    dc,
                    "Recent Files",
                    tf,
                    rect_f(
                        card.left + 14.0,
                        card.top + 12.0,
                        card.right - 130.0,
                        card.top + 32.0,
                    ),
                    pb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            if let (Some(hf), Some(sb)) = (&help_fmt, &sec_b) {
                let msg = if recents.is_empty() {
                    "No recent files saved.".to_string()
                } else {
                    format!(
                        "{} recent image(s) shown on the home screen.",
                        recents.len()
                    )
                };
                draw_text(
                    dc,
                    &msg,
                    hf,
                    rect_f(
                        card.left + 14.0,
                        card.top + 36.0,
                        card.right - 130.0,
                        card.top + 56.0,
                    ),
                    sb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            let cy = (card.top + card.bottom) * 0.5;
            let btn = rect_f(
                card.right - 14.0 - 98.0,
                cy - 15.0,
                card.right - 14.0,
                cy + 15.0,
            );
            self.has_recent_files = !recents.is_empty();
            draw_button(
                dc,
                self.rc,
                btn,
                "Clear History",
                ButtonVariant::Secondary,
                &WidgetState {
                    hovered: self.has_recent_files && self.hover_gen == 7,
                    pressed: self.has_recent_files && self.pressed_gen == 7,
                    disabled: !self.has_recent_files,
                    ..Default::default()
                },
                p,
            );
            self.clear_recent_btn_rect = btn;
            y += card_h + 12.0;
        }

        self.gen_content_h = (y - start_y) + 8.0;
        let vp_h = (pane.bottom - pane.top).max(1.0);
        self.gen_scroll_y = self
            .gen_scroll_y
            .clamp(0.0, (self.gen_content_h - vp_h).max(0.0));
        draw_scrollbar_v(
            dc,
            pane,
            self.gen_content_h,
            vp_h,
            self.gen_scroll_y,
            self.dragging_gen_thumb,
            p,
            Some(&mut self.gen_thumb_rect),
        );
        // SAFETY: Matching `PopAxisAlignedClip`.
        unsafe {
            dc.PopAxisAlignedClip();
        }
    }

    fn paint_viewer(
        &mut self,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5,
        pane: D2D_RECT_F,
        p: &ThemePalette,
    ) {
        self.gen_view_rect = pane;
        // Reset Appearance-only hit rects
        self.theme_combo_rect = D2D_RECT_F::default();
        self.backdrop_combo_rect = D2D_RECT_F::default();
        self.filmstrip_cb_rect = D2D_RECT_F::default();
        self.clear_recent_btn_rect = D2D_RECT_F::default();

        // SAFETY: Clipping Viewer tab content to scroll viewport.
        unsafe {
            dc.PushAxisAlignedClip(&pane, D2D1_ANTIALIAS_MODE_ALIASED);
        }

        let pri_b = make_brush(dc, p.text_primary);
        let sec_b = make_brush(dc, p.text_secondary);
        let hdr_fmt = self.rc.create_text_format(
            20.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        );
        let title_fmt = self.rc.create_text_format(
            14.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        );
        let help_fmt = self.rc.create_wrapping_text_format(
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_WRAP,
        );

        let cw = (pane.right - pane.left) - 10.0;
        let mut y = pane.top - self.gen_scroll_y;
        let start_y = y;

        if let (Some(hf), Some(pb)) = (&hdr_fmt, &pri_b) {
            draw_text(
                dc,
                "Viewer & Controls",
                hf,
                rect_f(pane.left, y, pane.left + cw, y + 30.0),
                pb,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        y += 38.0;

        let wa = self.settings.wheel_action();
        let wa_lbl = if wa == "navigate" {
            "Navigate Images"
        } else {
            "Zoom"
        };
        {
            let card_h = 74.0;
            let card = rect_f(pane.left, y, pane.left + cw, y + card_h);
            draw_card(dc, card, p, 8.0);
            if let (Some(tf), Some(pb)) = (&title_fmt, &pri_b) {
                draw_text(
                    dc,
                    "Mouse Wheel Action",
                    tf,
                    rect_f(
                        card.left + 14.0,
                        card.top + 11.0,
                        card.right - 180.0,
                        card.top + 31.0,
                    ),
                    pb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            if let (Some(hf), Some(sb)) = (&help_fmt, &sec_b) {
                draw_text(
                    dc,
                    "Choose whether scrolling zooms smoothly at the cursor or flips between images.",
                    hf,
                    rect_f(
                        card.left + 14.0,
                        card.top + 33.0,
                        card.right - 180.0,
                        card.bottom - 8.0,
                    ),
                    sb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            let cy = (card.top + card.bottom) * 0.5;
            let combo = rect_f(
                card.right - 14.0 - 156.0,
                cy - 15.0,
                card.right - 14.0,
                cy + 15.0,
            );
            draw_combobox(
                dc,
                self.rc,
                &mut self.icons,
                combo,
                wa_lbl,
                false,
                &WidgetState {
                    hovered: self.hover_gen == 1,
                    pressed: self.pressed_gen == 1,
                    ..Default::default()
                },
                p,
            );
            self.wheel_combo_rect = combo;
            y += card_h + 12.0;
        }

        let mut draw_cb_card =
            |title: &str, helper: &str, cb_label: &str, checked: bool, id: i32| -> D2D_RECT_F {
                let text_w = (cw - 28.0).max(120.0);
                let mut hh = 0.0_f32;
                let hl = if !helper.is_empty() {
                    help_fmt
                        .as_ref()
                        .and_then(|f| self.rc.create_text_layout_str(helper, f, text_w, 100.0))
                } else {
                    None
                };
                if let Some(l) = &hl {
                    let mut tm = DWRITE_TEXT_METRICS::default();
                    // SAFETY: Reading metrics from valid layout.
                    if unsafe { l.GetMetrics(&mut tm) }.is_ok() {
                        hh = tm.height + 6.0;
                    }
                }
                let card_h = 22.0 + 20.0 + 6.0 + hh + 24.0;
                let card = rect_f(pane.left, y, pane.left + cw, y + card_h);
                draw_card(dc, card, p, 8.0);

                let mut ty = card.top + 11.0;
                if let (Some(tf), Some(pb)) = (&title_fmt, &pri_b) {
                    draw_text(
                        dc,
                        title,
                        tf,
                        rect_f(card.left + 14.0, ty, card.right - 14.0, ty + 20.0),
                        pb,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
                ty += 24.0;
                if let (Some(l), Some(sb)) = (&hl, &sec_b) {
                    let base: ID2D1Brush = sb.clone().into();
                    // SAFETY: Drawing helper text layout.
                    unsafe {
                        ID2D1RenderTarget::DrawTextLayout(
                            dc,
                            point_f(card.left + 14.0, ty),
                            l,
                            &base,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                    ty += hh;
                }
                let out_cb = rect_f(card.left + 14.0, ty, card.right - 14.0, ty + 24.0);
                draw_checkbox(
                    dc,
                    self.rc,
                    &mut self.icons,
                    out_cb,
                    cb_label,
                    &WidgetState {
                        hovered: self.hover_gen == id,
                        checked,
                        ..Default::default()
                    },
                    p,
                );
                y += card_h + 12.0;
                out_cb
            };

        self.loop_cb_rect = draw_cb_card(
            "Loop Navigation",
            "",
            "Wrap around to the first image after the last image in a folder",
            self.settings.loop_navigation(),
            2,
        );
        self.confirm_cb_rect = draw_cb_card(
            "Confirm Delete",
            "",
            "Ask for confirmation before moving an image to the Recycle Bin",
            self.settings.confirm_delete(),
            3,
        );
        self.remember_cb_rect = draw_cb_card(
            "Remember Window State",
            "When disabled, the viewer always opens maximized.",
            "Remember window size, position, and maximized state on exit",
            self.settings.remember_window_state(),
            4,
        );

        self.gen_content_h = (y - start_y) + 8.0;
        let vp_h = (pane.bottom - pane.top).max(1.0);
        self.gen_scroll_y = self
            .gen_scroll_y
            .clamp(0.0, (self.gen_content_h - vp_h).max(0.0));
        draw_scrollbar_v(
            dc,
            pane,
            self.gen_content_h,
            vp_h,
            self.gen_scroll_y,
            self.dragging_gen_thumb,
            p,
            Some(&mut self.gen_thumb_rect),
        );

        // SAFETY: Matching `PopAxisAlignedClip`.
        unsafe {
            dc.PopAxisAlignedClip();
        }
    }

    fn paint_shortcuts(
        &mut self,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5,
        pane: D2D_RECT_F,
        p: &ThemePalette,
    ) {
        self.gen_view_rect = pane;
        // SAFETY: Clipping Shortcuts tab content to scroll viewport.
        unsafe {
            dc.PushAxisAlignedClip(&pane, D2D1_ANTIALIAS_MODE_ALIASED);
        }

        let pri_b = make_brush(dc, p.text_primary);
        let acc_b = make_brush(dc, p.accent);
        let hdr_fmt = self.rc.create_text_format(
            20.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        );
        let row_fmt = self.rc.create_ellipsis_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        let key_fmt = self.rc.create_text_format(
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );

        let cw = (pane.right - pane.left) - 10.0;
        let start_y = pane.top - self.gen_scroll_y;
        let mut y = start_y;
        if let (Some(hf), Some(pb)) = (&hdr_fmt, &pri_b) {
            draw_text(
                dc,
                "Keyboard Shortcuts",
                hf,
                rect_f(pane.left, y, pane.left + cw, y + 30.0),
                pb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        y += 38.0;

        let shortcuts: [(&str, &str); 13] = [
            ("Command Palette (Commands & Files)", "Ctrl+K"),
            ("Previous / Next Image", "Left / Right"),
            ("Inline Crop Mode (Hold Space = Original)", "C"),
            ("Inline Straighten & Transform", "T"),
            ("Resize Image (Lanczos3)", "Ctrl+R"),
            ("Rotate Left / Right 90°", "Ctrl+, / Ctrl+."),
            ("Cycle Canvas Backdrop / Checkerboard", "B"),
            ("Toggle Filmstrip Drawer", "G"),
            ("Toggle Image Properties & Histogram", "I"),
            ("Zoom Fit / Actual 100%", "0 / 1"),
            ("Smart Toggle Fit ↔ 100%", "Double-Click"),
            ("Fullscreen", "F11"),
            ("Open / Save As / Copy / Paste", "Ctrl+O / S / C / V"),
        ];

        const ROW_H: f32 = 34.0;
        let card = rect_f(
            pane.left,
            y,
            pane.left + cw,
            y + (shortcuts.len() as f32) * ROW_H + 12.0,
        );
        draw_card(dc, card, p, 8.0);
        let mut ry = card.top + 6.0;
        for (idx, &(desc, keys)) in shortcuts.iter().enumerate() {
            if idx > 0
                && let Some(db) = make_brush(dc, p.border_hairline)
            {
                // SAFETY: Drawing subtle separator between shortcut rows.
                unsafe {
                    dc.FillRectangle(
                        &rect_f(card.left + 12.0, ry, card.right - 12.0, ry + 1.0),
                        &db,
                    );
                }
            }
            if let (Some(rf), Some(pb)) = (&row_fmt, &pri_b) {
                draw_text(
                    dc,
                    desc,
                    rf,
                    rect_f(
                        card.left + 14.0,
                        ry,
                        (card.right - 144.0).max(card.left + 40.0),
                        ry + ROW_H,
                    ),
                    pb,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            let pill = rect_f(card.right - 134.0, ry + 5.0, card.right - 12.0, ry + 29.0);
            fill_rounded(dc, pill, 5.0, p.accent_subtle);
            stroke_rounded(dc, pill, 5.0, p.border_subtle, 1.0);
            if let (Some(kf), Some(ab)) = (&key_fmt, &acc_b) {
                draw_text(dc, keys, kf, pill, ab, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            ry += ROW_H;
        }
        y = card.bottom + 8.0;

        self.gen_content_h = (y - start_y) + 8.0;
        let vp_h = (pane.bottom - pane.top).max(1.0);
        self.gen_scroll_y = self
            .gen_scroll_y
            .clamp(0.0, (self.gen_content_h - vp_h).max(0.0));
        draw_scrollbar_v(
            dc,
            pane,
            self.gen_content_h,
            vp_h,
            self.gen_scroll_y,
            self.dragging_gen_thumb,
            p,
            Some(&mut self.gen_thumb_rect),
        );

        // SAFETY: Matching `PopAxisAlignedClip`.
        unsafe {
            dc.PopAxisAlignedClip();
        }
    }

    fn paint_integration(
        &mut self,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5,
        pane: D2D_RECT_F,
        p: &ThemePalette,
    ) {
        let pri_b = make_brush(dc, p.text_primary);
        let sec_b = make_brush(dc, p.text_secondary);
        let div_b = make_brush(dc, p.border_subtle);
        let hdr_b = make_brush(dc, p.surface_toolbar);
        let hov_b = make_brush(dc, p.surface_hover);

        let help_fmt = self.rc.create_wrapping_text_format(
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_WRAP,
        );
        let help_txt = "Manage per-user Windows file associations and Explorer 'Open with' entries (saved to HKCU without administrator rights). Uncheck items and click Apply to remove.";
        let mut help_h = 34.0_f32;
        if let (Some(hf), Some(sb)) = (&help_fmt, &sec_b)
            && let Some(hl) =
                self.rc
                    .create_text_layout_str(help_txt, hf, pane.right - pane.left, 100.0)
        {
            let mut tm = DWRITE_TEXT_METRICS::default();
            // SAFETY: Reading metrics from valid layout.
            if unsafe { hl.GetMetrics(&mut tm) }.is_ok() {
                help_h = tm.height;
            }
            let base: ID2D1Brush = sb.clone().into();
            // SAFETY: Drawing integration description text.
            unsafe {
                ID2D1RenderTarget::DrawTextLayout(
                    dc,
                    point_f(pane.left, pane.top + 4.0),
                    &hl,
                    &base,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }

        let action_h = 30.0_f32;
        let table_top = pane.top + 4.0 + help_h + 10.0;
        let table_bottom = pane.bottom - action_h - 10.0;
        let table = rect_f(
            pane.left,
            table_top,
            pane.right,
            table_bottom.max(table_top + 100.0),
        );
        draw_card(dc, table, p, 8.0);

        let hdr_h = 36.0_f32;
        let hdr = rect_f(
            table.left + 1.0,
            table.top + 1.0,
            table.right - 1.0,
            table.top + hdr_h,
        );
        fill_rounded(dc, hdr, 7.0, p.surface_toolbar);
        if let (Some(hb), Some(db)) = (&hdr_b, &div_b) {
            // SAFETY: Squaring bottom corners of header strip and drawing header divider.
            unsafe {
                dc.FillRectangle(
                    &rect_f(hdr.left, hdr.bottom - 7.0, hdr.right, hdr.bottom),
                    hb,
                );
                dc.FillRectangle(
                    &rect_f(
                        table.left + 1.0,
                        hdr.bottom,
                        table.right - 1.0,
                        hdr.bottom + 1.0,
                    ),
                    db,
                );
            }
        }

        let tw = (table.right - table.left) - 36.0;
        let col1_w = tw * 0.50;
        let col2_w = tw * 0.25;
        let c1_x = table.left + 14.0;
        let c2_x = c1_x + col1_w;
        let c3_x = c2_x + col2_w;

        let hdr_l = self.rc.create_text_format(
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        let hdr_c = self.rc.create_text_format(
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        if let Some(sb) = &sec_b {
            if let Some(hl) = &hdr_l {
                draw_text(
                    dc,
                    "File Type",
                    hl,
                    rect_f(c1_x, hdr.top, c2_x, hdr.bottom),
                    sb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            if let Some(hc) = &hdr_c {
                draw_text(
                    dc,
                    "Association",
                    hc,
                    rect_f(c2_x, hdr.top, c3_x, hdr.bottom),
                    sb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                draw_text(
                    dc,
                    "Open with",
                    hc,
                    rect_f(c3_x, hdr.top, c3_x + col2_w, hdr.bottom),
                    sb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }

        self.int_body_rect = rect_f(
            table.left + 1.0,
            hdr.bottom + 1.0,
            table.right - 1.0,
            table.bottom - 5.0,
        );
        let row_h = 34.0_f32;
        self.int_content_h = (SUPPORTED_EXTENSIONS.len() as f32) * row_h + 4.0;
        let vp_h = (self.int_body_rect.bottom - self.int_body_rect.top).max(1.0);
        self.int_scroll_y = self
            .int_scroll_y
            .clamp(0.0, (self.int_content_h - vp_h).max(0.0));

        // SAFETY: Clipping rows to table body viewport.
        unsafe {
            dc.PushAxisAlignedClip(&self.int_body_rect, D2D1_ANTIALIAS_MODE_ALIASED);
        }
        let ext_fmt = self.rc.create_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );

        for (idx, ext) in SUPPORTED_EXTENSIONS.iter().enumerate() {
            let i = idx as i32;
            let ry = self.int_body_rect.top + (i as f32) * row_h - self.int_scroll_y;
            if ry + row_h < self.int_body_rect.top || ry > self.int_body_rect.bottom {
                continue;
            }
            let row = rect_f(
                self.int_body_rect.left,
                ry,
                self.int_body_rect.right - 8.0,
                ry + row_h,
            );
            if i == self.hover_row
                && let Some(hb) = &hov_b
            {
                // SAFETY: Highlighting hovered table row.
                unsafe {
                    dc.FillRectangle(&row, hb);
                }
            }
            if let Some(db) = &div_b {
                // SAFETY: Drawing row bottom separator line.
                unsafe {
                    dc.FillRectangle(
                        &rect_f(
                            row.left,
                            row.bottom - 1.0,
                            self.int_body_rect.right,
                            row.bottom,
                        ),
                        db,
                    );
                }
            }

            let upper = ext.to_ascii_uppercase();
            if let (Some(ef), Some(pb)) = (&ext_fmt, &pri_b) {
                draw_text(
                    dc,
                    &upper,
                    ef,
                    rect_f(c1_x, ry, c2_x, ry + row_h),
                    pb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            draw_checkbox(
                dc,
                self.rc,
                &mut self.icons,
                rect_f(c2_x, ry, c3_x, ry + row_h),
                "",
                &WidgetState {
                    hovered: i == self.hover_row && self.hover_int_col == 0,
                    checked: self.assoc_checked.contains(*ext),
                    ..Default::default()
                },
                p,
            );
            draw_checkbox(
                dc,
                self.rc,
                &mut self.icons,
                rect_f(c3_x, ry, c3_x + col2_w, ry + row_h),
                "",
                &WidgetState {
                    hovered: i == self.hover_row && self.hover_int_col == 1,
                    checked: self.ow_checked.contains(*ext),
                    ..Default::default()
                },
                p,
            );
        }

        draw_scrollbar_v(
            dc,
            rect_f(
                self.int_body_rect.right - 8.0,
                self.int_body_rect.top,
                self.int_body_rect.right - 2.0,
                self.int_body_rect.bottom,
            ),
            self.int_content_h,
            vp_h,
            self.int_scroll_y,
            self.dragging_int_thumb,
            p,
            Some(&mut self.int_thumb_rect),
        );

        // SAFETY: Matching `PopAxisAlignedClip`.
        unsafe {
            dc.PopAxisAlignedClip();
        }

        let by = pane.bottom - action_h;
        self.btn_default_apps = rect_f(pane.left, by, pane.left + 112.0, by + action_h);
        self.btn_apply = rect_f(pane.right - 84.0, by, pane.right, by + action_h);
        self.btn_deselect_all = rect_f(
            self.btn_apply.left - 8.0 - 102.0,
            by,
            self.btn_apply.left - 8.0,
            by + action_h,
        );
        self.btn_select_all = rect_f(
            self.btn_deselect_all.left - 8.0 - 90.0,
            by,
            self.btn_deselect_all.left - 8.0,
            by + action_h,
        );

        draw_button(
            dc,
            self.rc,
            self.btn_default_apps,
            "Default Apps",
            ButtonVariant::Secondary,
            &WidgetState {
                hovered: self.hover_int_btn == 0,
                pressed: self.pressed_int_btn == 0,
                ..Default::default()
            },
            p,
        );
        draw_button(
            dc,
            self.rc,
            self.btn_select_all,
            "Select All",
            ButtonVariant::Secondary,
            &WidgetState {
                hovered: self.hover_int_btn == 1,
                pressed: self.pressed_int_btn == 1,
                ..Default::default()
            },
            p,
        );
        draw_button(
            dc,
            self.rc,
            self.btn_deselect_all,
            "Deselect All",
            ButtonVariant::Secondary,
            &WidgetState {
                hovered: self.hover_int_btn == 2,
                pressed: self.pressed_int_btn == 2,
                ..Default::default()
            },
            p,
        );
        draw_button(
            dc,
            self.rc,
            self.btn_apply,
            "Apply",
            ButtonVariant::Primary,
            &WidgetState {
                hovered: self.hover_int_btn == 3,
                pressed: self.pressed_int_btn == 3,
                ..Default::default()
            },
            p,
        );
    }

    fn open_theme_dropdown_cell(cell: &RefCell<SettingsState<'_>>) {
        let (hwnd, rc, theme_mgr, settings, anchor) = {
            let st = cell.borrow();
            let scale = st.rt.dpi / 96.0;
            let mut anchor = POINT {
                x: (st.theme_combo_rect.left * scale).round() as i32,
                y: ((st.theme_combo_rect.bottom + 2.0) * scale).round() as i32,
            };
            // SAFETY: Converting client point on valid HWND to screen coordinates.
            unsafe {
                let _ = ClientToScreen(st.hwnd, &mut anchor);
            }
            (st.hwnd, st.rc, st.theme_mgr, st.settings, anchor)
        };
        let cur = settings.theme_mode();
        let items = [
            PopupMenuItem {
                selected: cur == "system",
                ..PopupMenuItem::text("System")
            },
            PopupMenuItem {
                selected: cur == "dark",
                ..PopupMenuItem::text("Dark")
            },
            PopupMenuItem {
                selected: cur == "light",
                ..PopupMenuItem::text("Light")
            },
        ];
        let sel =
            show_fluent_popup_menu(hwnd, rc, &theme_mgr.palette(), &items, anchor, false, 160);
        match sel {
            0 => {
                settings.set_theme_mode("system");
                theme_mgr.set_mode("system");
            }
            1 => {
                settings.set_theme_mode("dark");
                theme_mgr.set_mode("dark");
            }
            2 => {
                settings.set_theme_mode("light");
                theme_mgr.set_mode("light");
            }
            _ => {}
        }
        cell.borrow().invalidate();
    }

    fn open_wheel_dropdown_cell(cell: &RefCell<SettingsState<'_>>) {
        let (hwnd, rc, theme_mgr, settings, anchor) = {
            let st = cell.borrow();
            let scale = st.rt.dpi / 96.0;
            let mut anchor = POINT {
                x: (st.wheel_combo_rect.left * scale).round() as i32,
                y: ((st.wheel_combo_rect.bottom + 2.0) * scale).round() as i32,
            };
            // SAFETY: Converting client point on valid HWND to screen coordinates.
            unsafe {
                let _ = ClientToScreen(st.hwnd, &mut anchor);
            }
            (st.hwnd, st.rc, st.theme_mgr, st.settings, anchor)
        };
        let cur = settings.wheel_action();
        let items = [
            PopupMenuItem {
                selected: cur == "zoom",
                ..PopupMenuItem::text("Zoom")
            },
            PopupMenuItem {
                selected: cur == "navigate",
                ..PopupMenuItem::text("Navigate Images")
            },
        ];
        let sel =
            show_fluent_popup_menu(hwnd, rc, &theme_mgr.palette(), &items, anchor, false, 160);
        match sel {
            0 => settings.set_wheel_action("zoom"),
            1 => settings.set_wheel_action("navigate"),
            _ => {}
        }
        cell.borrow().invalidate();
    }

    fn open_backdrop_dropdown_cell(cell: &RefCell<SettingsState<'_>>) {
        let (hwnd, rc, theme_mgr, settings, anchor) = {
            let st = cell.borrow();
            let scale = st.rt.dpi / 96.0;
            let mut anchor = POINT {
                x: (st.backdrop_combo_rect.left * scale).round() as i32,
                y: ((st.backdrop_combo_rect.bottom + 2.0) * scale).round() as i32,
            };
            // SAFETY: Converting client point on valid HWND to screen coordinates.
            unsafe {
                let _ = ClientToScreen(st.hwnd, &mut anchor);
            }
            (st.hwnd, st.rc, st.theme_mgr, st.settings, anchor)
        };
        let cur = CanvasBackdrop::from_setting(&settings.canvas_backdrop());
        let all = [
            CanvasBackdrop::Auto,
            CanvasBackdrop::Black,
            CanvasBackdrop::Gray18,
            CanvasBackdrop::White,
            CanvasBackdrop::Checkerboard,
        ];
        let items: Vec<PopupMenuItem> = all
            .iter()
            .map(|&b| PopupMenuItem {
                selected: cur == b,
                ..PopupMenuItem::text(b.label())
            })
            .collect();
        let sel =
            show_fluent_popup_menu(hwnd, rc, &theme_mgr.palette(), &items, anchor, false, 160);
        if sel >= 0 && (sel as usize) < all.len() {
            settings.set_canvas_backdrop(all[sel as usize].as_setting());
        }
        cell.borrow().invalidate();
    }

    fn apply_integration_cell(cell: &RefCell<SettingsState<'_>>) {
        let (hwnd, rc, theme_mgr, file_assoc, assoc_owned, ow_owned) = {
            let st = cell.borrow();
            (
                st.hwnd,
                st.rc,
                st.theme_mgr,
                st.file_assoc,
                st.assoc_checked.iter().cloned().collect::<Vec<_>>(),
                st.ow_checked.iter().cloned().collect::<Vec<_>>(),
            )
        };
        let a_list: Vec<&str> = assoc_owned.iter().map(String::as_str).collect();
        let ow_list: Vec<&str> = ow_owned.iter().map(String::as_str).collect();
        let (saved_a, saved_ow) = file_assoc.apply_associations(&a_list, &ow_list);
        if saved_a.is_empty() && saved_ow.is_empty() {
            show_notice_dialog(
                hwnd,
                rc,
                theme_mgr,
                "Integration Updated",
                "Cleared all Windows file associations and Open with entries.",
                false,
                IconId::Info,
            );
        } else {
            let mut msg = format!(
                "Applied {} {} and {} {}.",
                saved_a.len(),
                if saved_a.len() == 1 {
                    "file association"
                } else {
                    "file associations"
                },
                saved_ow.len(),
                if saved_ow.len() == 1 {
                    "Open with entry"
                } else {
                    "Open with entries"
                }
            );
            let saved_a_refs: Vec<&str> = saved_a.iter().map(String::as_str).collect();
            let overridden = file_assoc.get_extensions_overridden_by_user_choice(&saved_a_refs);
            if !overridden.is_empty() {
                let list: Vec<String> = overridden.iter().map(|s| s.to_ascii_uppercase()).collect();
                msg.push_str(&format!(
                    "\n\nWindows currently assigns {} to another default app. Click 'Default Apps' (or right-click -> Open with -> Always use this app) to set Photos as the Windows default.",
                    list.join(", ")
                ));
            }
            show_notice_dialog(
                hwnd,
                rc,
                theme_mgr,
                "Integration Applied",
                &msg,
                false,
                IconId::Info,
            );
        }
        cell.borrow().invalidate();
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to boxed `RefCell<SettingsState>` during modal execution.
    let ptr =
        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<SettingsState<'static>>;
    if ptr.is_null() {
        // SAFETY: Forwarding messages prior to user-data attachment.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    // SAFETY: Valid UI-thread `RefCell` pointer; borrows are dropped before any nested Win32 call.
    let cell = unsafe { &*ptr };

    if msg == WM_DPICHANGED {
        let new_dpi = ((wp.0 >> 16) & 0xFFFF) as f32;
        // SAFETY: `lp` points to suggested `RECT`.
        let sug = unsafe { *(lp.0 as *const RECT) };
        let mut cr = RECT::default();
        // SAFETY: Resizing window before borrowing state so synchronous `WM_SIZE` never aliases.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                sug.left,
                sug.top,
                sug.right - sug.left,
                sug.bottom - sug.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = GetClientRect(hwnd, &mut cr);
        }
        if let Ok(mut st) = cell.try_borrow_mut() {
            st.icons.clear();
            if !st.rc.resize_window_target(
                &mut st.rt,
                cr.right.max(1) as u32,
                cr.bottom.max(1) as u32,
                new_dpi,
            ) {
                st.recover_target();
            } else {
                st.invalidate();
            }
        }
        return LRESULT(0);
    }

    if msg == WM_LBUTTONUP {
        enum DeferredSettingsAction {
            None,
            ReleaseCaptureAndInvalidate,
            ThemeDropdown,
            BackdropDropdown,
            WheelDropdown,
            OpenDefaultApps(&'static RenderContext, &'static ThemeManager),
            ApplyIntegration,
        }

        let action = {
            let Ok(mut st) = cell.try_borrow_mut() else {
                return LRESULT(0);
            };
            let scale = (if st.rt.dpi > 0.0 { st.rt.dpi } else { 96.0 }) / 96.0;

            if st.dragging_gen_thumb || st.dragging_int_thumb {
                st.dragging_gen_thumb = false;
                st.dragging_int_thumb = false;
                DeferredSettingsAction::ReleaseCaptureAndInvalidate
            } else {
                let p_tab = st.pressed_tab;
                let p_gen = st.pressed_gen;
                let p_btn = st.pressed_int_btn;
                let p_row = st.pressed_int_row;
                let p_col = st.pressed_int_col;
                st.clear_press_state();
                if p_tab == -1 && p_gen == -1 && p_btn == -1 && p_row == -1 {
                    DeferredSettingsAction::None
                } else {
                    let x = get_x_lparam(lp) as f32 / scale;
                    let y = get_y_lparam(lp) as f32 / scale;

                    if p_tab >= 0
                        && (p_tab as usize) < st.tab_rects.len()
                        && rect_contains(st.tab_rects[p_tab as usize], x, y)
                    {
                        st.active_tab = p_tab;
                        st.gen_scroll_y = 0.0;
                        st.hover_gen = -1;
                        st.hover_row = -1;
                        st.hover_int_col = -1;
                        st.hover_int_btn = -1;
                        st.invalidate();
                        DeferredSettingsAction::None
                    } else if (st.active_tab == 0 || st.active_tab == 1) && p_gen >= 0 {
                        let mut act = DeferredSettingsAction::None;
                        if rect_contains(st.gen_view_rect, x, y) {
                            if p_gen == 0 && rect_contains(st.theme_combo_rect, x, y) {
                                st.invalidate();
                                act = DeferredSettingsAction::ThemeDropdown;
                            } else if p_gen == 5 && rect_contains(st.backdrop_combo_rect, x, y) {
                                st.invalidate();
                                act = DeferredSettingsAction::BackdropDropdown;
                            } else if p_gen == 6 && rect_contains(st.filmstrip_cb_rect, x, y) {
                                st.settings
                                    .set_show_filmstrip(!st.settings.show_filmstrip());
                                st.invalidate();
                            } else if p_gen == 7
                                && st.has_recent_files
                                && rect_contains(st.clear_recent_btn_rect, x, y)
                            {
                                st.settings.clear_recent_files();
                                st.has_recent_files = false;
                                st.hover_gen = -1;
                                st.invalidate();
                            } else if p_gen == 1 && rect_contains(st.wheel_combo_rect, x, y) {
                                st.invalidate();
                                act = DeferredSettingsAction::WheelDropdown;
                            } else if p_gen == 2 && rect_contains(st.loop_cb_rect, x, y) {
                                st.settings
                                    .set_loop_navigation(!st.settings.loop_navigation());
                                st.invalidate();
                            } else if p_gen == 3 && rect_contains(st.confirm_cb_rect, x, y) {
                                st.settings
                                    .set_confirm_delete(!st.settings.confirm_delete());
                                st.invalidate();
                            } else if p_gen == 4 && rect_contains(st.remember_cb_rect, x, y) {
                                st.settings.set_remember_window_state(
                                    !st.settings.remember_window_state(),
                                );
                                st.invalidate();
                            } else {
                                st.invalidate();
                            }
                        } else {
                            st.invalidate();
                        }
                        act
                    } else if st.active_tab == 2 {
                        let mut act = DeferredSettingsAction::None;
                        let mut handled = false;
                        if p_row >= 0
                            && rect_contains(st.int_body_rect, x, y)
                            && x < st.int_body_rect.right - 10.0
                        {
                            let idx = ((y - st.int_body_rect.top + st.int_scroll_y) / 34.0) as i32;
                            let col = st.hit_test_integration_checkbox(idx, x, y);
                            if idx == p_row && col == p_col {
                                let ext = SUPPORTED_EXTENSIONS[idx as usize].to_string();
                                if col == 0 {
                                    if !st.assoc_checked.remove(&ext) {
                                        st.assoc_checked.insert(ext);
                                    }
                                    st.invalidate();
                                    handled = true;
                                } else if col == 1 {
                                    if !st.ow_checked.remove(&ext) {
                                        st.ow_checked.insert(ext);
                                    }
                                    st.invalidate();
                                    handled = true;
                                }
                            }
                        }
                        if !handled {
                            if p_btn == 0 && rect_contains(st.btn_default_apps, x, y) {
                                st.invalidate();
                                act = DeferredSettingsAction::OpenDefaultApps(st.rc, st.theme_mgr);
                            } else if p_btn == 1 && rect_contains(st.btn_select_all, x, y) {
                                for e in SUPPORTED_EXTENSIONS {
                                    st.assoc_checked.insert((*e).to_string());
                                    st.ow_checked.insert((*e).to_string());
                                }
                                st.invalidate();
                            } else if p_btn == 2 && rect_contains(st.btn_deselect_all, x, y) {
                                st.assoc_checked.clear();
                                st.ow_checked.clear();
                                st.invalidate();
                            } else if p_btn == 3 && rect_contains(st.btn_apply, x, y) {
                                st.invalidate();
                                act = DeferredSettingsAction::ApplyIntegration;
                            } else {
                                st.invalidate();
                            }
                        }
                        act
                    } else {
                        DeferredSettingsAction::None
                    }
                }
            }
        };

        match action {
            DeferredSettingsAction::None => {}
            DeferredSettingsAction::ReleaseCaptureAndInvalidate => {
                // SAFETY: Releasing mouse capture outside any `RefCell` borrow so synchronous `WM_CAPTURECHANGED` is safe.
                unsafe {
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                cell.borrow().invalidate();
            }
            DeferredSettingsAction::ThemeDropdown => {
                SettingsState::open_theme_dropdown_cell(cell);
            }
            DeferredSettingsAction::BackdropDropdown => {
                SettingsState::open_backdrop_dropdown_cell(cell);
            }
            DeferredSettingsAction::WheelDropdown => {
                SettingsState::open_wheel_dropdown_cell(cell);
            }
            DeferredSettingsAction::OpenDefaultApps(rc, theme_mgr) => {
                if !FileAssociationManager::open_windows_default_apps() {
                    show_notice_dialog(
                        hwnd,
                        rc,
                        theme_mgr,
                        "Default Apps",
                        "Could not open Windows Default Apps settings.",
                        true,
                        IconId::Info,
                    );
                }
            }
            DeferredSettingsAction::ApplyIntegration => {
                SettingsState::apply_integration_cell(cell);
            }
        }
        return LRESULT(0);
    }

    let mut need_capture = false;
    let handled: Option<LRESULT> = {
        let Ok(mut st) = cell.try_borrow_mut() else {
            // SAFETY: Fallback to default window procedure if reentered during a borrow.
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        };
        let scale = (if st.rt.dpi > 0.0 { st.rt.dpi } else { 96.0 }) / 96.0;

        match msg {
            WM_SETCURSOR => {
                if (lp.0 & 0xFFFF) as u32 == HTCLIENT {
                    // SAFETY: Setting Win32 cursor handle.
                    unsafe {
                        if let Ok(c) = LoadCursorW(None, st.cursor) {
                            SetCursor(Some(c));
                        }
                    }
                    Some(LRESULT(1))
                } else {
                    None
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS => {
                let had_press = st.pressed_tab != -1
                    || st.pressed_gen != -1
                    || st.pressed_int_btn != -1
                    || st.pressed_int_row != -1;
                if st.dragging_int_thumb || st.dragging_gen_thumb || had_press {
                    st.dragging_int_thumb = false;
                    st.dragging_gen_thumb = false;
                    st.clear_press_state();
                    st.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                // SAFETY: Standard BeginPaint / EndPaint pair.
                unsafe {
                    let _ = BeginPaint(hwnd, &mut ps);
                }
                st.paint();
                // SAFETY: Matching EndPaint.
                unsafe {
                    let _ = EndPaint(hwnd, &ps);
                }
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_GETMINMAXINFO => {
                let mscale = dpi_for_hwnd(hwnd) / 96.0;
                // SAFETY: `lp` points to `MINMAXINFO`.
                let mmi = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
                mmi.ptMinTrackSize.x = (520.0 * mscale).round() as i32;
                mmi.ptMinTrackSize.y = (540.0 * mscale).round() as i32;
                Some(LRESULT(0))
            }
            WM_SIZE => {
                let w = (lp.0 & 0xFFFF) as u32;
                let h = ((lp.0 >> 16) & 0xFFFF) as u32;
                if w > 0 && h > 0 {
                    if !st
                        .rc
                        .resize_window_target(&mut st.rt, w, h, dpi_for_hwnd(hwnd))
                    {
                        st.recover_target();
                    } else {
                        st.invalidate();
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if !st.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: Registering `WM_MOUSELEAVE` tracking.
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    st.tracking_leave = true;
                }
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;

                if st.dragging_gen_thumb {
                    let track_h = ((st.gen_view_rect.bottom - st.gen_view_rect.top) - 4.0).max(1.0);
                    let thumb_h = (st.gen_thumb_rect.bottom - st.gen_thumb_rect.top).max(1.0);
                    let vp_h = (st.gen_view_rect.bottom - st.gen_view_rect.top).max(1.0);
                    let max_s = (st.gen_content_h - vp_h).max(0.0);
                    let frac = ((y - st.gen_view_rect.top - 2.0 - st.gen_thumb_offset)
                        / (track_h - thumb_h).max(1.0))
                    .clamp(0.0, 1.0);
                    st.gen_scroll_y = frac * max_s;
                    st.invalidate();
                    return LRESULT(0);
                }

                if st.dragging_int_thumb {
                    let track_h = ((st.int_body_rect.bottom - st.int_body_rect.top) - 4.0).max(1.0);
                    let thumb_h = (st.int_thumb_rect.bottom - st.int_thumb_rect.top).max(1.0);
                    let vp_h = (st.int_body_rect.bottom - st.int_body_rect.top).max(1.0);
                    let max_s = (st.int_content_h - vp_h).max(0.0);
                    let frac = ((y - st.int_body_rect.top - 2.0 - st.int_thumb_offset)
                        / (track_h - thumb_h).max(1.0))
                    .clamp(0.0, 1.0);
                    st.int_scroll_y = frac * max_s;
                    st.invalidate();
                    return LRESULT(0);
                }

                let mut dirty = false;
                let mut nt = -1;
                for (i, r) in st.tab_rects.iter().enumerate() {
                    if rect_contains(*r, x, y) {
                        nt = i as i32;
                        break;
                    }
                }
                if nt != st.hover_tab {
                    st.hover_tab = nt;
                    dirty = true;
                }

                let mut pointer = nt >= 0;
                if st.active_tab == 0 || st.active_tab == 1 {
                    let mut ng = -1;
                    if rect_contains(st.gen_view_rect, x, y) {
                        if st.active_tab == 0 {
                            if rect_contains(st.theme_combo_rect, x, y) {
                                ng = 0;
                            } else if rect_contains(st.backdrop_combo_rect, x, y) {
                                ng = 5;
                            } else if rect_contains(st.filmstrip_cb_rect, x, y) {
                                ng = 6;
                            } else if st.has_recent_files
                                && rect_contains(st.clear_recent_btn_rect, x, y)
                            {
                                ng = 7;
                            }
                        } else if rect_contains(st.wheel_combo_rect, x, y) {
                            ng = 1;
                        } else if rect_contains(st.loop_cb_rect, x, y) {
                            ng = 2;
                        } else if rect_contains(st.confirm_cb_rect, x, y) {
                            ng = 3;
                        } else if rect_contains(st.remember_cb_rect, x, y) {
                            ng = 4;
                        }
                    }
                    if ng != st.hover_gen {
                        st.hover_gen = ng;
                        dirty = true;
                    }
                    if ng >= 0 {
                        pointer = true;
                    }
                } else if st.active_tab == 2 {
                    let mut nr = -1;
                    let mut nc = -1;
                    if rect_contains(st.int_body_rect, x, y) && x < st.int_body_rect.right - 10.0 {
                        let idx = ((y - st.int_body_rect.top + st.int_scroll_y) / 34.0) as i32;
                        if idx >= 0 && idx < SUPPORTED_EXTENSIONS.len() as i32 {
                            nr = idx;
                            nc = st.hit_test_integration_checkbox(idx, x, y);
                        }
                    }
                    if nr != st.hover_row || nc != st.hover_int_col {
                        st.hover_row = nr;
                        st.hover_int_col = nc;
                        dirty = true;
                    }
                    let mut nb = -1;
                    if rect_contains(st.btn_default_apps, x, y) {
                        nb = 0;
                    } else if rect_contains(st.btn_select_all, x, y) {
                        nb = 1;
                    } else if rect_contains(st.btn_deselect_all, x, y) {
                        nb = 2;
                    } else if rect_contains(st.btn_apply, x, y) {
                        nb = 3;
                    }
                    if nb != st.hover_int_btn {
                        st.hover_int_btn = nb;
                        dirty = true;
                    }
                    if nc >= 0 || nb >= 0 {
                        pointer = true;
                    }
                }

                if dirty {
                    st.invalidate();
                }
                st.cursor = if pointer { IDC_HAND } else { IDC_ARROW };
                // SAFETY: Updating hover cursor.
                unsafe {
                    if let Ok(c) = LoadCursorW(None, st.cursor) {
                        SetCursor(Some(c));
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                st.tracking_leave = false;
                if st.hover_tab != -1
                    || st.hover_gen != -1
                    || st.hover_row != -1
                    || st.hover_int_col != -1
                    || st.hover_int_btn != -1
                {
                    st.hover_tab = -1;
                    st.hover_gen = -1;
                    st.hover_row = -1;
                    st.hover_int_col = -1;
                    st.hover_int_btn = -1;
                    st.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;
                st.clear_press_state();

                if (st.active_tab == 0 || st.active_tab == 1)
                    && rect_contains(st.gen_thumb_rect, x, y)
                {
                    st.dragging_gen_thumb = true;
                    st.gen_thumb_offset = y - st.gen_thumb_rect.top;
                    need_capture = true;
                    Some(LRESULT(0))
                } else if st.active_tab == 2 && rect_contains(st.int_thumb_rect, x, y) {
                    st.dragging_int_thumb = true;
                    st.int_thumb_offset = y - st.int_thumb_rect.top;
                    need_capture = true;
                    Some(LRESULT(0))
                } else {
                    let mut hit_tab = false;
                    for (i, r) in st.tab_rects.iter().enumerate() {
                        if rect_contains(*r, x, y) {
                            st.pressed_tab = i as i32;
                            hit_tab = true;
                            break;
                        }
                    }
                    if !hit_tab {
                        if st.active_tab == 0 || st.active_tab == 1 {
                            if rect_contains(st.gen_view_rect, x, y) {
                                if st.active_tab == 0 {
                                    if rect_contains(st.theme_combo_rect, x, y) {
                                        st.pressed_gen = 0;
                                    } else if rect_contains(st.backdrop_combo_rect, x, y) {
                                        st.pressed_gen = 5;
                                    } else if rect_contains(st.filmstrip_cb_rect, x, y) {
                                        st.pressed_gen = 6;
                                    } else if st.has_recent_files
                                        && rect_contains(st.clear_recent_btn_rect, x, y)
                                    {
                                        st.pressed_gen = 7;
                                    }
                                } else if rect_contains(st.wheel_combo_rect, x, y) {
                                    st.pressed_gen = 1;
                                } else if rect_contains(st.loop_cb_rect, x, y) {
                                    st.pressed_gen = 2;
                                } else if rect_contains(st.confirm_cb_rect, x, y) {
                                    st.pressed_gen = 3;
                                } else if rect_contains(st.remember_cb_rect, x, y) {
                                    st.pressed_gen = 4;
                                }
                                if st.pressed_gen != -1 {
                                    st.invalidate();
                                }
                            }
                        } else if st.active_tab == 2
                            && rect_contains(st.int_body_rect, x, y)
                            && x < st.int_body_rect.right - 10.0
                        {
                            let idx = ((y - st.int_body_rect.top + st.int_scroll_y) / 34.0) as i32;
                            let col = st.hit_test_integration_checkbox(idx, x, y);
                            if col >= 0 {
                                st.pressed_int_row = idx;
                                st.pressed_int_col = col;
                            }
                        } else if st.active_tab == 2 {
                            if rect_contains(st.btn_default_apps, x, y) {
                                st.pressed_int_btn = 0;
                            } else if rect_contains(st.btn_select_all, x, y) {
                                st.pressed_int_btn = 1;
                            } else if rect_contains(st.btn_deselect_all, x, y) {
                                st.pressed_int_btn = 2;
                            } else if rect_contains(st.btn_apply, x, y) {
                                st.pressed_int_btn = 3;
                            }
                            if st.pressed_int_btn != -1 {
                                st.invalidate();
                            }
                        }
                    }
                    Some(LRESULT(0))
                }
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
                if st.active_tab == 0 || st.active_tab == 1 || st.active_tab == 3 {
                    let vp_h = (st.gen_view_rect.bottom - st.gen_view_rect.top).max(1.0);
                    st.gen_scroll_y = (st.gen_scroll_y - (delta as f32 / 120.0) * 36.0)
                        .clamp(0.0, (st.gen_content_h - vp_h).max(0.0));
                } else if st.active_tab == 2 {
                    let vp_h = (st.int_body_rect.bottom - st.int_body_rect.top).max(1.0);
                    st.int_scroll_y = (st.int_scroll_y - (delta as f32 / 120.0) * 36.0)
                        .clamp(0.0, (st.int_content_h - vp_h).max(0.0));
                }
                st.invalidate();
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                if wp.0 as u16 == VK_ESCAPE.0 {
                    st.done = true;
                    wake_modal_loop(hwnd);
                    Some(LRESULT(0))
                } else {
                    None
                }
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

    if need_capture {
        // SAFETY: Capturing mouse outside `RefCell` borrow so synchronous `WM_CAPTURECHANGED` never aliases.
        unsafe {
            let _ = SetCapture(hwnd);
        }
    }

    if let Some(res) = handled {
        return res;
    }

    // SAFETY: Forwarding unhandled messages to `DefWindowProcW` with no active `RefCell` borrow.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Four-tab sidebar Settings dialog: Appearance, Viewer, Integration (15-format table), and Shortcuts.
pub fn show_settings_dialog(
    owner: HWND,
    rc: &RenderContext,
    theme_mgr: &ThemeManager,
    settings: &SettingsManager,
    file_assoc: &FileAssociationManager,
) {
    static REG: std::sync::Once = std::sync::Once::new();
    let class_wide = to_wide_null(SETTINGS_DIALOG_CLASS);
    REG.call_once(|| {
        // SAFETY: Registering Settings dialog window class once per process.
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(settings_wnd_proc),
                hInstance: hinst,
                hIcon: load_app_icon(hinst),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(class_wide.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        }
    });

    let (reg_a, reg_ow) = file_assoc.get_integration_state();
    let mut st = Box::new(SettingsState {
        rc,
        theme_mgr,
        settings,
        file_assoc,
        rt: WindowRenderTarget::new(),
        icons: IconRenderer::new(),
        hwnd: HWND::default(),
        active_tab: 0,
        hover_tab: -1,
        pressed_tab: -1,
        tab_rects: Vec::new(),
        gen_scroll_y: 0.0,
        gen_content_h: 0.0,
        gen_view_rect: D2D_RECT_F::default(),
        gen_thumb_rect: D2D_RECT_F::default(),
        theme_combo_rect: D2D_RECT_F::default(),
        backdrop_combo_rect: D2D_RECT_F::default(),
        filmstrip_cb_rect: D2D_RECT_F::default(),
        clear_recent_btn_rect: D2D_RECT_F::default(),
        has_recent_files: !settings.recent_files().is_empty(),
        wheel_combo_rect: D2D_RECT_F::default(),
        loop_cb_rect: D2D_RECT_F::default(),
        confirm_cb_rect: D2D_RECT_F::default(),
        remember_cb_rect: D2D_RECT_F::default(),
        hover_gen: -1,
        pressed_gen: -1,
        dragging_gen_thumb: false,
        gen_thumb_offset: 0.0,
        assoc_checked: reg_a,
        ow_checked: reg_ow,
        int_scroll_y: 0.0,
        int_content_h: 0.0,
        int_body_rect: D2D_RECT_F::default(),
        int_thumb_rect: D2D_RECT_F::default(),
        hover_row: -1,
        hover_int_col: -1,
        hover_int_btn: -1,
        pressed_int_btn: -1,
        pressed_int_row: -1,
        pressed_int_col: -1,
        btn_default_apps: D2D_RECT_F::default(),
        btn_select_all: D2D_RECT_F::default(),
        btn_deselect_all: D2D_RECT_F::default(),
        btn_apply: D2D_RECT_F::default(),
        dragging_int_thumb: false,
        int_thumb_offset: 0.0,
        tracking_leave: false,
        cursor: IDC_ARROW,
        done: false,
    });

    let dpi = dpi_for_hwnd(owner);
    let scale = dpi / 96.0;
    let mut wr = RECT {
        left: 0,
        top: 0,
        right: (690.0 * scale).round() as i32,
        bottom: (570.0 * scale).round() as i32,
    };
    let style = WS_OVERLAPPEDWINDOW & !(WS_MINIMIZEBOX | WS_MAXIMIZEBOX);
    // SAFETY: Computing outer window rect for the desired DIP client dimensions.
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut wr, style, false, WINDOW_EX_STYLE(0), dpi as u32);
    }

    let title_wide = to_wide_null("Settings");
    // SAFETY: Creating modal Settings dialog HWND.
    let hwnd = unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_wide.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            wr.right - wr.left,
            wr.bottom - wr.top,
            if owner.0.is_null() { None } else { Some(owner) },
            None,
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    if hwnd.0.is_null() {
        return;
    }
    st.hwnd = hwnd;

    let st_cell = Box::new(RefCell::new(*st));
    let st_ptr: *mut RefCell<SettingsState<'_>> = Box::into_raw(st_cell);
    let listener_key = st_ptr as usize;
    // SAFETY: Attaching owned raw `RefCell` pointer; reclaimed via `Box::from_raw` after `DestroyWindow`.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, st_ptr as isize);
    }
    theme_mgr.apply_window_titlebar(hwnd);
    theme_mgr.add_listener(
        listener_key,
        Rc::new(move |_| {
            // SAFETY: Invalidating live Settings HWND on theme change.
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
        }),
    );
    center_over_owner(hwnd, owner, wr.right - wr.left, wr.bottom - wr.top);

    let mut cr = RECT::default();
    // SAFETY: Initializing window target, painting initial frame, and showing modal Settings dialog.
    unsafe {
        let _ = GetClientRect(hwnd, &mut cr);
        {
            let mut s = (*st_ptr).borrow_mut();
            rc.create_window_target(
                hwnd,
                cr.right.max(1) as u32,
                cr.bottom.max(1) as u32,
                dpi,
                &mut s.rt,
            );
        }
        (*st_ptr).borrow_mut().paint();
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
    let mut owner_guard = OwnerModalGuard::disable(owner);

    let mut msg = MSG::default();
    let mut gm = 1i32;
    loop {
        // SAFETY: Reading `done` via `RefCell` borrow and checking live HWND without aliasing.
        if unsafe { (*st_ptr).borrow().done || !IsWindow(Some(hwnd)).as_bool() } {
            break;
        }
        // SAFETY: Standard modal message loop.
        gm = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
        if gm <= 0 {
            break;
        }
        // SAFETY: Dispatching modal dialog message.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if gm == 0 {
        // SAFETY: Re-posting WM_QUIT.
        unsafe {
            PostQuitMessage(msg.wParam.0 as i32);
        }
    }

    theme_mgr.remove_listener(listener_key);
    theme_mgr.untrack_window(hwnd);
    owner_guard.restore_before_destroy(hwnd);
    // SAFETY: Destroying dialog window after owner re-enable/activation and reclaiming boxed state.
    let mut st = unsafe {
        if IsWindow(Some(hwnd)).as_bool() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        Box::from_raw(st_ptr).into_inner()
    };
    st.icons.clear();
    st.rt.reset();
}
