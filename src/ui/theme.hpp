#pragma once

#include <windows.h>
#include <d2d1.h>

#include <cstdint>
#include <functional>
#include <string>
#include <string_view>
#include <vector>

namespace viewra::ui {

constexpr D2D1_COLOR_F rgb_f(uint8_t r, uint8_t g, uint8_t b, float a = 1.0f) noexcept {
    return D2D1_COLOR_F{r / 255.0f, g / 255.0f, b / 255.0f, a};
}

constexpr COLORREF rgb_cr(uint8_t r, uint8_t g, uint8_t b) noexcept {
    return static_cast<COLORREF>(r | (static_cast<uint32_t>(g) << 8) | (static_cast<uint32_t>(b) << 16));
}

// Exact 30 Windows 11 Fluent 2 color tokens from 04-design-system-colors.md
struct ThemePalette {
    bool is_dark = true;

    D2D1_COLOR_F canvas_bg{};
    D2D1_COLOR_F surface_toolbar{};
    D2D1_COLOR_F surface_panel{};
    D2D1_COLOR_F surface_card{};
    D2D1_COLOR_F surface_hover{};
    D2D1_COLOR_F surface_pressed{};
    D2D1_COLOR_F border_subtle{};
    D2D1_COLOR_F border_strong{};
    D2D1_COLOR_F text_primary{};
    D2D1_COLOR_F text_secondary{};
    D2D1_COLOR_F text_disabled{};
    D2D1_COLOR_F icon_toolbar{};
    D2D1_COLOR_F accent{};
    D2D1_COLOR_F accent_hover{};
    D2D1_COLOR_F accent_subtle{};
    D2D1_COLOR_F accent_text{};
    D2D1_COLOR_F danger{};
    D2D1_COLOR_F danger_hover{};
    D2D1_COLOR_F danger_icon{};
    D2D1_COLOR_F danger_subtle{};
    D2D1_COLOR_F danger_text{};
    D2D1_COLOR_F toast_bg{};
    D2D1_COLOR_F scrollbar_handle{};
    D2D1_COLOR_F scrollbar_handle_hover{};
    D2D1_COLOR_F input_bg{};
    D2D1_COLOR_F input_hover{};
    D2D1_COLOR_F input_focus{};
    D2D1_COLOR_F control_bg{};
    D2D1_COLOR_F control_hover{};
    D2D1_COLOR_F control_pressed{};

    // Win32 COLORREF counterparts for DWM titlebar & native EDIT controls
    COLORREF cr_surface_toolbar = 0;
    COLORREF cr_surface_panel = 0;
    COLORREF cr_text_primary = 0;
    COLORREF cr_input_bg = 0;
    COLORREF cr_input_focus = 0;
};

const ThemePalette& dark_palette() noexcept;
const ThemePalette& light_palette() noexcept;

class ThemeManager {
public:
    using Listener = std::function<void(const ThemePalette&)>;

    explicit ThemeManager(std::string_view initial_mode = "system");

    [[nodiscard]] const std::string& mode() const noexcept { return mode_; }
    [[nodiscard]] bool is_dark() const noexcept { return palette_->is_dark; }
    [[nodiscard]] const ThemePalette& palette() const noexcept { return *palette_; }

    void set_mode(std::string_view mode);
    void on_system_theme_changed();

    void apply_window_titlebar(HWND hwnd);
    void untrack_window(HWND hwnd);
    void add_listener(void* owner, Listener cb);
    void remove_listener(void* owner);

private:
    const ThemePalette* resolve_palette() const;
    void broadcast();

    std::string mode_ = "system";
    const ThemePalette* palette_ = nullptr;
    std::vector<HWND> tracked_windows_;
    std::vector<std::pair<void*, Listener>> listeners_;
};

} // namespace viewra::ui
