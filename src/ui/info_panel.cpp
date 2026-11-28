#include "ui/info_panel.hpp"
#include "ui/fluent_widgets.hpp"
#include "win32/win_utils.hpp"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <ctime>

using Microsoft::WRL::ComPtr;

namespace viewra::ui {
namespace {

std::wstring format_with_commas(uint64_t n) {
    std::wstring s = std::to_wstring(n);
    std::wstring out;
    int count = 0;
    for (int i = static_cast<int>(s.size()) - 1; i >= 0; --i) {
        if (count > 0 && count % 3 == 0) out.push_back(L',');
        out.push_back(s[static_cast<size_t>(i)]);
        ++count;
    }
    std::reverse(out.begin(), out.end());
    return out;
}

std::wstring format_timestamp(int64_t unix_sec) {
    std::time_t tt = static_cast<std::time_t>(unix_sec);
    std::tm tm_local{};
    if (::localtime_s(&tm_local, &tt) != 0) return L"-";
    wchar_t buf[64]{};
    std::wcsftime(buf, 64, L"%Y-%m-%d %H:%M:%S", &tm_local);
    return buf;
}

} // namespace

void InfoPanel::set_visible(bool visible) {
    visible_ = visible;
    if (!visible_) {
        close_hovered_ = false;
        close_pressed_ = false;
        clear_selection();
    }
}

void InfoPanel::set_bounds(D2D1_RECT_F rect) {
    if (std::abs((bounds_.right - bounds_.left) - (rect.right - rect.left)) > 0.5f) {
        dirty_ = true;
    }
    bounds_ = rect;
    header_rect_ = {bounds_.left + 1.0f, bounds_.top, bounds_.right, bounds_.top + 54.0f};
    close_btn_rect_ = {bounds_.right - 10.0f - 32.0f, bounds_.top + 11.0f, bounds_.right - 10.0f, bounds_.top + 43.0f};
    scroll_rect_ = {bounds_.left + 1.0f, header_rect_.bottom + 1.0f, bounds_.right, bounds_.bottom};
    clamp_scroll();
}

void InfoPanel::set_metadata(const std::optional<ImageMetadata>& meta) {
    metadata_ = meta;
    dirty_ = true;
    scroll_y_ = 0.0f;
    clear_selection();
}

void InfoPanel::clear_selection() {
    sel_row_ = -1;
    sel_anchor_ = 0;
    sel_caret_ = 0;
    selecting_text_ = false;
}

void InfoPanel::clamp_scroll() {
    const float vp_h = std::max(1.0f, scroll_rect_.bottom - scroll_rect_.top);
    const float max_scroll = std::max(0.0f, content_height_ - vp_h);
    scroll_y_ = std::clamp(scroll_y_, 0.0f, max_scroll);
}

void InfoPanel::rebuild_layout(const RenderContext& rc) {
    dirty_ = false;
    rows_.clear();

    const float text_w = std::max(80.0f, (scroll_rect_.right - scroll_rect_.left) - 32.0f);
    float y = 12.0f;

    auto val_fmt = rc.create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    if (val_fmt) val_fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK);

    if (!metadata_.has_value()) {
        LayoutRow r;
        r.kind = LayoutRow::Kind::Empty;
        r.value = L"No image loaded.";
        r.top = y;
        r.height = 24.0f;
        rows_.push_back(std::move(r));
        content_height_ = y + 36.0f;
        clamp_scroll();
        return;
    }

    auto add_section = [&](std::wstring title) {
        LayoutRow r;
        r.kind = LayoutRow::Kind::Section;
        r.key = std::move(title);
        r.top = y + 6.0f;
        r.height = 20.0f;
        y = r.top + r.height + 6.0f;
        rows_.push_back(std::move(r));
    };

    auto add_kv = [&](std::wstring k, std::wstring v) {
        LayoutRow r;
        r.kind = LayoutRow::Kind::KeyValue;
        r.key = std::move(k);
        r.value = std::move(v);
        r.top = y;
        r.val_top = y + 17.0f;
        r.val_layout = rc.create_text_layout(r.value, val_fmt.Get(), text_w, 400.0f);
        float vh = 18.0f;
        if (r.val_layout) {
            DWRITE_TEXT_METRICS tm{};
            r.val_layout->GetMetrics(&tm);
            vh = std::max(18.0f, tm.height);
        }
        r.height = 17.0f + vh + 10.0f;
        y += r.height;
        rows_.push_back(std::move(r));
    };

