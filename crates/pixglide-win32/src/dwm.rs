use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_VALUE_TYPE, RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetForegroundWindow, IsWindow, IsWindowVisible, SPI_GETCLIENTAREAANIMATION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW, WM_NCACTIVATE,
};
use windows::core::{BOOL, PCWSTR};

use crate::utils::{OwnedHKey, get_windows_build_number, to_wide_null};

const DWMWA_CLOAK: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(13);
const DWMWA_USE_IMMERSIVE_DARK_MODE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
const DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(19);
const DWMWA_WINDOW_CORNER_PREFERENCE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
const DWMWA_CAPTION_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(35);
const DWMWA_TEXT_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(36);
const DWMWCP_DONOTROUND: u32 = 1;
const DWMWCP_ROUND: u32 = 2;

/// Reads `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`.
/// Returns `true` when Windows Apps Dark Mode is active (or if the registry value is absent).
pub fn is_windows_apps_dark_mode() -> bool {
    let wpath = to_wide_null(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let wname = to_wide_null("AppsUseLightTheme");
    let mut hkey = HKEY::default();

    // SAFETY: Standard HKCU read-only registry query with RAII `OwnedHKey`.
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wpath.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return true;
        }
        let _guard = OwnedHKey(hkey);

        let mut val: u32 = 0;
        let mut sz: u32 = std::mem::size_of::<u32>() as u32;
        let mut val_type = REG_VALUE_TYPE(0);
        if RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut val_type),
            Some((&mut val as *mut u32).cast::<u8>()),
            Some(&mut sz),
        ) == ERROR_SUCCESS
            && val_type == REG_DWORD
            && sz == std::mem::size_of::<u32>() as u32
        {
            return val == 0;
        }
    }
    true
}

/// Syncs Win10/Win11 DWM titlebar Dark/Light mode + Win11 caption/text COLORREF + Win10 NC repaint.
pub fn apply_dwm_titlebar_theme(hwnd: HWND, is_dark: bool, caption_color: u32, text_color: u32) {
    // SAFETY: Validates `hwnd` with `IsWindow` before calling DWM / Win32 window attributes.
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return;
        }

        let dark = BOOL::from(is_dark);
        if DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        )
        .is_err()
        {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1,
                (&dark as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );
        }

        if get_windows_build_number() >= 22000 {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                (&caption_color as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TEXT_COLOR,
                (&text_color as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        } else if IsWindowVisible(hwnd).as_bool() {
            let is_fg = GetForegroundWindow() == hwnd;
            let _ = DefWindowProcW(hwnd, WM_NCACTIVATE, WPARAM(usize::from(!is_fg)), LPARAM(0));
            let _ = DefWindowProcW(hwnd, WM_NCACTIVATE, WPARAM(usize::from(is_fg)), LPARAM(0));
            let _ = RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_FRAME | RDW_INVALIDATE | RDW_UPDATENOW,
            );
        }
    }
}

/// Reads the user's Windows DWM Accent Color `(R, G, B)` from `HKCU\Software\Microsoft\Windows\DWM`.
/// Returns `None` if the registry value is unavailable (callers may filter near-grayscale accents).
pub fn get_windows_accent_color() -> Option<(u8, u8, u8)> {
    let wpath = to_wide_null(r"Software\Microsoft\Windows\DWM");
    let mut hkey = HKEY::default();

    // SAFETY: Standard read-only HKCU registry query with RAII `OwnedHKey`.
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wpath.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let _guard = OwnedHKey(hkey);

        let query_dword = |name: &str| -> Option<u32> {
            let wname = to_wide_null(name);
            let mut val: u32 = 0;
            let mut sz: u32 = std::mem::size_of::<u32>() as u32;
            let mut val_type = REG_VALUE_TYPE(0);
            if RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut val_type),
                Some((&mut val as *mut u32).cast::<u8>()),
                Some(&mut sz),
            ) == ERROR_SUCCESS
                && val_type == REG_DWORD
                && sz == std::mem::size_of::<u32>() as u32
            {
                Some(val)
            } else {
                None
            }
        };

        // `AccentColor` is stored as ABGR (0xAABBGGRR).
        if let Some(abgr) = query_dword("AccentColor") {
            let r = (abgr & 0xFF) as u8;
            let g = ((abgr >> 8) & 0xFF) as u8;
            let b = ((abgr >> 16) & 0xFF) as u8;
            return Some((r, g, b));
        }

        // Fallback: `ColorizationColor` is stored as ARGB (0xAARRGGBB).
        if let Some(argb) = query_dword("ColorizationColor") {
            let r = ((argb >> 16) & 0xFF) as u8;
            let g = ((argb >> 8) & 0xFF) as u8;
            let b = (argb & 0xFF) as u8;
            return Some((r, g, b));
        }
    }
    None
}

/// Configures a custom-titlebar borderless window so it keeps native Windows 11 rounded corners,
/// DWM drop shadow, and Aero Snap support while drawing its own Direct2D chrome.
pub fn apply_dwm_borderless_window_frame(hwnd: HWND, is_dark: bool) {
    // SAFETY: Validates `hwnd` before applying DWM attributes and 1px frame shadow extension.
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return;
        }

        let dark = BOOL::from(is_dark);
        if DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        )
        .is_err()
        {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1,
                (&dark as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );
        }

        if get_windows_build_number() >= 22000 {
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }

        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 1,
            cyBottomHeight: 0,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

/// Cloaks or uncloaks a window in DWM so startup frame layout and the first GPU `Present()`
/// complete completely off-screen before the window ever becomes visible to the user.
pub fn set_dwm_window_cloaked(hwnd: HWND, cloaked: bool) {
    // SAFETY: Validates `hwnd` with `IsWindow` before setting `DWMWA_CLOAK`.
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        let val = BOOL::from(cloaked);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            (&val as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        );
    }
}

/// Waits for the current DWM composition cycle so a freshly presented DXGI flip-model
/// backbuffer is latched before uncloaking a newly created window.
pub fn flush_dwm() {
    // SAFETY: Standard DWM synchronization call; returns immediately if composition is inactive.
    unsafe {
        let _ = DwmFlush();
    }
}

/// Clears Windows 11 rounded corners and DWM frame shadow margins while in true fullscreen.
pub fn apply_dwm_fullscreen_frame(hwnd: HWND) {
    // SAFETY: Validates `hwnd` before clearing rounded corners and frame shadow extension.
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        if get_windows_build_number() >= 22000 {
            let corner = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 0,
            cyBottomHeight: 0,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

/// Returns `true` when the Windows user has disabled client area animations (`prefers-reduced-motion`).
pub fn is_reduced_motion_enabled() -> bool {
    let mut anim_enabled = BOOL(1);
    // SAFETY: `SPI_GETCLIENTAREAANIMATION` writes a `BOOL` into `pvParam`.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut anim_enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if ok { !anim_enabled.as_bool() } else { false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dwm_queries_and_null_hwnd_are_safe() {
        let _ = is_windows_apps_dark_mode();
        let _ = is_reduced_motion_enabled();
        apply_dwm_titlebar_theme(HWND::default(), true, 0x00202022, 0x00FFFFFF);
    }
}
