use std::cell::RefCell;
use std::rc::Rc;

use pixglide_win32::{copy_text_to_clipboard, read_text_from_clipboard, to_wide_null};
use windows::Win32::Foundation::{
    D2DERR_RECREATE_TARGET, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_NONE, ID2D1Brush, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_HIT_TEST_METRICS, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetCapture, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus,
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END,
    VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW, HTCLIENT, IDC_ARROW, IDC_HAND,
    IDC_IBEAM, IsWindow, KillTimer, LoadCursorW, MSG, PostQuitMessage, RegisterClassExW, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, WA_INACTIVE, WINDOW_EX_STYLE, WM_ACTIVATE, WM_CANCELMODE, WM_CAPTURECHANGED,
    WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW,
    WS_CAPTION, WS_OVERLAPPED, WS_SYSMENU,
};
use windows::core::{BOOL, PCWSTR};

use crate::dialogs::{
    EditSaveMode, OwnerModalGuard, ResizeDialogResult, center_over_owner, load_app_icon,
    show_disabled_apply_tooltip, wake_modal_loop,
};
use crate::icons::IconRenderer;
use crate::popup::{FluentToolTip, dpi_for_hwnd, get_x_lparam, get_y_lparam};
use crate::render_context::{RenderContext, WindowRenderTarget};
use crate::theme::ThemeManager;
use crate::widgets::{
    ButtonVariant, WidgetState, draw_button, draw_card, draw_checkbox, draw_text, fill_rounded,
    make_brush, point_f, rect_contains, rect_f, stroke_rounded,
};

pub const RESIZE_DIALOG_CLASS: &str = "PixGlideResizeDialog";
const TIMER_RESIZE_CARET: usize = 1;
const RESIZE_PRESETS: [i32; 6] = [25, 50, 75, 100, 150, 200];

#[derive(Default, Clone)]
struct NumericField {
    text: String,
    anchor: u32,
    caret: u32,
}

impl NumericField {
    fn set_text(&mut self, s: String, select_all: bool) {
        self.text = s;
        let n = self.text.len() as u32;
        self.anchor = if select_all { 0 } else { n };
        self.caret = n;
    }

    fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len() as u32;
    }

    fn has_selection(&self) -> bool {
        self.anchor != self.caret
    }

    fn sel_lo(&self) -> u32 {
        self.anchor.min(self.caret)
    }

    fn sel_hi(&self) -> u32 {
        self.anchor.max(self.caret)
    }

    fn selected_text(&self) -> String {
        let len = self.text.len();
        let lo = (self.sel_lo() as usize).min(len);
        let hi = (self.sel_hi() as usize).min(len);
        self.text[lo..hi].to_string()
    }

    fn replace_selection(&mut self, ins: &str, max_len: usize) -> bool {
        let len = self.text.len();
        let lo = (self.sel_lo() as usize).min(len);
        let hi = (self.sel_hi() as usize).min(len);
        let base_len = len - (hi - lo);
        if base_len >= max_len && !ins.is_empty() {
            return false;
        }
        let take = ins.len().min(max_len - base_len);
        let mut next = String::with_capacity(base_len + take);
        next.push_str(&self.text[..lo]);
        next.push_str(&ins[..take]);
        next.push_str(&self.text[hi..]);
        let changed = next != self.text;
        self.text = next;
        let pos = (lo + take) as u32;
        self.anchor = pos;
        self.caret = pos;
        changed
    }
}

struct ResizeState<'a> {
    rc: Rc<RenderContext>,
    theme_mgr: &'a ThemeManager,
    rt: WindowRenderTarget,
    icons: IconRenderer,
    tooltip: FluentToolTip,
    hwnd: HWND,

    // 0 = Width, 1 = Height, 2 = Scale (%)
    fields: [NumericField; 3],
    focused_field: i32,
    dragging_field: i32,
    caret_visible: bool,

    orig_w: i32,
    orig_h: i32,
    aspect: f64,
    cur_w: i32,
    cur_h: i32,
    cur_pct: i32,
    lock_aspect: bool,
    allow_overwrite: bool,
    disabled_reason: String,

    chip_rects: [D2D_RECT_F; 6],
    field_rects: [D2D_RECT_F; 3],
    lock_cb: D2D_RECT_F,
    btn_cancel: D2D_RECT_F,
    btn_save_as: D2D_RECT_F,
    btn_apply: D2D_RECT_F,

    hover_field: i32,
    hover_chip: i32,
    hover_lock: bool,
    hover_btn: i32,
    pressed_chip: i32,
    pressed_lock: bool,
    pressed_btn: i32,
    hover_disabled_apply: bool,
    tracking_leave: bool,
    cursor: PCWSTR,
    mode: EditSaveMode,
    done: bool,
}