    const auto& m = *metadata_;
    add_section(L"FILE DETAILS");
    add_kv(L"File Name", m.file_name);
    add_kv(L"Path", m.file_path.parent_path().wstring());
    add_kv(L"File Size", win32::utf8_to_wide(format_file_size(m.file_size)) + L" (" + format_with_commas(m.file_size) + L" bytes)");
    add_kv(L"Dimensions", std::to_wstring(m.width) + L" × " + std::to_wstring(m.height) + L" px");
    std::string fmt_s = m.is_animated ? (m.image_format + " (Animated)") : m.image_format;
    add_kv(L"Format", win32::utf8_to_wide(fmt_s));
    add_kv(L"Color Mode", win32::utf8_to_wide(m.color_mode));
    add_kv(L"Modified Date", format_timestamp(m.modified_timestamp));

    LayoutRow div;
    div.kind = LayoutRow::Kind::Divider;
    div.top = y + 2.0f;
    div.height = 1.0f;
    y += 12.0f;
    rows_.push_back(std::move(div));

    add_section(L"EXIF METADATA");
    if (m.exif_info.empty()) {
        LayoutRow e;
        e.kind = LayoutRow::Kind::Empty;
        e.value = L"No EXIF metadata available.";
        e.top = y;
        e.height = 24.0f;
        y += 28.0f;
        rows_.push_back(std::move(e));
    } else {
        for (const auto& kv : m.exif_info) {
            add_kv(win32::utf8_to_wide(kv.key), win32::utf8_to_wide(kv.value));
        }
    }

    content_height_ = y + 16.0f;
    clamp_scroll();
}

