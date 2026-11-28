#include "ui/theme.hpp"
#include "win32/dwm_theme.hpp"

#include <algorithm>

namespace viewra::ui {
namespace {

constexpr ThemePalette kDark = {
    true,
    rgb_f(0x17, 0x17, 0x19),        // canvas_bg #171719
    rgb_f(0x20, 0x20, 0x22),        // surface_toolbar #202022
    rgb_f(0x20, 0x20, 0x22),        // surface_panel #202022
    rgb_f(0x2B, 0x2B, 0x2E),        // surface_card #2B2B2E
    rgb_f(0x35, 0x35, 0x3A),        // surface_hover #35353A
    rgb_f(0x2E, 0x2E, 0x33),        // surface_pressed #2E2E33
    rgb_f(0x32, 0x32, 0x37),        // border_subtle #323237
    rgb_f(0x47, 0x47, 0x4E),        // border_strong #47474E
    rgb_f(0xF5, 0xF5, 0xF7),        // text_primary #F5F5F7
    rgb_f(0xA8, 0xAA, 0xB4),        // text_secondary #A8AAB4
    rgb_f(0x63, 0x65, 0x6F),        // text_disabled #63656F
    rgb_f(0xD0, 0xD2, 0xDA),        // icon_toolbar #D0D2DA
    rgb_f(0x60, 0xCD, 0xFF),        // accent #60CDFF
    rgb_f(0x77, 0xD5, 0xFF),        // accent_hover #77D5FF
    rgb_f(0x60, 0xCD, 0xFF, 0.14f), // accent_subtle
    rgb_f(0x08, 0x11, 0x19),        // accent_text #081119
    rgb_f(0xC4, 0x2B, 0x1C),        // danger #C42B1C
    rgb_f(0xD6, 0x37, 0x27),        // danger_hover #D63727
    rgb_f(0xFF, 0x99, 0xA4),        // danger_icon #FF99A4
    rgb_f(0xFF, 0x99, 0xA4, 0.14f), // danger_subtle
    rgb_f(0xFF, 0xFF, 0xFF),        // danger_text #FFFFFF
    rgb_f(0x26, 0x26, 0x2A, 0.96f), // toast_bg
    rgb_f(0x4C, 0x4C, 0x54),        // scrollbar_handle #4C4C54
    rgb_f(0x64, 0x64, 0x6E),        // scrollbar_handle_hover #64646E
    rgb_f(0x25, 0x25, 0x28),        // input_bg #252528
    rgb_f(0x2E, 0x2E, 0x33),        // input_hover #2E2E33
    rgb_f(0x1E, 0x1E, 0x21),        // input_focus #1E1E21
    rgb_f(0x30, 0x30, 0x35),        // control_bg #303035
    rgb_f(0x38, 0x38, 0x3E),        // control_hover #38383E
    rgb_f(0x26, 0x26, 0x2A),        // control_pressed #26262A
    rgb_cr(0x20, 0x20, 0x22),
    rgb_cr(0x20, 0x20, 0x22),
    rgb_cr(0xF5, 0xF5, 0xF7),
    rgb_cr(0x25, 0x25, 0x28),
    rgb_cr(0x1E, 0x1E, 0x21),
};

constexpr ThemePalette kLight = {
    false,
    rgb_f(0xF3, 0xF3, 0xF3),        // canvas_bg #F3F3F3
    rgb_f(0xF9, 0xF9, 0xF9),        // surface_toolbar #F9F9F9
    rgb_f(0xF3, 0xF3, 0xF3),        // surface_panel #F3F3F3
    rgb_f(0xFF, 0xFF, 0xFF),        // surface_card #FFFFFF
    rgb_f(0xEA, 0xEA, 0xEF),        // surface_hover #EAEAEF
    rgb_f(0xE0, 0xE0, 0xE6),        // surface_pressed #E0E0E6
    rgb_f(0xE5, 0xE5, 0xEA),        // border_subtle #E5E5EA
    rgb_f(0xC7, 0xC7, 0xD0),        // border_strong #C7C7D0
    rgb_f(0x1A, 0x1A, 0x1F),        // text_primary #1A1A1F
    rgb_f(0x5C, 0x5C, 0x66),        // text_secondary #5C5C66
    rgb_f(0x9E, 0x9E, 0xA8),        // text_disabled #9E9EA8
    rgb_f(0x3B, 0x3B, 0x44),        // icon_toolbar #3B3B44
    rgb_f(0x00, 0x67, 0xC0),        // accent #0067C0
    rgb_f(0x00, 0x5F, 0xB0),        // accent_hover #005FB0
    rgb_f(0x00, 0x67, 0xC0, 0.10f), // accent_subtle
    rgb_f(0xFF, 0xFF, 0xFF),        // accent_text #FFFFFF
    rgb_f(0xC4, 0x2B, 0x1C),        // danger #C42B1C
    rgb_f(0xB1, 0x24, 0x16),        // danger_hover #B12416
    rgb_f(0xC4, 0x2B, 0x1C),        // danger_icon #C42B1C
    rgb_f(0xC4, 0x2B, 0x1C, 0.09f), // danger_subtle
    rgb_f(0xFF, 0xFF, 0xFF),        // danger_text #FFFFFF
    rgb_f(0xFF, 0xFF, 0xFF, 0.96f), // toast_bg
    rgb_f(0xC4, 0xC4, 0xCC),        // scrollbar_handle #C4C4CC
    rgb_f(0x9B, 0x9B, 0xA6),        // scrollbar_handle_hover #9B9BA6
    rgb_f(0xFF, 0xFF, 0xFF),        // input_bg #FFFFFF
    rgb_f(0xF9, 0xF9, 0xFA),        // input_hover #F9F9FA
    rgb_f(0xFF, 0xFF, 0xFF),        // input_focus #FFFFFF
    rgb_f(0xFF, 0xFF, 0xFF),        // control_bg #FFFFFF
    rgb_f(0xF6, 0xF6, 0xF8),        // control_hover #F6F6F8
    rgb_f(0xEF, 0xEF, 0xF2),        // control_pressed #EFEFF2
    rgb_cr(0xF9, 0xF9, 0xF9),
    rgb_cr(0xF3, 0xF3, 0xF3),
    rgb_cr(0x1A, 0x1A, 0x1F),
    rgb_cr(0xFF, 0xFF, 0xFF),
    rgb_cr(0xFF, 0xFF, 0xFF),
};

} // namespace

const ThemePalette& dark_palette() noexcept { return kDark; }
const ThemePalette& light_palette() noexcept { return kLight; }

ThemeManager::ThemeManager(std::string_view initial_mode) {
    if (initial_mode == "dark" || initial_mode == "light" || initial_mode == "system") {
        mode_ = std::string(initial_mode);
    } else {
        mode_ = "system";
    }
    palette_ = resolve_palette();
}

const ThemePalette* ThemeManager::resolve_palette() const {
    if (mode_ == "dark") return &kDark;
    if (mode_ == "light") return &kLight;
    return win32::is_windows_apps_dark_mode() ? &kDark : &kLight;
}

void ThemeManager::set_mode(std::string_view mode) {
    std::string norm = (mode == "dark" || mode == "light") ? std::string(mode) : "system";
    const ThemePalette* prev = palette_;
    mode_ = norm;
    palette_ = resolve_palette();
    if (palette_ != prev) {
        broadcast();
    }
}

void ThemeManager::on_system_theme_changed() {
    if (mode_ != "system") return;
    const ThemePalette* next = resolve_palette();
    if (next != palette_) {
        palette_ = next;
        broadcast();
    }
}

void ThemeManager::apply_window_titlebar(HWND hwnd) {
    if (!hwnd || !::IsWindow(hwnd)) return;
    win32::apply_dwm_titlebar_theme(
        hwnd, palette_->is_dark, palette_->cr_surface_toolbar, palette_->cr_text_primary);
    if (std::find(tracked_windows_.begin(), tracked_windows_.end(), hwnd) == tracked_windows_.end()) {
        tracked_windows_.push_back(hwnd);
    }
}

void ThemeManager::untrack_window(HWND hwnd) {
    tracked_windows_.erase(
        std::remove(tracked_windows_.begin(), tracked_windows_.end(), hwnd),
        tracked_windows_.end());
}

void ThemeManager::add_listener(void* owner, Listener cb) {
    remove_listener(owner);
    listeners_.emplace_back(owner, std::move(cb));
}

void ThemeManager::remove_listener(void* owner) {
    listeners_.erase(
        std::remove_if(listeners_.begin(), listeners_.end(), [&](const auto& p) { return p.first == owner; }),
        listeners_.end());
}

void ThemeManager::broadcast() {
    tracked_windows_.erase(
        std::remove_if(tracked_windows_.begin(), tracked_windows_.end(), [](HWND h) { return !::IsWindow(h); }),
        tracked_windows_.end());
    for (HWND h : tracked_windows_) {
        win32::apply_dwm_titlebar_theme(
            h, palette_->is_dark, palette_->cr_surface_toolbar, palette_->cr_text_primary);
    }
    auto copy = listeners_;
    for (auto& [_, cb] : copy) {
        if (cb) cb(*palette_);
    }
}

} // namespace viewra::ui
