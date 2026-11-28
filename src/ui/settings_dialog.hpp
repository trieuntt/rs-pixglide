#pragma once

#include "ui/icons.hpp"
#include "ui/render_context.hpp"
#include "ui/theme.hpp"
#include "win32/file_assoc.hpp"
#include "win32/settings.hpp"

#include <windows.h>

#include <string_view>

namespace viewra::ui {

void show_notice_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    std::wstring_view title,
    std::wstring_view message,
    bool is_error = false,
    IconId icon = IconId::Info
);

// Theme-synced Yes/No confirmation dialog (No Secondary + Yes Danger default, delete icon).
bool show_confirm_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    std::wstring_view title,
    std::wstring_view message
);

// Two-tab Flat Design live-apply Settings dialog: General + Windows Integration (3-col table).
void show_settings_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    win32::SettingsManager& settings,
    win32::FileAssociationManager& file_assoc
);

} // namespace viewra::ui
