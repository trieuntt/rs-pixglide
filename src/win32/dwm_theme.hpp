#pragma once

#include <windows.h>

namespace viewra::win32 {

// Read HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme.
bool is_windows_apps_dark_mode();

// Sync Win10/Win11 DWM titlebar Dark/Light mode + Win11 caption/text COLORREF + Win10 NC repaint.
void apply_dwm_titlebar_theme(HWND hwnd, bool is_dark, COLORREF caption_color, COLORREF text_color);

// True when Windows user has disabled client area animations (prefers-reduced-motion).
bool is_reduced_motion_enabled();

} // namespace viewra::win32
