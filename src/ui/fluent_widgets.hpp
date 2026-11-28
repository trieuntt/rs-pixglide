#pragma once

#include "ui/icons.hpp"
#include "ui/render_context.hpp"
#include "ui/theme.hpp"

#include <d2d1_3.h>
#include <dwrite_3.h>

#include <string_view>
#include <vector>

namespace viewra::ui {

struct WidgetState {
    bool hovered = false;
    bool pressed = false;
    bool disabled = false;
    bool checked = false;
    bool focused = false; // Visible 2px accent ring only for keyboard focus (UI UX Pro Max)
};

enum class ButtonVariant {
    Primary,
    Secondary,
    Danger,
    ZoomPill,
    PresetChip,
};

inline bool rect_contains(const D2D1_RECT_F& r, float x, float y) noexcept {
    return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}

inline D2D1_COLOR_F lerp_color(const D2D1_COLOR_F& a, const D2D1_COLOR_F& b, float t) noexcept {
    return {
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    };
}

// Unified Direct2D Fluent 2 widget renderer matching 02-layout-and-windows.md & 04-design-system-colors.md
namespace fluent {

void fill_rounded(ID2D1DeviceContext5* dc, D2D1_RECT_F r, float radius, D2D1_COLOR_F fill);
void stroke_rounded(ID2D1DeviceContext5* dc, D2D1_RECT_F r, float radius, D2D1_COLOR_F stroke, float width = 1.0f);
void draw_focus_ring(ID2D1DeviceContext5* dc, D2D1_RECT_F r, float radius, const ThemePalette& p);

void draw_card(ID2D1DeviceContext5* dc, D2D1_RECT_F r, const ThemePalette& p, float radius = 8.0f);

void draw_icon_button(
    ID2D1DeviceContext5* dc,
    IconRenderer& icons,
    D2D1_RECT_F rect,
    IconId icon,
    float icon_size,
    const WidgetState& st,
    const ThemePalette& p,
    bool is_danger = false,
    bool accent_when_checked = false
);

void draw_button(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    D2D1_RECT_F rect,
    std::wstring_view label,
    ButtonVariant variant,
    const WidgetState& st,
    const ThemePalette& p
);

void draw_checkbox(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    IconRenderer& icons,
    D2D1_RECT_F rect,
    std::wstring_view label,
    const WidgetState& st,
    const ThemePalette& p
);

void draw_combobox(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    IconRenderer& icons,
    D2D1_RECT_F rect,
    std::wstring_view text,
    bool is_open,
    const WidgetState& st,
    const ThemePalette& p
);

void draw_tab_bar(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    D2D1_RECT_F rect,
    const std::vector<std::wstring_view>& labels,
    int active_index,
    int hovered_index,
    int focused_index,
    const ThemePalette& p,
    std::vector<D2D1_RECT_F>* out_tab_rects = nullptr
);

void draw_scrollbar_v(
    ID2D1DeviceContext5* dc,
    D2D1_RECT_F track_rect,
    float content_h,
    float viewport_h,
    float scroll_y,
    bool hovered,
    const ThemePalette& p,
    D2D1_RECT_F* out_thumb_rect = nullptr
);

void draw_loading_spinner(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    D2D1_POINT_2F center,
    float angle_deg,
    const ThemePalette& p
);

void draw_toast_pill(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    D2D1_RECT_F canvas_rect,
    std::wstring_view text,
    const ThemePalette& p
);

// Custom vector-antialiased -180..+180 deg slider matching FlatAngleSlider spec
void draw_angle_slider(
    ID2D1DeviceContext5* dc,
    D2D1_RECT_F rect,
    int value_deg,
    int min_deg,
    int max_deg,
    int tick_interval,
    const WidgetState& st,
    const ThemePalette& p
);

int angle_slider_x_to_value(D2D1_RECT_F rect, float x, int min_deg, int max_deg);

float measure_text_width(const RenderContext& rc, std::wstring_view text, float size_dip, DWRITE_FONT_WEIGHT weight = DWRITE_FONT_WEIGHT_NORMAL);

} // namespace fluent
} // namespace viewra::ui
