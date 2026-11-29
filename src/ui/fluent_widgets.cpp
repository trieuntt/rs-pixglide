#include "ui/fluent_widgets.hpp"

#include <wrl/client.h>

#include <algorithm>
#include <cmath>
#include <numbers>

using Microsoft::WRL::ComPtr;

namespace viewra::ui::fluent {
namespace {

ComPtr<ID2D1SolidColorBrush> make_brush(ID2D1DeviceContext5* dc, D2D1_COLOR_F c) {
    ComPtr<ID2D1SolidColorBrush> b;
    dc->CreateSolidColorBrush(c, &b);
    return b;
}

D2D1_RECT_F snap_rect_px(ID2D1DeviceContext5* dc, D2D1_RECT_F r) noexcept {
    FLOAT dpi_x = 96.0f, dpi_y = 96.0f;
    dc->GetDpi(&dpi_x, &dpi_y);
    const float sx = std::max(1.0f, dpi_x / 96.0f);
    const float sy = std::max(1.0f, dpi_y / 96.0f);
    return {
        std::round(r.left * sx) / sx,
        std::round(r.top * sy) / sy,
        std::round(r.right * sx) / sx,
        std::round(r.bottom * sy) / sy,
    };
}

} // namespace

void fill_rounded(ID2D1DeviceContext5* dc, D2D1_RECT_F r, float radius, D2D1_COLOR_F fill) {
    if (fill.a <= 0.001f) return;
    auto brush = make_brush(dc, fill);
    if (!brush) return;
    const D2D1_RECT_F sr = snap_rect_px(dc, r);
    dc->FillRoundedRectangle(D2D1::RoundedRect(sr, radius, radius), brush.Get());
}

void stroke_rounded(ID2D1DeviceContext5* dc, D2D1_RECT_F r, float radius, D2D1_COLOR_F stroke, float width) {
    if (stroke.a <= 0.001f || width <= 0.0f) return;
    auto brush = make_brush(dc, stroke);
    if (!brush) return;
    FLOAT dpi_x = 96.0f, dpi_y = 96.0f;
    dc->GetDpi(&dpi_x, &dpi_y);
    const float sx = std::max(1.0f, dpi_x / 96.0f);
    const float sy = std::max(1.0f, dpi_y / 96.0f);
    const float sw = std::max(1.0f, std::round(width * sx)) / sx;
    const float sh = std::max(1.0f, std::round(width * sy)) / sy;
    const D2D1_RECT_F sr = snap_rect_px(dc, r);
    D2D1_RECT_F inset{sr.left + sw * 0.5f, sr.top + sh * 0.5f, sr.right - sw * 0.5f, sr.bottom - sh * 0.5f};
    const float rad = std::max(0.0f, radius - sw * 0.5f);
    dc->DrawRoundedRectangle(D2D1::RoundedRect(inset, rad, rad), brush.Get(), sw);
}

void draw_focus_ring(ID2D1DeviceContext5* dc, D2D1_RECT_F r, float radius, const ThemePalette& p) {
    D2D1_RECT_F outer{r.left - 2.0f, r.top - 2.0f, r.right + 2.0f, r.bottom + 2.0f};
    stroke_rounded(dc, outer, radius + 2.0f, p.accent, 2.0f);
}

void draw_card(ID2D1DeviceContext5* dc, D2D1_RECT_F r, const ThemePalette& p, float radius) {
    fill_rounded(dc, r, radius, p.surface_card);
    stroke_rounded(dc, r, radius, p.border_subtle, 1.0f);
}

void draw_icon_button(
    ID2D1DeviceContext5* dc,
    IconRenderer& icons,
    D2D1_RECT_F rect,
    IconId icon,
    float icon_size,
    const WidgetState& st,
    const ThemePalette& p,
    bool is_danger,
    bool accent_when_checked
) {
    D2D1_COLOR_F bg{0, 0, 0, 0};
    if (!st.disabled) {
        if (is_danger) {
            if (st.pressed || st.hovered) bg = p.danger_subtle;
        } else {
            if (st.pressed) bg = p.surface_pressed;
            else if (st.checked) bg = p.accent_subtle;
            else if (st.hovered) bg = p.surface_hover;
        }
    }
    fill_rounded(dc, rect, 4.0f, bg);

    D2D1_COLOR_F ic_col = p.icon_toolbar;
    if (st.disabled) ic_col = p.text_disabled;
    else if (st.checked && accent_when_checked) ic_col = p.accent;

    const float cx = (rect.left + rect.right) * 0.5f;
    const float cy = (rect.top + rect.bottom) * 0.5f;
    const float half = icon_size * 0.5f;
    icons.draw_icon(dc, icon, D2D1::RectF(cx - half, cy - half, cx + half, cy + half), ic_col);

    if (st.focused && !st.disabled) {
        draw_focus_ring(dc, rect, 4.0f, p);
    }
}

void draw_button(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    D2D1_RECT_F rect,
    std::wstring_view label,
    ButtonVariant variant,
    const WidgetState& st,
    const ThemePalette& p
) {
    D2D1_COLOR_F bg{0, 0, 0, 0};
    D2D1_COLOR_F border{0, 0, 0, 0};
    D2D1_COLOR_F fg = p.text_primary;
    float font_size = 13.0f;
    // Windows 11 Fluent 2 uses Regular (400) for all buttons (Primary, Secondary, Danger, Chips).
    // Avoiding Medium/SemiBold inside buttons keeps 96 DPI Segoe UI strokes crisp and uncluttered.
    DWRITE_FONT_WEIGHT weight = DWRITE_FONT_WEIGHT_NORMAL;

    switch (variant) {
        case ButtonVariant::Primary:
            if (st.disabled) {
                bg = p.surface_hover;
                fg = p.text_disabled;
            } else {
                bg = st.pressed ? lerp_color(p.accent, p.surface_pressed, 0.14f)
                                : (st.hovered ? p.accent_hover : p.accent);
                fg = p.accent_text;
            }
            break;
        case ButtonVariant::Secondary:
            border = (st.hovered && !st.disabled) ? p.border_strong : p.border_subtle;
            bg = st.disabled ? p.surface_card
                             : (st.pressed ? p.control_pressed
                                           : (st.hovered ? p.control_hover : p.control_bg));
            fg = st.disabled ? p.text_disabled : p.text_primary;
            break;
        case ButtonVariant::Danger:
            bg = st.pressed ? lerp_color(p.danger, p.surface_pressed, 0.16f)
                            : (st.hovered ? p.danger_hover : p.danger);
            fg = p.danger_text;
            break;
        case ButtonVariant::ZoomPill:
            font_size = 12.0f;
            if (st.disabled) {
                fg = p.text_disabled;
            } else {
                if (st.pressed) bg = p.surface_pressed;
                else if (st.hovered) bg = p.surface_hover;
                fg = p.text_primary;
            }
            break;
        case ButtonVariant::PresetChip:
            font_size = 12.0f;
            if (st.checked) {
                bg = p.accent_subtle;
                border = p.accent;
                fg = p.accent;
            } else if (st.pressed) {
                bg = p.control_pressed;
                border = p.border_strong;
                fg = p.text_primary;
            } else if (st.hovered) {
                bg = p.control_hover;
                border = p.border_strong;
                fg = p.text_primary;
            } else {
                bg = p.control_bg;
                border = p.border_subtle;
                fg = p.text_secondary;
            }
            break;
    }

    fill_rounded(dc, rect, 4.0f, bg);
    if (border.a > 0.001f) {
        stroke_rounded(dc, rect, 4.0f, border, 1.0f);
    }

    auto fmt = rc.create_text_format(font_size, weight, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    auto brush = make_brush(dc, fg);
    if (fmt && brush) {
        dc->DrawTextW(label.data(), static_cast<UINT32>(label.size()), fmt.Get(), rect, brush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    if (st.focused && !st.disabled) {
        draw_focus_ring(dc, rect, 4.0f, p);
    }
}

void draw_checkbox(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    IconRenderer& icons,
    D2D1_RECT_F rect,
    std::wstring_view label,
    const WidgetState& st,
    const ThemePalette& p
) {
    const float cy = (rect.top + rect.bottom) * 0.5f;
    const float box_sz = 18.0f;
    D2D1_RECT_F box = label.empty()
                          ? D2D1::RectF((rect.left + rect.right - box_sz) * 0.5f, cy - box_sz * 0.5f,
                                        (rect.left + rect.right + box_sz) * 0.5f, cy + box_sz * 0.5f)
                          : D2D1::RectF(rect.left, cy - box_sz * 0.5f, rect.left + box_sz, cy + box_sz * 0.5f);

    if (st.checked) {
        D2D1_COLOR_F fill = st.hovered ? p.accent_hover : p.accent;
        fill_rounded(dc, box, 4.0f, fill);
        icons.draw_icon(dc, IconId::Check, D2D1::RectF(box.left + 1.0f, box.top + 1.0f, box.right - 1.0f, box.bottom - 1.0f), p.accent_text);
    } else {
        fill_rounded(dc, box, 4.0f, p.surface_panel);
        stroke_rounded(dc, box, 4.0f, st.hovered ? p.accent : p.border_strong, 1.0f);
    }

    if (!label.empty()) {
        D2D1_RECT_F text_rect{box.right + 8.0f, rect.top, rect.right, rect.bottom};
        auto fmt = rc.create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        auto brush = make_brush(dc, st.disabled ? p.text_disabled : p.text_primary);
        if (fmt && brush) {
            dc->DrawTextW(label.data(), static_cast<UINT32>(label.size()), fmt.Get(), text_rect, brush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    if (st.focused && !st.disabled) {
        draw_focus_ring(dc, label.empty() ? box : rect, 4.0f, p);
    }
}

void draw_combobox(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    IconRenderer& icons,
    D2D1_RECT_F rect,
    std::wstring_view text,
    bool is_open,
    const WidgetState& st,
    const ThemePalette& p
) {
    D2D1_COLOR_F bg = (is_open || st.pressed) ? p.control_pressed : (st.hovered ? p.control_hover : p.control_bg);
    D2D1_COLOR_F border = (is_open || st.focused) ? p.accent : (st.hovered ? p.border_strong : p.border_subtle);
    fill_rounded(dc, rect, 4.0f, bg);
    stroke_rounded(dc, rect, 4.0f, border, 1.0f);

    D2D1_RECT_F text_rect{rect.left + 10.0f, rect.top, rect.right - 28.0f, rect.bottom};
    auto fmt = rc.create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    auto brush = make_brush(dc, p.text_primary);
    if (fmt && brush) {
        dc->DrawTextW(text.data(), static_cast<UINT32>(text.size()), fmt.Get(), text_rect, brush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    const float cy = (rect.top + rect.bottom) * 0.5f;
    const float cx = rect.right - 14.0f;
    icons.draw_icon(dc, IconId::ChevronDown, D2D1::RectF(cx - 8.0f, cy - 8.0f, cx + 8.0f, cy + 8.0f), p.icon_toolbar);

    if (st.focused && !is_open) {
        draw_focus_ring(dc, rect, 4.0f, p);
    }
}

void draw_tab_bar(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    D2D1_RECT_F rect,
    const std::vector<std::wstring_view>& labels,
    int active_index,
    int hovered_index,
    int focused_index,
    const ThemePalette& p,
    std::vector<D2D1_RECT_F>* out_tab_rects
) {
    if (out_tab_rects) out_tab_rects->clear();
    float x = rect.left;
    for (int i = 0; i < static_cast<int>(labels.size()); ++i) {
        const bool selected = (i == active_index);
        const bool hovered = (i == hovered_index);
        const float tw = measure_text_width(rc, labels[i], 14.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 28.0f;
        D2D1_RECT_F tr{x, rect.top, x + tw, rect.bottom};
        if (out_tab_rects) out_tab_rects->push_back(tr);

        if (hovered && !selected) {
            fill_rounded(dc, tr, 4.0f, p.surface_hover);
        }

        auto fmt = rc.create_text_format(
            14.0f,
            selected ? DWRITE_FONT_WEIGHT_SEMI_BOLD : DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        D2D1_COLOR_F fg = selected ? p.text_primary : (hovered ? p.text_primary : p.text_secondary);
        auto brush = make_brush(dc, fg);
        if (fmt && brush) {
            dc->DrawTextW(labels[i].data(), static_cast<UINT32>(labels[i].size()), fmt.Get(), tr, brush.Get());
        }

        if (selected) {
            fill_rounded(dc, D2D1::RectF(tr.left + 10.0f, tr.bottom - 3.0f, tr.right - 10.0f, tr.bottom), 1.5f, p.accent);
        }
        if (i == focused_index) {
            draw_focus_ring(dc, tr, 4.0f, p);
        }
        x += tw + 4.0f;
    }
}

void draw_scrollbar_v(
    ID2D1DeviceContext5* dc,
    D2D1_RECT_F track_rect,
    float content_h,
    float viewport_h,
    float scroll_y,
    bool hovered,
    const ThemePalette& p,
    D2D1_RECT_F* out_thumb_rect
) {
    if (out_thumb_rect) *out_thumb_rect = {};
    if (content_h <= viewport_h + 1.0f || viewport_h <= 1.0f) return;

    const float track_h = std::max(1.0f, (track_rect.bottom - track_rect.top) - 4.0f);
    const float thumb_h = std::max(28.0f, track_h * (viewport_h / content_h));
    const float max_scroll = std::max(1.0f, content_h - viewport_h);
    const float frac = std::clamp(scroll_y / max_scroll, 0.0f, 1.0f);
    const float ty = track_rect.top + 2.0f + frac * std::max(0.0f, track_h - thumb_h);

    D2D1_RECT_F thumb{track_rect.right - 6.0f, ty, track_rect.right, ty + thumb_h};
    if (out_thumb_rect) *out_thumb_rect = thumb;
    fill_rounded(dc, thumb, 3.0f, hovered ? p.scrollbar_handle_hover : p.scrollbar_handle);
}

void draw_loading_spinner(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    D2D1_POINT_2F center,
    float angle_deg,
    const ThemePalette& p
) {
    // 44x44 badge matching LoadingSpinner in 02-layout-and-windows.md (uses cached geometry + stroke style)
    auto brush = make_brush(dc, p.surface_toolbar);
    if (!brush) return;

    D2D1_COLOR_F bg = p.surface_toolbar;
    bg.a = 235.0f / 255.0f;
    brush->SetColor(bg);
    D2D1_ELLIPSE badge = D2D1::Ellipse(center, 21.0f, 21.0f);
    dc->FillEllipse(badge, brush.Get());

    brush->SetColor(p.border_subtle);
    dc->DrawEllipse(badge, brush.Get(), 1.0f);

    D2D1_COLOR_F track_col = p.border_strong;
    track_col.a = 115.0f / 255.0f;
    brush->SetColor(track_col);
    dc->DrawEllipse(D2D1::Ellipse(center, 12.0f, 12.0f), brush.Get(), 2.6f);

    if (auto* arc = rc.spinner_arc_geometry()) {
        D2D1_MATRIX_3X2_F prev{};
        dc->GetTransform(&prev);
        dc->SetTransform(
            D2D1::Matrix3x2F::Rotation(angle_deg) *
            D2D1::Matrix3x2F::Translation(center.x, center.y) *
            prev);
        brush->SetColor(p.accent);
        dc->DrawGeometry(arc, brush.Get(), 2.6f, rc.round_stroke_style());
        dc->SetTransform(prev);
    }
}

void draw_toast_pill(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    D2D1_RECT_F canvas_rect,
    std::wstring_view text,
    const ThemePalette& p
) {
    if (text.empty()) return;
    auto fmt = rc.create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    if (!fmt) return;
    const float max_w = std::max(120.0f, (canvas_rect.right - canvas_rect.left) - 48.0f);
    auto layout = rc.create_text_layout(text, fmt.Get(), max_w, 80.0f);
    if (!layout) return;

    DWRITE_TEXT_METRICS tm{};
    layout->GetMetrics(&tm);
    const float pill_w = std::min(max_w + 32.0f, tm.width + 32.0f);
    const float pill_h = tm.height + 14.0f;
    const float x = std::max(canvas_rect.left + 12.0f, (canvas_rect.left + canvas_rect.right - pill_w) * 0.5f);
    const float y = canvas_rect.top + 14.0f;
    D2D1_RECT_F pill{x, y, x + pill_w, y + pill_h};

    fill_rounded(dc, pill, 8.0f, p.toast_bg);
    stroke_rounded(dc, pill, 8.0f, p.border_subtle, 1.0f);

    auto fg = make_brush(dc, p.text_primary);
    if (fg) {
        dc->DrawTextW(text.data(), static_cast<UINT32>(text.size()), fmt.Get(), pill, fg.Get());
    }
}

void draw_angle_slider(
    ID2D1DeviceContext5* dc,
    D2D1_RECT_F rect,
    int value_deg,
    int min_deg,
    int max_deg,
    int tick_interval,
    const WidgetState& st,
    const ThemePalette& p
) {
    constexpr float kPadX = 10.0f;
    const float cy = (rect.top + rect.bottom) * 0.5f;
    const float x0 = rect.left + kPadX;
    const float x1 = std::max(x0 + 1.0f, rect.right - kPadX);
    const float span = static_cast<float>(std::max(1, max_deg - min_deg));
    auto val_to_x = [&](int v) {
        float frac = std::clamp(static_cast<float>(v - min_deg) / span, 0.0f, 1.0f);
        return x0 + frac * (x1 - x0);
    };

    // 1. Precision dial ticks (-180..+180 every 45 deg, prominent 0 deg center tick)
    if (tick_interval > 0) {
        auto tick_b = make_brush(dc, p.border_strong);
        auto zero_b = make_brush(dc, p.text_secondary);
        for (int tv = min_deg; tv <= max_deg; tv += tick_interval) {
            const float tx = val_to_x(tv);
            const bool is_zero = (tv == 0);
            const float half_h = is_zero ? 6.0f : 3.8f;
            auto* b = is_zero ? zero_b.Get() : tick_b.Get();
            if (b) {
                dc->DrawLine(D2D1::Point2F(tx, cy - half_h), D2D1::Point2F(tx, cy + half_h), b, is_zero ? 1.5f : 1.0f);
            }
        }
    }

    // 2. Groove track (4px tall, pill-rounded)
    fill_rounded(dc, D2D1::RectF(x0, cy - 2.0f, x1, cy + 2.0f), 2.0f, p.border_strong);

    // 3. Active accent fill from 0 deg to current value
    const float x_zero = val_to_x(0);
    const float x_val = val_to_x(value_deg);
    if (std::abs(x_val - x_zero) > 0.5f) {
        fill_rounded(dc, D2D1::RectF(std::min(x_zero, x_val), cy - 2.0f, std::max(x_zero, x_val), cy + 2.0f), 2.0f, p.accent);
    }

    // 4. Circular thumb (7.5px rest, 8.5px hover/drag, 1.8px surface_panel rim)
    const float r = (st.hovered || st.pressed) ? 8.5f : 7.5f;
    auto thumb_b = make_brush(dc, (st.hovered || st.pressed) ? p.accent_hover : p.accent);
    auto rim_b = make_brush(dc, p.surface_panel);
    D2D1_ELLIPSE thumb = D2D1::Ellipse(D2D1::Point2F(x_val, cy), r, r);
    if (thumb_b) dc->FillEllipse(thumb, thumb_b.Get());
    if (rim_b) dc->DrawEllipse(thumb, rim_b.Get(), 1.8f);

    if (st.focused) {
        draw_focus_ring(dc, rect, 4.0f, p);
    }
}

int angle_slider_x_to_value(D2D1_RECT_F rect, float x, int min_deg, int max_deg) {
    constexpr float kPadX = 10.0f;
    const float track_w = std::max(1.0f, (rect.right - rect.left) - 2.0f * kPadX);
    const float frac = std::clamp((x - (rect.left + kPadX)) / track_w, 0.0f, 1.0f);
    const float raw = static_cast<float>(min_deg) + frac * static_cast<float>(max_deg - min_deg);
    return std::clamp(static_cast<int>(std::lround(raw)), min_deg, max_deg);
}

float measure_text_width(const RenderContext& rc, std::wstring_view text, float size_dip, DWRITE_FONT_WEIGHT weight) {
    auto fmt = rc.create_text_format(size_dip, weight);
    if (!fmt) return static_cast<float>(text.size()) * size_dip * 0.55f;
    auto layout = rc.create_text_layout(text, fmt.Get(), 4000.0f, 100.0f);
    if (!layout) return static_cast<float>(text.size()) * size_dip * 0.55f;
    DWRITE_TEXT_METRICS tm{};
    layout->GetMetrics(&tm);
    return tm.widthIncludingTrailingWhitespace;
}

} // namespace viewra::ui::fluent
