#include "win32/dwm_theme.hpp"
#include "win32/win_utils.hpp"

#include <dwmapi.h>

namespace viewra::win32 {
namespace {

constexpr DWORD kDwmwaUseImmersiveDarkMode = 20;
constexpr DWORD kDwmwaUseImmersiveDarkModeBefore20H1 = 19;
constexpr DWORD kDwmwaCaptionColor = 35;
constexpr DWORD kDwmwaTextColor = 36;

} // namespace

bool is_windows_apps_dark_mode() {
    UniqueHKey key;
    if (::RegOpenKeyExW(
            HKEY_CURRENT_USER,
            L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            0, KEY_READ, key.put()) != ERROR_SUCCESS) {
        return true;
    }
    DWORD val = 0;
    DWORD sz = sizeof(val);
    DWORD type = 0;
    if (::RegQueryValueExW(key.get(), L"AppsUseLightTheme", nullptr, &type, reinterpret_cast<LPBYTE>(&val), &sz) == ERROR_SUCCESS &&
        type == REG_DWORD) {
        return val == 0;
    }
    return true;
}

void apply_dwm_titlebar_theme(HWND hwnd, bool is_dark, COLORREF caption_color, COLORREF text_color) {
    if (!hwnd || !::IsWindow(hwnd)) return;

    BOOL dark = is_dark ? TRUE : FALSE;
    if (FAILED(::DwmSetWindowAttribute(hwnd, kDwmwaUseImmersiveDarkMode, &dark, sizeof(dark)))) {
        ::DwmSetWindowAttribute(hwnd, kDwmwaUseImmersiveDarkModeBefore20H1, &dark, sizeof(dark));
    }

    if (get_windows_build_number() >= 22000) {
        ::DwmSetWindowAttribute(hwnd, kDwmwaCaptionColor, &caption_color, sizeof(caption_color));
        ::DwmSetWindowAttribute(hwnd, kDwmwaTextColor, &text_color, sizeof(text_color));
    } else if (::IsWindowVisible(hwnd)) {
        BOOL is_fg = (::GetForegroundWindow() == hwnd);
        ::DefWindowProcW(hwnd, WM_NCACTIVATE, is_fg ? FALSE : TRUE, 0);
        ::DefWindowProcW(hwnd, WM_NCACTIVATE, is_fg ? TRUE : FALSE, 0);
        ::RedrawWindow(hwnd, nullptr, nullptr, RDW_FRAME | RDW_INVALIDATE | RDW_UPDATENOW);
    }
}

bool is_reduced_motion_enabled() {
    BOOL anim_enabled = TRUE;
    if (::SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &anim_enabled, 0)) {
        return anim_enabled == FALSE;
    }
    return false;
}

} // namespace viewra::win32