impl ResizeState<'_> {
    fn invalidate(&self) {
        if !self.hwnd.0.is_null() {
            // SAFETY: Invalidating owned dialog client rect.
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn reset_caret_blink(&mut self) {
        self.caret_visible = true;
        if !self.hwnd.0.is_null() {
            // SAFETY: Resetting caret blink timer on owned dialog HWND.
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_RESIZE_CARET, 530, None);
            }
        }
    }

    fn compute_layout_rects(&mut self) {
        if !self.rt.valid() {
            return;
        }
        let w = self.rt.pixel_width as f32 * 96.0 / self.rt.dpi;
        let h = self.rt.pixel_height as f32 * 96.0 / self.rt.dpi;
        let card = rect_f(18.0, 44.0, w - 18.0, h - 56.0);
        let lx = card.left + 14.0;
        let ix = lx + 92.0;
        let ir = card.right - 14.0;
        let mut y = card.top + 12.0;

        self.field_rects[0] = rect_f(ix, y, ir, y + 30.0);
        y += 38.0;
        self.field_rects[1] = rect_f(ix, y, ir, y + 30.0);
        y += 38.0;
        self.lock_cb = rect_f(lx, y, ir, y + 24.0);
        y += 32.0;
        self.field_rects[2] = rect_f(ix, y, ir, y + 30.0);
        y += 38.0;

        let chip_gap = 6.0;
        let chip_w = ((ir - lx) - chip_gap * 5.0) / 6.0;
        for (i, slot) in self.chip_rects.iter_mut().enumerate() {
            let cx = lx + (i as f32) * (chip_w + chip_gap);
            *slot = rect_f(cx, y + 4.0, cx + chip_w, y + 30.0);
        }

        let by = h - 14.0 - 30.0;
        self.btn_apply = rect_f(w - 18.0 - 104.0, by, w - 18.0, by + 30.0);
        self.btn_save_as = rect_f(
            self.btn_apply.left - 8.0 - 88.0,
            by,
            self.btn_apply.left - 8.0,
            by + 30.0,
        );
        self.btn_cancel = rect_f(
            self.btn_save_as.left - 8.0 - 74.0,
            by,
            self.btn_save_as.left - 8.0,
            by + 30.0,
        );
    }

    fn parse_field_int(&self, idx: usize, min_v: i32, max_v: i32, fallback: i32) -> i32 {
        let s = &self.fields[idx].text;
        if s.is_empty() {
            return fallback;
        }
        s.parse::<i32>()
            .map(|v| v.clamp(min_v, max_v))
            .unwrap_or(fallback)
    }

    fn sync_all_fields_clamped(&mut self, preserve_focus_selection: bool) {
        let vals = [self.cur_w, self.cur_h, self.cur_pct];
        for (idx, val) in vals.into_iter().enumerate() {
            let s = val.to_string();
            if self.fields[idx].text != s {
                self.fields[idx].set_text(
                    s,
                    preserve_focus_selection && (idx as i32) == self.focused_field,
                );
            }
        }
    }

    fn focus_field(&mut self, idx: i32, select_all: bool) {
        if idx == self.focused_field {
            if select_all && (0..3).contains(&idx) {
                self.fields[idx as usize].select_all();
            }
            self.reset_caret_blink();
            self.invalidate();
            return;
        }
        if (0..3).contains(&self.focused_field) {
            self.sync_all_fields_clamped(false);
        }
        self.focused_field = idx;
        if (0..3).contains(&self.focused_field) {
            if select_all {
                self.fields[self.focused_field as usize].select_all();
            }
            self.reset_caret_blink();
        }
        self.invalidate();
    }

    fn on_width_edited(&mut self) {
        if self.fields[0].text.is_empty() {
            self.invalidate();
            return;
        }
        self.cur_w = self.parse_field_int(0, 1, 16384, self.cur_w);
        if self.lock_aspect {
            self.cur_h = ((self.cur_w as f64 / self.aspect).round() as i32).clamp(1, 16384);
            self.fields[1].set_text(self.cur_h.to_string(), false);
        }
        self.cur_pct =
            (((self.cur_w as f64 / self.orig_w as f64) * 100.0).round() as i32).clamp(1, 1000);
        self.fields[2].set_text(self.cur_pct.to_string(), false);
        self.invalidate();
    }

    fn on_height_edited(&mut self) {
        if self.fields[1].text.is_empty() {
            self.invalidate();
            return;
        }
        self.cur_h = self.parse_field_int(1, 1, 16384, self.cur_h);
        if self.lock_aspect {
            self.cur_w = ((self.cur_h as f64 * self.aspect).round() as i32).clamp(1, 16384);
            self.fields[0].set_text(self.cur_w.to_string(), false);
        }
        self.cur_pct =
            (((self.cur_h as f64 / self.orig_h as f64) * 100.0).round() as i32).clamp(1, 1000);
        self.fields[2].set_text(self.cur_pct.to_string(), false);
        self.invalidate();
    }

    fn on_pct_edited(&mut self, forced_pct: Option<i32>) {
        if forced_pct.is_none() && self.fields[2].text.is_empty() {
            self.invalidate();
            return;
        }
        self.cur_pct = match forced_pct {
            Some(p) => p.clamp(1, 1000),
            None => self.parse_field_int(2, 1, 1000, self.cur_pct),
        };
        if forced_pct.is_some() {
            self.fields[2].set_text(self.cur_pct.to_string(), self.focused_field == 2);
        }
        let factor = self.cur_pct as f64 / 100.0;
        self.cur_w = ((self.orig_w as f64 * factor).round() as i32).clamp(1, 16384);
        self.cur_h = ((self.orig_h as f64 * factor).round() as i32).clamp(1, 16384);
        self.fields[0].set_text(self.cur_w.to_string(), false);
        self.fields[1].set_text(self.cur_h.to_string(), false);
        self.invalidate();
    }

    fn notify_active_field_changed(&mut self) {
        match self.focused_field {
            0 => self.on_width_edited(),
            1 => self.on_height_edited(),
            2 => self.on_pct_edited(None),
            _ => {}
        }
    }

    fn hit_test_field_caret(&self, idx: usize, x: f32) -> u32 {
        let f = &self.fields[idx];
        let bx = self.field_rects[idx];
        let Some(fmt) = self.rc.create_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) else {
            return f.text.len() as u32;
        };
        let text_left = bx.left + 10.0;
        let text_w = ((bx.right - bx.left) - 20.0).max(10.0);
        let Some(layout) =
            self.rc
                .create_text_layout_str(&f.text, &fmt, text_w, bx.bottom - bx.top)
        else {
            return f.text.len() as u32;
        };
        let mut trailing = BOOL(0);
        let mut inside = BOOL(0);
        let mut htm = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: Hit-testing valid DirectWrite text layout.
        let _ = unsafe {
            layout.HitTestPoint(
                x - text_left,
                (bx.bottom - bx.top) * 0.5,
                &mut trailing,
                &mut inside,
                &mut htm,
            )
        };
        (htm.textPosition + if trailing.as_bool() { htm.length } else { 0 })
            .min(f.text.len() as u32)
    }

    fn recover_target(&mut self) {
        // SAFETY: Validating dialog HWND before target recovery.
        if self.hwnd.0.is_null() || !unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            return;
        }
        self.icons.clear();
        self.tooltip.release_gpu_resources();
        let generation = self.rt.device_generation;
        self.rt.reset();
        if self.rc.recover_device_lost(generation) {
            let mut cr = RECT::default();
            // SAFETY: Querying client rect of valid dialog HWND.
            unsafe {
                let _ = GetClientRect(self.hwnd, &mut cr);
            }
            let dpi = dpi_for_hwnd(self.hwnd);
            self.rc.create_window_target(
                self.hwnd,
                cr.right.max(1) as u32,
                cr.bottom.max(1) as u32,
                dpi,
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
        self.compute_layout_rects();
        let pal = self.theme_mgr.palette();
        let p = &pal;
        let w = self.rt.pixel_width as f32 * 96.0 / self.rt.dpi;
        let h = self.rt.pixel_height as f32 * 96.0 / self.rt.dpi;

        let Some(dc) = self.rt.dc.clone() else {
            return;
        };

        // SAFETY: Standard BeginDraw / Clear sequence on valid device context.
        unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&p.surface_panel));
        }

        let sec_b = make_brush(&dc, p.text_secondary);
        let pri_b = make_brush(&dc, p.text_primary);
        let mut sel_col = p.accent;
        sel_col.a = if p.is_dark { 0.38 } else { 0.24 };

        let lbl_fmt = self.rc.create_text_format(
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        let val_fmt = self.rc.create_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );

        let meta = format!("Original size: {} \u{00D7} {} px", self.orig_w, self.orig_h);
        if let (Some(fmt), Some(b)) = (&lbl_fmt, &sec_b) {
            draw_text(
                &dc,
                &meta,
                fmt,
                rect_f(18.0, 14.0, w - 18.0, 34.0),
                b,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }

        let card = rect_f(18.0, 44.0, w - 18.0, h - 56.0);
        draw_card(&dc, card, p, 8.0);

        let lx = card.left + 14.0;
        let ix = lx + 92.0;
        // SAFETY: Read-only Win32 focus/activation query.
        let wnd_active = unsafe { GetActiveWindow() == self.hwnd || GetFocus() == self.hwnd };

        let draw_input_row = |label: &str, idx: usize| {
            let bx = self.field_rects[idx];
            let f = &self.fields[idx];
            let focused = self.focused_field == idx as i32;
            let hovered = self.hover_field == idx as i32;

            if let (Some(fmt), Some(b)) = (&lbl_fmt, &sec_b) {
                draw_text(
                    &dc,
                    label,
                    fmt,
                    rect_f(lx, bx.top, ix - 8.0, bx.bottom),
                    b,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            let bg = if focused {
                p.input_focus
            } else if hovered {
                p.input_hover
            } else {
                p.input_bg
            };
            let border = if focused {
                p.accent
            } else if hovered {
                p.border_strong
            } else {
                p.border_subtle
            };
            fill_rounded(&dc, bx, 4.0, bg);
            stroke_rounded(&dc, bx, 4.0, border, 1.0);

            let text_left = bx.left + 10.0;
            let text_w = ((bx.right - bx.left) - 20.0).max(10.0);
            let box_h = bx.bottom - bx.top;

            // SAFETY: Clipping input text and caret strictly inside input box.
            unsafe {
                dc.PushAxisAlignedClip(
                    &rect_f(bx.left + 2.0, bx.top + 2.0, bx.right - 2.0, bx.bottom - 2.0),
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }

            if let (Some(vfmt), Some(pb)) = (&val_fmt, &pri_b)
                && let Some(layout) = self.rc.create_text_layout_str(&f.text, vfmt, text_w, box_h)
            {
                if focused && f.has_selection() {
                    let s0 = f.sel_lo();
                    let s1 = f.sel_hi();
                    let mut hit_count = 0u32;
                    // SAFETY: Querying selection hit-test metrics count.
                    let _ = unsafe {
                        layout.HitTestTextRange(
                            s0,
                            s1 - s0,
                            text_left,
                            bx.top,
                            None,
                            &mut hit_count,
                        )
                    };
                    if hit_count > 0 {
                        let mut htm = vec![DWRITE_HIT_TEST_METRICS::default(); hit_count as usize];
                        // SAFETY: Filling selection hit-test rectangles.
                        if unsafe {
                            layout.HitTestTextRange(
                                s0,
                                s1 - s0,
                                text_left,
                                bx.top,
                                Some(&mut htm),
                                &mut hit_count,
                            )
                        }
                        .is_ok()
                        {
                            for m in htm.iter().take(hit_count as usize) {
                                fill_rounded(
                                    &dc,
                                    rect_f(
                                        m.left,
                                        m.top + 1.0,
                                        m.left + m.width,
                                        m.top + m.height - 1.0,
                                    ),
                                    2.0,
                                    sel_col,
                                );
                            }
                        }
                    }
                }
                let base_brush: ID2D1Brush = pb.clone().into();
                // SAFETY: Drawing numeric input text layout.
                unsafe {
                    ID2D1RenderTarget::DrawTextLayout(
                        &dc,
                        point_f(text_left, bx.top),
                        &layout,
                        &base_brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }

                if focused && wnd_active && self.caret_visible {
                    let mut cx = 0.0_f32;
                    let mut cy = 0.0_f32;
                    let mut cm = DWRITE_HIT_TEST_METRICS::default();
                    let pos = f.caret.min(f.text.len() as u32);
                    // SAFETY: Querying caret X offset from valid `IDWriteTextLayout`.
                    if unsafe { layout.HitTestTextPosition(pos, false, &mut cx, &mut cy, &mut cm) }
                        .is_ok()
                    {
                        let caret_x = (text_left + cx).clamp(text_left, bx.right - 6.0);
                        // SAFETY: Drawing vertical caret line.
                        unsafe {
                            dc.DrawLine(
                                point_f(caret_x, bx.top + 6.0),
                                point_f(caret_x, bx.bottom - 6.0),
                                pb,
                                1.5,
                                None,
                            );
                        }
                    }
                }
            }

            // SAFETY: Matching `PopAxisAlignedClip`.
            unsafe {
                dc.PopAxisAlignedClip();
            }
        };

        draw_input_row("Width (px)", 0);
        draw_input_row("Height (px)", 1);

        draw_checkbox(
            &dc,
            &self.rc,
            &mut self.icons,
            self.lock_cb,
            "Lock aspect ratio",
            &WidgetState {
                hovered: self.hover_lock,
                checked: self.lock_aspect,
                ..Default::default()
            },
            p,
        );

        draw_input_row("Scale (%)", 2);

        for (i, &pct) in RESIZE_PRESETS.iter().enumerate() {
            let txt = format!("{pct}%");
            draw_button(
                &dc,
                &self.rc,
                self.chip_rects[i],
                &txt,
                ButtonVariant::PresetChip,
                &WidgetState {
                    hovered: self.hover_chip == i as i32,
                    checked: self.cur_pct == pct,
                    ..Default::default()
                },
                p,
            );
        }

        draw_button(
            &dc,
            &self.rc,
            self.btn_cancel,
            "Cancel",
            ButtonVariant::Secondary,
            &WidgetState {
                hovered: self.hover_btn == 0,
                ..Default::default()
            },
            p,
        );
        draw_button(
            &dc,
            &self.rc,
            self.btn_save_as,
            "Save As...",
            if self.allow_overwrite {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Primary
            },
            &WidgetState {
                hovered: self.hover_btn == 1,
                ..Default::default()
            },
            p,
        );
        draw_button(
            &dc,
            &self.rc,
            self.btn_apply,
            "Apply & Save",
            ButtonVariant::Primary,
            &WidgetState {
                hovered: self.hover_btn == 2,
                disabled: !self.allow_overwrite,
                ..Default::default()
            },
            p,
        );

        // SAFETY: Ending draw batch and presenting swap chain.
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

unsafe extern "system" fn resize_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to boxed `RefCell<ResizeState>` for the lifetime of the modal loop.
    let ptr =
        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<ResizeState<'static>>;
    if ptr.is_null() {
        // SAFETY: Forwarding messages before user-data setup.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    // SAFETY: Valid single-threaded UI `RefCell` pointer; borrows are dropped before reentrant Win32 calls.
    let cell = unsafe { &*ptr };

    if msg == WM_DPICHANGED {
        let new_dpi = ((wp.0 >> 16) & 0xFFFF) as f32;
        // SAFETY: `lp` points to Win32 suggested `RECT` for `WM_DPICHANGED`.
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
            let rc = st.rc.clone();
            if !rc.resize_window_target(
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

    if msg == WM_LBUTTONDOWN {
        // SAFETY: Focusing owned dialog HWND before borrowing state so synchronous `WM_SETFOCUS` never aliases.
        unsafe {
            let _ = SetFocus(Some(hwnd));
        }
        let need_capture = {
            let Ok(mut st) = cell.try_borrow_mut() else {
                return LRESULT(0);
            };
            let scale = (if st.rt.dpi > 0.0 { st.rt.dpi } else { 96.0 }) / 96.0;
            let x = get_x_lparam(lp) as f32 / scale;
            let y = get_y_lparam(lp) as f32 / scale;
            st.pressed_chip = -1;
            st.pressed_lock = false;
            st.pressed_btn = -1;
            let mut captured = false;
            for i in 0..3 {
                if rect_contains(st.field_rects[i], x, y) {
                    st.focus_field(i as i32, false);
                    let pos = st.hit_test_field_caret(i, x);
                    // SAFETY: Querying Shift key state.
                    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                    if !shift {
                        st.fields[i].anchor = pos;
                    }
                    st.fields[i].caret = pos;
                    st.dragging_field = i as i32;
                    st.reset_caret_blink();
                    st.invalidate();
                    captured = true;
                    break;
                }
            }
            if !captured {
                for (i, r) in st.chip_rects.iter().enumerate() {
                    if rect_contains(*r, x, y) {
                        st.pressed_chip = i as i32;
                        st.invalidate();
                        break;
                    }
                }
                if st.pressed_chip == -1 {
                    if rect_contains(st.lock_cb, x, y) {
                        st.pressed_lock = true;
                        st.invalidate();
                    } else if rect_contains(st.btn_cancel, x, y) {
                        st.pressed_btn = 0;
                        st.invalidate();
                    } else if rect_contains(st.btn_save_as, x, y) {
                        st.pressed_btn = 1;
                        st.invalidate();
                    } else if st.allow_overwrite && rect_contains(st.btn_apply, x, y) {
                        st.pressed_btn = 2;
                        st.invalidate();
                    }
                }
            }
            captured
        };
        if need_capture {
            // SAFETY: Capturing mouse outside `RefCell` borrow so synchronous `WM_CAPTURECHANGED` never aliases.
            unsafe {
                let _ = SetCapture(hwnd);
            }
        }
        return LRESULT(0);
    }

    if msg == WM_LBUTTONUP {
        let was_dragging = {
            let Ok(mut st) = cell.try_borrow_mut() else {
                return LRESULT(0);
            };
            if st.dragging_field != -1 {
                st.dragging_field = -1;
                true
            } else {
                let p_chip = st.pressed_chip;
                let p_lock = st.pressed_lock;
                let p_btn = st.pressed_btn;
                st.pressed_chip = -1;
                st.pressed_lock = false;
                st.pressed_btn = -1;

                let scale = (if st.rt.dpi > 0.0 { st.rt.dpi } else { 96.0 }) / 96.0;
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;
                if p_chip >= 0
                    && (p_chip as usize) < RESIZE_PRESETS.len()
                    && rect_contains(st.chip_rects[p_chip as usize], x, y)
                {
                    st.on_pct_edited(Some(RESIZE_PRESETS[p_chip as usize]));
                } else if p_lock && rect_contains(st.lock_cb, x, y) {
                    st.sync_all_fields_clamped(false);
                    st.lock_aspect = !st.lock_aspect;
                    if st.lock_aspect {
                        st.on_width_edited();
                    } else {
                        st.invalidate();
                    }
                } else if p_btn == 0 && rect_contains(st.btn_cancel, x, y) {
                    st.mode = EditSaveMode::Cancelled;
                    st.done = true;
                    wake_modal_loop(hwnd);
                } else if p_btn == 1 && rect_contains(st.btn_save_as, x, y) {
                    st.sync_all_fields_clamped(false);
                    st.mode = EditSaveMode::SaveAs;
                    st.done = true;
                    wake_modal_loop(hwnd);
                } else if p_btn == 2 && st.allow_overwrite && rect_contains(st.btn_apply, x, y) {
                    st.sync_all_fields_clamped(false);
                    st.mode = EditSaveMode::Overwrite;
                    st.done = true;
                    wake_modal_loop(hwnd);
                } else if p_chip != -1 || p_lock || p_btn != -1 {
                    st.invalidate();
                }
                false
            }
        };
        if was_dragging {
            // SAFETY: Releasing capture outside `RefCell` borrow so synchronous `WM_CAPTURECHANGED` never aliases.
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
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
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                if st.dragging_field != -1
                    || st.pressed_chip != -1
                    || st.pressed_lock
                    || st.pressed_btn != -1
                {
                    st.dragging_field = -1;
                    st.pressed_chip = -1;
                    st.pressed_lock = false;
                    st.pressed_btn = -1;
                    st.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_TIMER => {
                if wp.0 == TIMER_RESIZE_CARET {
                    st.caret_visible = !st.caret_visible;
                    st.invalidate();
                    Some(LRESULT(0))
                } else {
                    None
                }
            }
            WM_ACTIVATE => {
                st.caret_visible = (wp.0 & 0xFFFF) as u32 != WA_INACTIVE;
                st.invalidate();
                // Let `DefWindowProcW` restore focus to the dialog after releasing `RefCell` borrow.
                None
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
            WM_MOUSEMOVE => {
                if !st.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: Registering `WM_MOUSELEAVE` tracking on valid HWND.
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    st.tracking_leave = true;
                }
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;

                if (0..3).contains(&st.dragging_field) {
                    let idx = st.dragging_field as usize;
                    let next_caret = st.hit_test_field_caret(idx, x);
                    if next_caret != st.fields[idx].caret {
                        st.fields[idx].caret = next_caret;
                        st.reset_caret_blink();
                        st.invalidate();
                    }
                    st.cursor = IDC_IBEAM;
                    // SAFETY: Setting I-beam cursor while dragging text selection.
                    unsafe {
                        if let Ok(c) = LoadCursorW(None, IDC_IBEAM) {
                            SetCursor(Some(c));
                        }
                    }
                    return LRESULT(0);
                }

                let mut nf = -1;
                for (i, r) in st.field_rects.iter().enumerate() {
                    if rect_contains(*r, x, y) {
                        nf = i as i32;
                        break;
                    }
                }
                let mut nc = -1;
                for (i, r) in st.chip_rects.iter().enumerate() {
                    if rect_contains(*r, x, y) {
                        nc = i as i32;
                        break;
                    }
                }
                let nl = rect_contains(st.lock_cb, x, y);
                let mut nb = -1;
                if rect_contains(st.btn_cancel, x, y) {
                    nb = 0;
                } else if rect_contains(st.btn_save_as, x, y) {
                    nb = 1;
                } else if st.allow_overwrite && rect_contains(st.btn_apply, x, y) {
                    nb = 2;
                }

                let ndis = !st.allow_overwrite && rect_contains(st.btn_apply, x, y);
                if ndis != st.hover_disabled_apply {
                    st.hover_disabled_apply = ndis;
                    if ndis {
                        show_disabled_apply_tooltip(
                            hwnd,
                            &st.tooltip,
                            st.btn_apply,
                            scale,
                            &st.disabled_reason,
                            &st.theme_mgr.palette(),
                        );
                    } else {
                        st.tooltip.hide();
                    }
                }

                if nf != st.hover_field
                    || nc != st.hover_chip
                    || nl != st.hover_lock
                    || nb != st.hover_btn
                {
                    st.hover_field = nf;
                    st.hover_chip = nc;
                    st.hover_lock = nl;
                    st.hover_btn = nb;
                    st.invalidate();
                }
                st.cursor = if nc >= 0 || nl || nb >= 0 {
                    IDC_HAND
                } else if nf >= 0 {
                    IDC_IBEAM
                } else {
                    IDC_ARROW
                };
                // SAFETY: Setting hovered cursor handle.
                unsafe {
                    if let Ok(c) = LoadCursorW(None, st.cursor) {
                        SetCursor(Some(c));
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                st.tracking_leave = false;
                if st.hover_disabled_apply {
                    st.hover_disabled_apply = false;
                    st.tooltip.hide();
                }
                if st.hover_field != -1
                    || st.hover_chip != -1
                    || st.hover_lock
                    || st.hover_btn != -1
                {
                    st.hover_field = -1;
                    st.hover_chip = -1;
                    st.hover_lock = false;
                    st.hover_btn = -1;
                    st.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK => {
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;
                for i in 0..3 {
                    if rect_contains(st.field_rects[i], x, y) {
                        st.focus_field(i as i32, true);
                        return LRESULT(0);
                    }
                }
                Some(LRESULT(0))
            }
            WM_CHAR => {
                if !(0..3).contains(&st.focused_field) {
                    return LRESULT(0);
                }
                if let Some(ch) = char::from_u32(wp.0 as u32)
                    && ch.is_ascii_digit()
                {
                    let idx = st.focused_field as usize;
                    let max_digits = if idx == 2 { 4 } else { 5 };
                    let mut buf = [0u8; 4];
                    let ins = ch.encode_utf8(&mut buf);
                    if st.fields[idx].replace_selection(ins, max_digits) {
                        st.notify_active_field_changed();
                    }
                    st.reset_caret_blink();
                    st.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                // SAFETY: Querying modifier key states.
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let vk = wp.0 as u16;

                if vk == VK_ESCAPE.0 {
                    st.mode = EditSaveMode::Cancelled;
                    st.done = true;
                    wake_modal_loop(hwnd);
                    return LRESULT(0);
                }
                if vk == VK_RETURN.0 {
                    st.sync_all_fields_clamped(false);
                    st.mode = if st.allow_overwrite {
                        EditSaveMode::Overwrite
                    } else {
                        EditSaveMode::SaveAs
                    };
                    st.done = true;
                    wake_modal_loop(hwnd);
                    return LRESULT(0);
                }
                if vk == VK_TAB.0 {
                    let next = if st.focused_field < 0 {
                        0
                    } else {
                        (st.focused_field + if shift { 2 } else { 1 }) % 3
                    };
                    st.focus_field(next, true);
                    return LRESULT(0);
                }
                if !(0..3).contains(&st.focused_field) {
                    return LRESULT(0);
                }
                let idx = st.focused_field as usize;
                let len = st.fields[idx].text.len() as u32;

                if ctrl {
                    match vk {
                        0x41 => {
                            st.fields[idx].select_all();
                            st.reset_caret_blink();
                            st.invalidate();
                        }
                        0x43 => {
                            let txt = if st.fields[idx].has_selection() {
                                st.fields[idx].selected_text()
                            } else {
                                st.fields[idx].text.clone()
                            };
                            let _ = copy_text_to_clipboard(hwnd, &txt);
                        }
                        0x58 => {
                            if st.fields[idx].has_selection() {
                                let txt = st.fields[idx].selected_text();
                                let _ = copy_text_to_clipboard(hwnd, &txt);
                                st.fields[idx].replace_selection("", 5);
                                st.notify_active_field_changed();
                                st.reset_caret_blink();
                                st.invalidate();
                            }
                        }
                        0x56 => {
                            if let Some(raw) = read_text_from_clipboard(hwnd) {
                                let digits: String =
                                    raw.chars().filter(|c| c.is_ascii_digit()).take(6).collect();
                                if !digits.is_empty() {
                                    let max_digits = if idx == 2 { 4 } else { 5 };
                                    st.fields[idx].replace_selection(&digits, max_digits);
                                    st.notify_active_field_changed();
                                    st.reset_caret_blink();
                                    st.invalidate();
                                }
                            }
                        }
                        _ => {}
                    }
                    return LRESULT(0);
                }

                if vk == VK_BACK.0 {
                    if st.fields[idx].has_selection() {
                        st.fields[idx].replace_selection("", 5);
                    } else if st.fields[idx].caret > 0 {
                        let pos = (st.fields[idx].caret - 1) as usize;
                        st.fields[idx].text.remove(pos);
                        st.fields[idx].caret -= 1;
                        st.fields[idx].anchor = st.fields[idx].caret;
                    }
                    st.notify_active_field_changed();
                    st.reset_caret_blink();
                    st.invalidate();
                    return LRESULT(0);
                }
                if vk == VK_DELETE.0 {
                    if st.fields[idx].has_selection() {
                        st.fields[idx].replace_selection("", 5);
                    } else if st.fields[idx].caret < len {
                        let pos = st.fields[idx].caret as usize;
                        st.fields[idx].text.remove(pos);
                    }
                    st.notify_active_field_changed();
                    st.reset_caret_blink();
                    st.invalidate();
                    return LRESULT(0);
                }
                if vk == VK_LEFT.0 {
                    if !shift && st.fields[idx].has_selection() {
                        let lo = st.fields[idx].sel_lo();
                        st.fields[idx].caret = lo;
                        st.fields[idx].anchor = lo;
                    } else {
                        if st.fields[idx].caret > 0 {
                            st.fields[idx].caret -= 1;
                        }
                        if !shift {
                            st.fields[idx].anchor = st.fields[idx].caret;
                        }
                    }
                    st.reset_caret_blink();
                    st.invalidate();
                    return LRESULT(0);
                }
                if vk == VK_RIGHT.0 {
                    if !shift && st.fields[idx].has_selection() {
                        let hi = st.fields[idx].sel_hi();
                        st.fields[idx].caret = hi;
                        st.fields[idx].anchor = hi;
                    } else {
                        if st.fields[idx].caret < len {
                            st.fields[idx].caret += 1;
                        }
                        if !shift {
                            st.fields[idx].anchor = st.fields[idx].caret;
                        }
                    }
                    st.reset_caret_blink();
                    st.invalidate();
                    return LRESULT(0);
                }
                if vk == VK_HOME.0 {
                    st.fields[idx].caret = 0;
                    if !shift {
                        st.fields[idx].anchor = 0;
                    }
                    st.reset_caret_blink();
                    st.invalidate();
                    return LRESULT(0);
                }
                if vk == VK_END.0 {
                    st.fields[idx].caret = len;
                    if !shift {
                        st.fields[idx].anchor = len;
                    }
                    st.reset_caret_blink();
                    st.invalidate();
                    return LRESULT(0);
                }
                if vk == VK_UP.0 || vk == VK_DOWN.0 {
                    let step = if vk == VK_UP.0 { 1 } else { -1 };
                    match idx {
                        0 => {
                            st.cur_w =
                                (st.parse_field_int(0, 1, 16384, st.cur_w) + step).clamp(1, 16384);
                            let w_str = st.cur_w.to_string();
                            st.fields[0].set_text(w_str, false);
                            st.on_width_edited();
                        }
                        1 => {
                            st.cur_h =
                                (st.parse_field_int(1, 1, 16384, st.cur_h) + step).clamp(1, 16384);
                            let h_str = st.cur_h.to_string();
                            st.fields[1].set_text(h_str, false);
                            st.on_height_edited();
                        }
                        2 => {
                            let np =
                                (st.parse_field_int(2, 1, 1000, st.cur_pct) + step).clamp(1, 1000);
                            st.on_pct_edited(Some(np));
                        }
                        _ => {}
                    }
                    st.reset_caret_blink();
                    return LRESULT(0);
                }
                Some(LRESULT(0))
            }
            WM_CLOSE => {
                st.mode = EditSaveMode::Cancelled;
                st.done = true;
                wake_modal_loop(hwnd);
                Some(LRESULT(0))
            }
            windows::Win32::UI::WindowsAndMessaging::WM_KILLFOCUS => {
                let changed = st.pressed_chip != -1
                    || st.pressed_lock
                    || st.pressed_btn != -1
                    || st.dragging_field != -1;
                st.pressed_chip = -1;
                st.pressed_lock = false;
                st.pressed_btn = -1;
                st.dragging_field = -1;
                if changed {
                    st.invalidate();
                }
                None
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

pub fn show_resize_dialog(
    owner: HWND,
    rc: Rc<RenderContext>,
    theme_mgr: &ThemeManager,
    orig_width: u32,
    orig_height: u32,
    allow_overwrite: bool,
    overwrite_disabled_reason: &str,
) -> ResizeDialogResult {
    static REG: std::sync::Once = std::sync::Once::new();
    let class_wide = to_wide_null(RESIZE_DIALOG_CLASS);
    REG.call_once(|| {
        // SAFETY: Registering dialog window class once per process.
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(resize_wnd_proc),
                hInstance: hinst,
                hIcon: load_app_icon(hinst),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(class_wide.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        }
    });

    let ow = (orig_width as i32).max(1);
    let oh = (orig_height as i32).max(1);
    let mut fields = [
        NumericField::default(),
        NumericField::default(),
        NumericField::default(),
    ];
    fields[0].set_text(ow.to_string(), true);
    fields[1].set_text(oh.to_string(), false);
    fields[2].set_text("100".to_string(), false);

    let mut st = Box::new(ResizeState {
        rc: rc.clone(),
        theme_mgr,
        rt: WindowRenderTarget::new(),
        icons: IconRenderer::new(),
        tooltip: FluentToolTip::new(rc.clone()),
        hwnd: HWND::default(),
        fields,
        focused_field: 0,
        dragging_field: -1,
        caret_visible: true,
        orig_w: ow,
        orig_h: oh,
        aspect: ow as f64 / oh as f64,
        cur_w: ow,
        cur_h: oh,
        cur_pct: 100,
        lock_aspect: true,
        allow_overwrite,
        disabled_reason: overwrite_disabled_reason.to_string(),
        chip_rects: [D2D_RECT_F::default(); 6],
        field_rects: [D2D_RECT_F::default(); 3],
        lock_cb: D2D_RECT_F::default(),
        btn_cancel: D2D_RECT_F::default(),
        btn_save_as: D2D_RECT_F::default(),
        btn_apply: D2D_RECT_F::default(),
        hover_field: -1,
        hover_chip: -1,
        hover_lock: false,
        hover_btn: -1,
        pressed_chip: -1,
        pressed_lock: false,
        pressed_btn: -1,
        hover_disabled_apply: false,
        tracking_leave: false,
        cursor: IDC_ARROW,
        mode: EditSaveMode::Cancelled,
        done: false,
    });

    let dpi = dpi_for_hwnd(owner);
    let scale = dpi / 96.0;
    let mut wr = RECT {
        left: 0,
        top: 0,
        right: (440.0 * scale).round() as i32,
        bottom: (310.0 * scale).round() as i32,
    };
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    // SAFETY: Computing outer window rect for the desired DIP client dimensions.
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut wr, style, false, WINDOW_EX_STYLE(0), dpi as u32);
    }

    let title_wide = to_wide_null("Resize Image");
    // SAFETY: Creating modal Resize dialog HWND.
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
        return ResizeDialogResult::default();
    }
    st.hwnd = hwnd;

    let st_cell = Box::new(RefCell::new(*st));
    let st_ptr: *mut RefCell<ResizeState<'_>> = Box::into_raw(st_cell);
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
    // SAFETY: Reading initial client dimensions.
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
        {
            let mut s = (*st_ptr).borrow_mut();
            s.reset_caret_blink();
            s.paint();
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetFocus(Some(hwnd));
    }
    let mut owner_guard = OwnerModalGuard::disable(owner);

    let mut msg = MSG::default();
    let mut gm = 1i32;
    loop {
        // SAFETY: Reading `done` via `RefCell` borrow and checking live HWND without aliasing.
        if unsafe { (*st_ptr).borrow().done || !IsWindow(Some(hwnd)).as_bool() } {
            break;
        }
        // SAFETY: Standard Win32 modal message loop.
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
        // SAFETY: Re-posting WM_QUIT to outer loop.
        unsafe {
            PostQuitMessage(msg.wParam.0 as i32);
        }
    }

    // Safe teardown order: stop timer, unhook listeners, re-enable/activate owner, detach GWLP_USERDATA, DestroyWindow BEFORE freeing D2D handles.
    // SAFETY: Cleaning up Win32 resources in strict teardown order and reclaiming `st_ptr`.
    unsafe {
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = KillTimer(Some(hwnd), TIMER_RESIZE_CARET);
        }
    }
    theme_mgr.remove_listener(listener_key);
    theme_mgr.untrack_window(hwnd);
    // SAFETY: Hiding tooltip prior to destroying dialog.
    unsafe {
        (*st_ptr).borrow().tooltip.hide();
    }
    owner_guard.restore_before_destroy(hwnd);
    // SAFETY: Destroying dialog window after owner re-enable/activation and reclaiming boxed state.
    let mut st = unsafe {
        if IsWindow(Some(hwnd)).as_bool() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        Box::from_raw(st_ptr).into_inner()
    };
    st.tooltip.release_gpu_resources();
    st.icons.clear();
    st.rt.reset();

    ResizeDialogResult {
        mode: st.mode,
        width: st.cur_w.max(1) as u32,
        height: st.cur_h.max(1) as u32,
    }
}
