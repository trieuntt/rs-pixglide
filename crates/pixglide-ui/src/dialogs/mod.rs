pub mod resize;
pub mod settings;

pub use resize::{RESIZE_DIALOG_CLASS, show_resize_dialog};
pub use settings::{
    NOTICE_DIALOG_CLASS, SETTINGS_DIALOG_CLASS, show_confirm_dialog, show_notice_dialog,
    show_settings_dialog,
};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetActiveWindow, IsWindowEnabled, SetActiveWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, HICON, IsIconic, IsWindow, LoadIconW, PostMessageW, SPI_GETWORKAREA,
    SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, SystemParametersInfoW, WM_NULL,
};
use windows::core::PCWSTR;

use crate::popup::FluentToolTip;
use crate::theme::ThemePalette;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum EditSaveMode {
    #[default]
    Cancelled,
    Overwrite,
    SaveAs,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ResizeDialogResult {
    pub mode: EditSaveMode,
    pub width: u32,
    pub height: u32,
}

pub(crate) fn load_app_icon(hinst: HINSTANCE) -> HICON {
    // SAFETY: Resource ID 101 is the embedded PixGlide application icon when present.
    unsafe { LoadIconW(Some(hinst), PCWSTR(101usize as *const u16)) }.unwrap_or_default()
}

pub(crate) fn center_over_owner(hwnd: HWND, owner: HWND, px_w: i32, px_h: i32) {
    let mut ref_rect = RECT::default();
    // SAFETY: Querying non-minimized owner window rect or primary monitor work area.
    unsafe {
        if !owner.0.is_null() && IsWindow(Some(owner)).as_bool() && !IsIconic(owner).as_bool() {
            let _ = GetWindowRect(owner, &mut ref_rect);
        } else {
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut ref_rect as *mut RECT).cast()),
                Default::default(),
            );
        }
        let mon = MonitorFromRect(&ref_rect, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let max_x = (mi.rcWork.right - px_w - 8).max(mi.rcWork.left + 8);
        let max_y = (mi.rcWork.bottom - px_h - 8).max(mi.rcWork.top + 8);
        let x = ((ref_rect.left + ref_rect.right - px_w) / 2).clamp(mi.rcWork.left + 8, max_x);
        let y = ((ref_rect.top + ref_rect.bottom - px_h) / 2).clamp(mi.rcWork.top + 8, max_y);
        let _ = SetWindowPos(hwnd, None, x, y, px_w, px_h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

pub(crate) fn show_disabled_apply_tooltip(
    hwnd: HWND,
    tip: &FluentToolTip,
    btn_rect: D2D_RECT_F,
    scale: f32,
    reason: &str,
    pal: &ThemePalette,
) {
    if reason.is_empty() {
        return;
    }
    let mut tl = POINT {
        x: (btn_rect.left * scale).round() as i32,
        y: (btn_rect.top * scale).round() as i32,
    };
    let mut br = POINT {
        x: (btn_rect.right * scale).round() as i32,
        y: (btn_rect.bottom * scale).round() as i32,
    };
    // SAFETY: Converting client coordinates on valid HWND to screen coordinates.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut tl);
        let _ = ClientToScreen(hwnd, &mut br);
    }
    tip.show_for_rect(
        hwnd,
        reason,
        RECT {
            left: tl.x,
            top: tl.y,
            right: br.x,
            bottom: br.y,
        },
        pal,
    );
}

/// Posts `WM_NULL` to wake a modal `GetMessageW` loop immediately when `done = true` is set
/// from a synchronously sent Win32 message (e.g. `WM_CLOSE`, `WM_ACTIVATEAPP`, `WM_KILLFOCUS`).
pub(crate) fn wake_modal_loop(hwnd: HWND) {
    // SAFETY: Posting a benign `WM_NULL` to a live HWND on the current thread wakes `GetMessageW`.
    unsafe {
        if !hwnd.0.is_null() && IsWindow(Some(hwnd)).as_bool() {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
}

/// RAII guard that disables a modal dialog's owner window and guarantees re-enabling it
/// (and handing activation back before `DestroyWindow` so Windows never switches foreground to
/// another application when closing the dialog).
pub(crate) struct OwnerModalGuard {
    owner: HWND,
    disabled: bool,
}

impl OwnerModalGuard {
    pub(crate) fn disable(owner: HWND) -> Self {
        let mut disabled = false;
        // SAFETY: Disabling an enabled, live owner HWND while a modal dialog is shown.
        unsafe {
            if !owner.0.is_null()
                && IsWindow(Some(owner)).as_bool()
                && IsWindowEnabled(owner).as_bool()
            {
                let _ = EnableWindow(owner, false);
                disabled = true;
            }
        }
        Self { owner, disabled }
    }

    pub(crate) fn restore_before_destroy(&mut self, dialog_hwnd: HWND) {
        if !self.disabled {
            return;
        }
        self.disabled = false;
        // SAFETY: Re-enabling owner and transferring activation before `DestroyWindow(dialog_hwnd)`.
        unsafe {
            if !self.owner.0.is_null() && IsWindow(Some(self.owner)).as_bool() {
                let dialog_active = !dialog_hwnd.0.is_null() && GetActiveWindow() == dialog_hwnd;
                let _ = EnableWindow(self.owner, true);
                if dialog_active {
                    let _ = SetActiveWindow(self.owner);
                }
            }
        }
    }
}

impl Drop for OwnerModalGuard {
    fn drop(&mut self) {
        if !self.disabled {
            return;
        }
        self.disabled = false;
        // SAFETY: Ensuring the owner window is never left permanently disabled on unwind/early exit.
        unsafe {
            if !self.owner.0.is_null() && IsWindow(Some(self.owner)).as_bool() {
                let _ = EnableWindow(self.owner, true);
            }
        }
    }
}