void InfoPanel::paint(
    ID2D1DeviceContext5* dc,
    const RenderContext& rc,
    IconRenderer& icons,
    const ThemePalette& p
) {
    if (!visible_ || !dc) return;
    if (dirty_) rebuild_layout(rc);

    ComPtr<ID2D1SolidColorBrush> bg_b, div_b, pri_b, sec_b, acc_b, acc_txt_b;
    dc->CreateSolidColorBrush(p.surface_toolbar, &bg_b);
    dc->CreateSolidColorBrush(p.border_subtle, &div_b);
    dc->CreateSolidColorBrush(p.text_primary, &pri_b);
    dc->CreateSolidColorBrush(p.text_secondary, &sec_b);
    dc->CreateSolidColorBrush(p.accent, &acc_b);
    dc->CreateSolidColorBrush(p.accent_text, &acc_txt_b);

    FLOAT dpi_x = 96.0f, dpi_y = 96.0f;
    dc->GetDpi(&dpi_x, &dpi_y);
    const float sx = std::max(1.0f, dpi_x / 96.0f);
    const float sy = std::max(1.0f, dpi_y / 96.0f);
    const float px_x = 1.0f / sx;
    const float px_y = 1.0f / sy;
    auto snap_x = [sx](float v) noexcept { return std::round(v * sx) / sx; };
    auto snap_y = [sy](float v) noexcept { return std::round(v * sy) / sy; };

    dc->FillRectangle(bounds_, bg_b.Get());
    // Left border (exact 1 physical pixel)
    const float lx = snap_x(bounds_.left);
    dc->FillRectangle(D2D1::RectF(lx, bounds_.top, lx + px_x, bounds_.bottom), div_b.Get());

    // Header
    auto title_fmt = rc.create_text_format(15.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    if (title_fmt) {
        D2D1_RECT_F tr{snap_x(header_rect_.left + 16.0f), snap_y(header_rect_.top), snap_x(close_btn_rect_.left - 8.0f), snap_y(header_rect_.bottom)};
        dc->DrawTextW(L"Image Properties", 16, title_fmt.Get(), tr, pri_b.Get());
    }
    WidgetState close_st{.hovered = close_hovered_, .pressed = close_pressed_};
    fluent::draw_icon_button(dc, icons, close_btn_rect_, IconId::Close, 16.0f, close_st, p);

    // Header divider (exact 1 physical pixel)
    const float hy = snap_y(header_rect_.bottom);
    dc->FillRectangle(D2D1::RectF(lx + px_x, hy, bounds_.right, hy + px_y), div_b.Get());

    // Scrollable body
    dc->PushAxisAlignedClip(scroll_rect_, D2D1_ANTIALIAS_MODE_ALIASED);

    auto sec_fmt = rc.create_text_format(11.5f, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    auto key_fmt = rc.create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    auto empty_fmt = rc.create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);

    const float content_left = snap_x(scroll_rect_.left + 16.0f);
    const float content_right = snap_x(scroll_rect_.right - 16.0f);

    for (int i = 0; i < static_cast<int>(rows_.size()); ++i) {
        const auto& r = rows_[i];
        const float ry = snap_y(scroll_rect_.top + r.top - scroll_y_);
        if (ry + r.height < scroll_rect_.top || ry > scroll_rect_.bottom) continue;

        if (r.kind == LayoutRow::Kind::Section && sec_fmt) {
            dc->DrawTextW(r.key.c_str(), static_cast<UINT32>(r.key.size()), sec_fmt.Get(),
                          D2D1::RectF(content_left, ry, content_right, ry + r.height), sec_b.Get());
        } else if (r.kind == LayoutRow::Kind::Divider) {
            dc->FillRectangle(D2D1::RectF(content_left, ry, content_right, ry + px_y), div_b.Get());
        } else if (r.kind == LayoutRow::Kind::Empty && empty_fmt) {
            dc->DrawTextW(r.value.c_str(), static_cast<UINT32>(r.value.size()), empty_fmt.Get(),
                          D2D1::RectF(content_left, ry, content_right, ry + r.height), sec_b.Get());
        } else if (r.kind == LayoutRow::Kind::KeyValue) {
            if (key_fmt) {
                dc->DrawTextW(r.key.c_str(), static_cast<UINT32>(r.key.size()), key_fmt.Get(),
                              D2D1::RectF(content_left, ry, content_right, ry + 17.0f), sec_b.Get());
            }
            const float vy = snap_y(scroll_rect_.top + r.val_top - scroll_y_);
            if (r.val_layout) {
                // Draw selection highlight if this row is selected
                if (i == sel_row_ && sel_anchor_ != sel_caret_) {
                    const uint32_t s0 = std::min(sel_anchor_, sel_caret_);
                    const uint32_t s1 = std::max(sel_anchor_, sel_caret_);
                    UINT32 hit_count = 0;
                    r.val_layout->HitTestTextRange(s0, s1 - s0, content_left, vy, nullptr, 0, &hit_count);
                    if (hit_count > 0) {
                        std::vector<DWRITE_HIT_TEST_METRICS> htm(hit_count);
                        if (SUCCEEDED(r.val_layout->HitTestTextRange(s0, s1 - s0, content_left, vy, htm.data(), hit_count, &hit_count))) {
                            for (const auto& h : htm) {
                                fluent::fill_rounded(dc, D2D1::RectF(h.left, h.top, h.left + h.width, h.top + h.height), 2.0f, p.accent_subtle);
                            }
                        }
                    }
                }
                dc->DrawTextLayout(D2D1::Point2F(content_left, vy), r.val_layout.Get(), pri_b.Get());
            }
        }
    }

    const float vp_h = std::max(1.0f, scroll_rect_.bottom - scroll_rect_.top);
    fluent::draw_scrollbar_v(
        dc,
        D2D1::RectF(scroll_rect_.right - 8.0f, scroll_rect_.top, scroll_rect_.right - 2.0f, scroll_rect_.bottom),
        content_height_, vp_h, scroll_y_, scroll_hovered_ || dragging_thumb_, p, &thumb_rect_);

    dc->PopAxisAlignedClip();
}

bool InfoPanel::on_mouse_move(float x, float y, bool& need_repaint) {
    if (!visible_) return false;
    const bool in_panel = rect_contains(bounds_, x, y);

    if (dragging_thumb_) {
        const float track_h = std::max(1.0f, (scroll_rect_.bottom - scroll_rect_.top) - 4.0f);
        const float thumb_h = std::max(1.0f, thumb_rect_.bottom - thumb_rect_.top);
        const float vp_h = std::max(1.0f, scroll_rect_.bottom - scroll_rect_.top);
        const float max_scroll = std::max(0.0f, content_height_ - vp_h);
        const float frac = std::clamp((y - scroll_rect_.top - 2.0f - thumb_drag_offset_) / std::max(1.0f, track_h - thumb_h), 0.0f, 1.0f);
        scroll_y_ = frac * max_scroll;
        need_repaint = true;
        return true;
    }

    if (selecting_text_ && sel_row_ >= 0 && sel_row_ < static_cast<int>(rows_.size()) && rows_[sel_row_].val_layout) {
        const float content_left = scroll_rect_.left + 16.0f;
        const float vy = scroll_rect_.top + rows_[sel_row_].val_top - scroll_y_;
        BOOL trailing = FALSE, inside = FALSE;
        DWRITE_HIT_TEST_METRICS htm{};
        rows_[sel_row_].val_layout->HitTestPoint(x - content_left, y - vy, &trailing, &inside, &htm);
        const uint32_t next_caret = htm.textPosition + (trailing ? htm.length : 0);
        if (next_caret != sel_caret_) {
            sel_caret_ = next_caret;
            need_repaint = true;
        }
        return true;
    }

    const bool ch = rect_contains(close_btn_rect_, x, y);
    if (ch != close_hovered_) { close_hovered_ = ch; need_repaint = true; }
    const bool sh = rect_contains(thumb_rect_, x, y);
    if (sh != scroll_hovered_) { scroll_hovered_ = sh; need_repaint = true; }
    return in_panel;
}

bool InfoPanel::on_mouse_down(float x, float y, bool& need_repaint) {
    if (!visible_ || !rect_contains(bounds_, x, y)) {
        if (sel_row_ >= 0) { clear_selection(); need_repaint = true; }
        return false;
    }

    if (rect_contains(close_btn_rect_, x, y)) {
        close_pressed_ = true;
        need_repaint = true;
        return true;
    }

    if (rect_contains(thumb_rect_, x, y)) {
        dragging_thumb_ = true;
        thumb_drag_offset_ = y - thumb_rect_.top;
        need_repaint = true;
        return true;
    }

    // Clip hit-testing to scroll_rect_ so clicking the header cannot select scrolled rows behind it
    if (rect_contains(scroll_rect_, x, y)) {
        const float content_left = scroll_rect_.left + 16.0f;
        for (int i = 0; i < static_cast<int>(rows_.size()); ++i) {
            const auto& r = rows_[i];
            if (r.kind != LayoutRow::Kind::KeyValue || !r.val_layout) continue;
            const float vy = scroll_rect_.top + r.val_top - scroll_y_;
            const float bottom = scroll_rect_.top + r.top + r.height - scroll_y_;
            if (y >= vy && y <= bottom && x >= content_left && x <= scroll_rect_.right - 12.0f) {
                BOOL trailing = FALSE, inside = FALSE;
                DWRITE_HIT_TEST_METRICS htm{};
                r.val_layout->HitTestPoint(x - content_left, y - vy, &trailing, &inside, &htm);
                sel_row_ = i;
                sel_anchor_ = sel_caret_ = htm.textPosition + (trailing ? htm.length : 0);
                selecting_text_ = true;
                need_repaint = true;
                return true;
            }
        }
    }

    clear_selection();
    need_repaint = true;
    return true;
}

void InfoPanel::on_mouse_up(float x, float y, bool& close_clicked, bool& need_repaint) {
    close_clicked = false;
    if (close_pressed_) {
        close_pressed_ = false;
        close_clicked = rect_contains(close_btn_rect_, x, y);
        need_repaint = true;
    }
    if (dragging_thumb_) {
        dragging_thumb_ = false;
        scroll_hovered_ = rect_contains(thumb_rect_, x, y);
        need_repaint = true;
    }
    selecting_text_ = false;
}

void InfoPanel::cancel_drag(bool& need_repaint) {
    if (close_pressed_ || dragging_thumb_ || selecting_text_) {
        close_pressed_ = false;
        dragging_thumb_ = false;
        selecting_text_ = false;
        need_repaint = true;
    }
}

bool InfoPanel::on_mouse_wheel(int delta, bool& need_repaint) {
    if (!visible_) return false;
    const float prev = scroll_y_;
    scroll_y_ -= (static_cast<float>(delta) / 120.0f) * 44.0f;
    clamp_scroll();
    if (std::abs(scroll_y_ - prev) > 0.1f) {
        need_repaint = true;
    }
    return true;
}

void InfoPanel::on_mouse_leave(bool& need_repaint) {
    if (close_hovered_ || scroll_hovered_) {
        close_hovered_ = false;
        scroll_hovered_ = false;
        need_repaint = true;
    }
}

std::wstring InfoPanel::selected_text() const {
    if (sel_row_ < 0 || sel_row_ >= static_cast<int>(rows_.size()) || sel_anchor_ == sel_caret_) return {};
    const auto& val = rows_[sel_row_].value;
    const size_t s0 = std::min<size_t>(sel_anchor_, val.size());
    const size_t s1 = std::min<size_t>(sel_caret_, val.size());
    const size_t lo = std::min(s0, s1);
    const size_t hi = std::max(s0, s1);
    return val.substr(lo, hi - lo);
}

LPCWSTR InfoPanel::cursor_at(float x, float y) const noexcept {
    if (rect_contains(close_btn_rect_, x, y)) return IDC_HAND;
    if (rect_contains(scroll_rect_, x, y)) {
        const float content_left = scroll_rect_.left + 16.0f;
        for (const auto& r : rows_) {
            if (r.kind != LayoutRow::Kind::KeyValue) continue;
            const float vy = scroll_rect_.top + r.val_top - scroll_y_;
            const float bottom = scroll_rect_.top + r.top + r.height - scroll_y_;
            if (y >= vy && y <= bottom && x >= content_left && x <= scroll_rect_.right - 14.0f) {
                return IDC_IBEAM;
            }
        }
    }
    return IDC_ARROW;
}

} // namespace viewra::ui
