#include "ui/edit_dialogs.hpp"
#include "core/image_ops.hpp"
#include "ui/fluent_widgets.hpp"
#include "ui/icons.hpp"
#include "ui/layered_popup.hpp"

#include <windowsx.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>
#include <string>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace viewra::ui {
namespace {

constexpr wchar_t kResizeClass[] = L"ViewraResizeDialog";
constexpr wchar_t kCropClass[] = L"ViewraCropDialog";
constexpr wchar_t kTransformClass[] = L"ViewraTransformDialog";

void center_dialog(HWND hwnd, HWND owner, int px_w, int px_h) {
    RECT ref{};
    if (owner && ::IsWindow(owner)) ::GetWindowRect(owner, &ref);
    else ::SystemParametersInfoW(SPI_GETWORKAREA, 0, &ref, 0);
    HMONITOR mon = ::MonitorFromRect(&ref, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    ::GetMonitorInfoW(mon, &mi);
    int x = std::clamp<int>((ref.left + ref.right - px_w) / 2, mi.rcWork.left + 8, std::max<int>(mi.rcWork.left + 8, mi.rcWork.right - px_w - 8));
    int y = std::clamp<int>((ref.top + ref.bottom - px_h) / 2, mi.rcWork.top + 8, std::max<int>(mi.rcWork.top + 8, mi.rcWork.bottom - px_h - 8));
    ::SetWindowPos(hwnd, nullptr, x, y, px_w, px_h, SWP_NOZORDER | SWP_NOACTIVATE);
}

void show_disabled_apply_tooltip(
    HWND hwnd,
    FluentToolTip& tip,
    const D2D1_RECT_F& btn_rect,
    float scale,
    const std::wstring& reason,
    const ThemePalette& pal
) {
    if (reason.empty()) return;
    POINT tl{static_cast<LONG>(std::lround(btn_rect.left * scale)), static_cast<LONG>(std::lround(btn_rect.top * scale))};
    POINT br{static_cast<LONG>(std::lround(btn_rect.right * scale)), static_cast<LONG>(std::lround(btn_rect.bottom * scale))};
    ::ClientToScreen(hwnd, &tl);
    ::ClientToScreen(hwnd, &br);
    tip.show_for_rect(hwnd, reason, {tl.x, tl.y, br.x, br.y}, pal);
}

// ============================================================================
// 1. ResizeDialog (3 pure Direct2D Fluent numeric inputs + 6 preset chips)
// ============================================================================

constexpr UINT_PTR kTimerResizeCaret = 1;

void copy_text_to_clipboard(HWND hwnd, const std::wstring& s) {
    if (s.empty() || !::OpenClipboard(hwnd)) return;
    ::EmptyClipboard();
    const size_t bytes = (s.size() + 1) * sizeof(wchar_t);
    HGLOBAL mem = ::GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (mem) {
        if (void* ptr = ::GlobalLock(mem)) {
            std::memcpy(ptr, s.c_str(), bytes);
            ::GlobalUnlock(mem);
            if (!::SetClipboardData(CF_UNICODETEXT, mem)) {
                ::GlobalFree(mem);
            }
        } else {
            ::GlobalFree(mem);
        }
    }
    ::CloseClipboard();
}

std::wstring paste_digits_from_clipboard(HWND hwnd) {
    std::wstring out;
    if (!::OpenClipboard(hwnd)) return out;
    HANDLE h = ::GetClipboardData(CF_UNICODETEXT);
    if (h) {
        if (const wchar_t* src = static_cast<const wchar_t*>(::GlobalLock(h))) {
            for (size_t i = 0; src[i] != L'\0' && out.size() < 6; ++i) {
                if (src[i] >= L'0' && src[i] <= L'9') out.push_back(src[i]);
            }
            ::GlobalUnlock(h);
        }
    }
    ::CloseClipboard();
    return out;
}

struct NumericField {
    std::wstring text;
    uint32_t anchor = 0;
    uint32_t caret = 0;

    void set_text(std::wstring s, bool select_all = false) {
        text = std::move(s);
        const uint32_t n = static_cast<uint32_t>(text.size());
        anchor = select_all ? 0u : n;
        caret = n;
    }

    void select_all() {
        anchor = 0;
        caret = static_cast<uint32_t>(text.size());
    }

    bool has_selection() const noexcept { return anchor != caret; }
    uint32_t sel_lo() const noexcept { return std::min(anchor, caret); }
    uint32_t sel_hi() const noexcept { return std::max(anchor, caret); }

    std::wstring selected_text() const {
        const uint32_t lo = std::min<uint32_t>(sel_lo(), static_cast<uint32_t>(text.size()));
        const uint32_t hi = std::min<uint32_t>(sel_hi(), static_cast<uint32_t>(text.size()));
        return text.substr(lo, hi - lo);
    }

    bool replace_selection(std::wstring_view ins, size_t max_len = 5) {
        const uint32_t lo = std::min<uint32_t>(sel_lo(), static_cast<uint32_t>(text.size()));
        const uint32_t hi = std::min<uint32_t>(sel_hi(), static_cast<uint32_t>(text.size()));
        const size_t base_len = text.size() - (hi - lo);
        if (base_len >= max_len && !ins.empty()) return false;
        const size_t take = std::min(ins.size(), max_len - base_len);
        std::wstring next;
        next.reserve(base_len + take);
        next.append(text, 0, lo);
        next.append(ins.substr(0, take));
        next.append(text, hi, std::wstring::npos);
        const bool changed = (next != text);
        text = std::move(next);
        anchor = caret = lo + static_cast<uint32_t>(take);
        return changed;
    }
};

struct ResizeState {
    RenderContext* rc = nullptr;
    ThemeManager* theme_mgr = nullptr;
    WindowRenderTarget rt;
    IconRenderer icons;
    std::unique_ptr<FluentToolTip> tooltip;
    HWND hwnd = nullptr;

    // 0 = Width, 1 = Height, 2 = Scale (%)
    std::array<NumericField, 3> fields{};
    int focused_field = 0;
    int dragging_field = -1;
    bool caret_visible = true;

    int orig_w = 1;
    int orig_h = 1;
    double aspect = 1.0;
    int cur_w = 1;
    int cur_h = 1;
    int cur_pct = 100;
    bool lock_aspect = true;
    bool allow_overwrite = true;
    std::wstring disabled_reason;

    static constexpr std::array<int, 6> kPresets = {25, 50, 75, 100, 150, 200};
    std::array<D2D1_RECT_F, 6> chip_rects{};
    std::array<D2D1_RECT_F, 3> field_rects{};
    D2D1_RECT_F lock_cb{};
    D2D1_RECT_F btn_cancel{}, btn_save_as{}, btn_apply{};

    int hover_field = -1;
    int hover_chip = -1;
    bool hover_lock = false;
    int hover_btn = -1; // 0=cancel, 1=save_as, 2=apply
    bool hover_disabled_apply = false;
    bool tracking_leave = false;
    LPCWSTR cursor = IDC_ARROW;
    EditSaveMode mode = EditSaveMode::Cancelled;
    bool done = false;

    void reset_caret_blink() {
        caret_visible = true;
        if (hwnd) {
            ::SetTimer(hwnd, kTimerResizeCaret, 530, nullptr);
        }
    }

    void compute_layout_rects() {
        if (!rt.valid()) return;
        const float w = static_cast<float>(rt.pixel_width) * 96.0f / rt.dpi;
        const float h = static_cast<float>(rt.pixel_height) * 96.0f / rt.dpi;
        D2D1_RECT_F card{18.0f, 44.0f, w - 18.0f, h - 56.0f};
        const float lx = card.left + 14.0f;
        const float ix = lx + 92.0f;
        const float ir = card.right - 14.0f;
        float y = card.top + 12.0f;

        field_rects[0] = {ix, y, ir, y + 30.0f};
        y += 38.0f;
        field_rects[1] = {ix, y, ir, y + 30.0f};
        y += 38.0f;
        lock_cb = {lx, y, ir, y + 24.0f};
        y += 32.0f;
        field_rects[2] = {ix, y, ir, y + 30.0f};
        y += 38.0f;

        const float chip_gap = 6.0f;
        const float chip_w = ((ir - lx) - chip_gap * 5.0f) / 6.0f;
        for (int i = 0; i < 6; ++i) {
            float cx = lx + i * (chip_w + chip_gap);
            chip_rects[i] = {cx, y + 4.0f, cx + chip_w, y + 30.0f};
        }

        const float by = h - 14.0f - 30.0f;
        btn_apply = {w - 18.0f - 104.0f, by, w - 18.0f, by + 30.0f};
        btn_save_as = {btn_apply.left - 8.0f - 88.0f, by, btn_apply.left - 8.0f, by + 30.0f};
        btn_cancel = {btn_save_as.left - 8.0f - 74.0f, by, btn_save_as.left - 8.0f, by + 30.0f};
    }

    int parse_field_int(int idx, int min_v, int max_v, int fallback) const {
        const auto& s = fields[static_cast<size_t>(idx)].text;
        if (s.empty()) return fallback;
        try {
            return std::clamp(std::stoi(s), min_v, max_v);
        } catch (...) {
            return fallback;
        }
    }

    void sync_all_fields_clamped(bool preserve_focus_selection = false) {
        const auto sync_one = [&](int idx, int val) {
            std::wstring s = std::to_wstring(val);
            auto& f = fields[static_cast<size_t>(idx)];
            if (f.text != s) {
                f.set_text(std::move(s), preserve_focus_selection && idx == focused_field);
            }
        };
        sync_one(0, cur_w);
        sync_one(1, cur_h);
        sync_one(2, cur_pct);
    }

    void focus_field(int idx, bool select_all) {
        if (idx == focused_field) {
            if (select_all && idx >= 0 && idx < 3) fields[static_cast<size_t>(idx)].select_all();
            reset_caret_blink();
            if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
            return;
        }
        // Clamp previously edited field before leaving it
        if (focused_field >= 0 && focused_field < 3) {
            sync_all_fields_clamped();
        }
        focused_field = idx;
        if (focused_field >= 0 && focused_field < 3) {
            if (select_all) fields[static_cast<size_t>(focused_field)].select_all();
            reset_caret_blink();
        }
        if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
    }

    void on_width_edited() {
        if (fields[0].text.empty()) {
            if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
            return;
        }
        cur_w = parse_field_int(0, 1, 16384, cur_w);
        if (lock_aspect) {
            cur_h = std::clamp(static_cast<int>(std::lround(cur_w / aspect)), 1, 16384);
            fields[1].set_text(std::to_wstring(cur_h));
        }
        cur_pct = std::clamp(static_cast<int>(std::lround((static_cast<double>(cur_w) / orig_w) * 100.0)), 1, 1000);
        fields[2].set_text(std::to_wstring(cur_pct));
        if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
    }

    void on_height_edited() {
        if (fields[1].text.empty()) {
            if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
            return;
        }
        cur_h = parse_field_int(1, 1, 16384, cur_h);
        if (lock_aspect) {
            cur_w = std::clamp(static_cast<int>(std::lround(cur_h * aspect)), 1, 16384);
            fields[0].set_text(std::to_wstring(cur_w));
        }
        cur_pct = std::clamp(static_cast<int>(std::lround((static_cast<double>(cur_h) / orig_h) * 100.0)), 1, 1000);
        fields[2].set_text(std::to_wstring(cur_pct));
        if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
    }

    void on_pct_edited(int forced_pct = -1) {
        if (forced_pct <= 0 && fields[2].text.empty()) {
            if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
            return;
        }
        cur_pct = (forced_pct > 0) ? std::clamp(forced_pct, 1, 1000) : parse_field_int(2, 1, 1000, cur_pct);
        if (forced_pct > 0) {
            fields[2].set_text(std::to_wstring(cur_pct), focused_field == 2);
        }
        double factor = static_cast<double>(cur_pct) / 100.0;
        cur_w = std::clamp(static_cast<int>(std::lround(orig_w * factor)), 1, 16384);
        cur_h = std::clamp(static_cast<int>(std::lround(orig_h * factor)), 1, 16384);
        fields[0].set_text(std::to_wstring(cur_w));
        fields[1].set_text(std::to_wstring(cur_h));
        if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
    }

    void notify_active_field_changed() {
        if (focused_field == 0) on_width_edited();
        else if (focused_field == 1) on_height_edited();
        else if (focused_field == 2) on_pct_edited();
    }

    uint32_t hit_test_field_caret(int idx, float x) const {
        if (idx < 0 || idx >= 3 || !rc) return 0;
        const auto& f = fields[static_cast<size_t>(idx)];
        const auto& box = field_rects[static_cast<size_t>(idx)];
        auto fmt = rc->create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        const float text_left = box.left + 10.0f;
        const float text_w = std::max(10.0f, (box.right - box.left) - 20.0f);
        auto layout = rc->create_text_layout(f.text, fmt.Get(), text_w, box.bottom - box.top);
        if (!layout) return static_cast<uint32_t>(f.text.size());
        BOOL trailing = FALSE, inside = FALSE;
        DWRITE_HIT_TEST_METRICS htm{};
        layout->HitTestPoint(x - text_left, (box.bottom - box.top) * 0.5f, &trailing, &inside, &htm);
        return std::min<uint32_t>(static_cast<uint32_t>(f.text.size()), htm.textPosition + (trailing ? htm.length : 0));
    }

    void recover_target() {
        if (!hwnd || !::IsWindow(hwnd)) return;
        icons.clear();
        if (tooltip) tooltip->release_gpu_resources();
        rt.reset();
        if (rc->recover_device_lost(rt.device_generation)) {
            RECT cr{};
            ::GetClientRect(hwnd, &cr);
            rc->create_window_target(hwnd, cr.right, cr.bottom, static_cast<float>(::GetDpiForWindow(hwnd)), rt);
            ::InvalidateRect(hwnd, nullptr, FALSE);
        }
    }

    void paint() {
        if (!rt.valid()) {
            recover_target();
            return;
        }
        compute_layout_rects();
        const auto& p = theme_mgr->palette();
        const float w = static_cast<float>(rt.pixel_width) * 96.0f / rt.dpi;
        const float h = static_cast<float>(rt.pixel_height) * 96.0f / rt.dpi;

        rt.dc->BeginDraw();
        rt.dc->Clear(p.surface_panel);

        ComPtr<ID2D1SolidColorBrush> sec_b, pri_b, acc_b, sel_b;
        rt.dc->CreateSolidColorBrush(p.text_secondary, &sec_b);
        rt.dc->CreateSolidColorBrush(p.text_primary, &pri_b);
        rt.dc->CreateSolidColorBrush(p.accent, &acc_b);
        D2D1_COLOR_F sel_col = p.accent;
        sel_col.a = p.is_dark ? 0.38f : 0.24f;
        rt.dc->CreateSolidColorBrush(sel_col, &sel_b);

        auto lbl_fmt = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        auto val_fmt = rc->create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

        std::wstring meta = L"Original size: " + std::to_wstring(orig_w) + L" × " + std::to_wstring(orig_h) + L" px";
        rt.dc->DrawTextW(meta.c_str(), static_cast<UINT32>(meta.size()), lbl_fmt.Get(),
                         D2D1::RectF(18.0f, 14.0f, w - 18.0f, 34.0f), sec_b.Get());

        D2D1_RECT_F card{18.0f, 44.0f, w - 18.0f, h - 56.0f};
        fluent::draw_card(rt.dc.Get(), card, p, 8.0f);

        const float lx = card.left + 14.0f;
        const float ix = lx + 92.0f;
        const bool wnd_active = (::GetActiveWindow() == hwnd) || (::GetFocus() == hwnd);

        auto draw_input_row = [&](const wchar_t* label, int idx) {
            const auto& box = field_rects[static_cast<size_t>(idx)];
            const auto& f = fields[static_cast<size_t>(idx)];
            const bool focused = (focused_field == idx);
            const bool hovered = (hover_field == idx);

            rt.dc->DrawTextW(label, static_cast<UINT32>(wcslen(label)), lbl_fmt.Get(),
                             D2D1::RectF(lx, box.top, ix - 8.0f, box.bottom), sec_b.Get());

            const D2D1_COLOR_F bg = focused ? p.input_focus : (hovered ? p.input_hover : p.input_bg);
            const D2D1_COLOR_F border = focused ? p.accent : (hovered ? p.border_strong : p.border_subtle);
            fluent::fill_rounded(rt.dc.Get(), box, 4.0f, bg);
            fluent::stroke_rounded(rt.dc.Get(), box, 4.0f, border, 1.0f);

            const float text_left = box.left + 10.0f;
            const float text_w = std::max(10.0f, (box.right - box.left) - 20.0f);
            const float box_h = box.bottom - box.top;

            rt.dc->PushAxisAlignedClip(D2D1::RectF(box.left + 2.0f, box.top + 2.0f, box.right - 2.0f, box.bottom - 2.0f),
                                       D2D1_ANTIALIAS_MODE_ALIASED);

            auto layout = rc->create_text_layout(f.text, val_fmt.Get(), text_w, box_h);
            if (layout) {
                if (focused && f.has_selection()) {
                    const uint32_t s0 = f.sel_lo();
                    const uint32_t s1 = f.sel_hi();
                    UINT32 hit_count = 0;
                    layout->HitTestTextRange(s0, s1 - s0, text_left, box.top, nullptr, 0, &hit_count);
                    if (hit_count > 0) {
                        std::vector<DWRITE_HIT_TEST_METRICS> htm(hit_count);
                        if (SUCCEEDED(layout->HitTestTextRange(s0, s1 - s0, text_left, box.top, htm.data(), hit_count, &hit_count))) {
                            for (const auto& m : htm) {
                                fluent::fill_rounded(rt.dc.Get(),
                                                     D2D1::RectF(m.left, m.top + 1.0f, m.left + m.width, m.top + m.height - 1.0f),
                                                     2.0f, sel_col);
                            }
                        }
                    }
                }
                rt.dc->DrawTextLayout(D2D1::Point2F(text_left, box.top), layout.Get(), pri_b.Get());

                if (focused && wnd_active && caret_visible) {
                    FLOAT cx = 0.0f, cy = 0.0f;
                    DWRITE_HIT_TEST_METRICS cm{};
                    const uint32_t pos = std::min<uint32_t>(f.caret, static_cast<uint32_t>(f.text.size()));
                    layout->HitTestTextPosition(pos, FALSE, &cx, &cy, &cm);
                    const float caret_x = std::clamp(text_left + cx, text_left, box.right - 6.0f);
                    const float caret_top = box.top + 6.0f;
                    const float caret_bot = box.bottom - 6.0f;
                    rt.dc->DrawLine({caret_x, caret_top}, {caret_x, caret_bot}, pri_b.Get(), 1.5f);
                }
            }
            rt.dc->PopAxisAlignedClip();
        };

        draw_input_row(L"Width (px)", 0);
        draw_input_row(L"Height (px)", 1);

        fluent::draw_checkbox(rt.dc.Get(), *rc, icons, lock_cb, L"Lock aspect ratio",
                              {.hovered = hover_lock, .checked = lock_aspect}, p);

        draw_input_row(L"Scale (%)", 2);

        for (int i = 0; i < 6; ++i) {
            std::wstring txt = std::to_wstring(kPresets[i]) + L"%";
            fluent::draw_button(rt.dc.Get(), *rc, chip_rects[i], txt, ButtonVariant::PresetChip,
                                {.hovered = (hover_chip == i), .checked = (cur_pct == kPresets[i])}, p);
        }

        fluent::draw_button(rt.dc.Get(), *rc, btn_cancel, L"Cancel", ButtonVariant::Secondary, {.hovered = (hover_btn == 0)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_save_as, L"Save As...",
                            allow_overwrite ? ButtonVariant::Secondary : ButtonVariant::Primary,
                            {.hovered = (hover_btn == 1)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_apply, L"Apply & Save", ButtonVariant::Primary,
                            {.hovered = (hover_btn == 2), .disabled = !allow_overwrite}, p);

        HRESULT hr = rt.dc->EndDraw();
        if (hr == D2DERR_RECREATE_TARGET) {
            recover_target();
        } else {
            hr = rc->present(rt, false);
            if (hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
                recover_target();
            }
        }
    }
};

LRESULT CALLBACK resize_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* st = reinterpret_cast<ResizeState*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (!st) return ::DefWindowProcW(hwnd, msg, wp, lp);

    const float scale = (st->rt.dpi > 0.0f ? st->rt.dpi : 96.0f) / 96.0f;
    switch (msg) {
        case WM_SETCURSOR:
            if (LOWORD(lp) == HTCLIENT) {
                ::SetCursor(::LoadCursorW(nullptr, st->cursor));
                return TRUE;
            }
            break;
        case WM_CAPTURECHANGED:
        case WM_CANCELMODE:
            if (st->dragging_field != -1) {
                st->dragging_field = -1;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_TIMER:
            if (wp == kTimerResizeCaret) {
                st->caret_visible = !st->caret_visible;
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            break;
        case WM_ACTIVATE:
            st->caret_visible = (LOWORD(wp) != WA_INACTIVE);
            ::InvalidateRect(hwnd, nullptr, FALSE);
            return 0;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            ::BeginPaint(hwnd, &ps);
            st->paint();
            ::EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_ERASEBKGND:
            return 1;
        case WM_DPICHANGED: {
            const float new_dpi = static_cast<float>(HIWORD(wp));
            auto* sug = reinterpret_cast<RECT*>(lp);
            ::SetWindowPos(hwnd, nullptr, sug->left, sug->top, sug->right - sug->left, sug->bottom - sug->top,
                           SWP_NOZORDER | SWP_NOACTIVATE);
            RECT cr{};
            ::GetClientRect(hwnd, &cr);
            st->icons.clear();
            if (!st->rc->resize_window_target(st->rt, cr.right, cr.bottom, new_dpi)) {
                st->recover_target();
            } else {
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        }
        case WM_MOUSEMOVE: {
            if (!st->tracking_leave) {
                TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
                ::TrackMouseEvent(&tme);
                st->tracking_leave = true;
            }
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;

            if (st->dragging_field >= 0 && st->dragging_field < 3) {
                auto& f = st->fields[static_cast<size_t>(st->dragging_field)];
                uint32_t next_caret = st->hit_test_field_caret(st->dragging_field, x);
                if (next_caret != f.caret) {
                    f.caret = next_caret;
                    st->reset_caret_blink();
                    ::InvalidateRect(hwnd, nullptr, FALSE);
                }
                st->cursor = IDC_IBEAM;
                ::SetCursor(::LoadCursorW(nullptr, IDC_IBEAM));
                return 0;
            }

            int nf = -1;
            for (int i = 0; i < 3; ++i) {
                if (rect_contains(st->field_rects[static_cast<size_t>(i)], x, y)) { nf = i; break; }
            }
            int nc = -1;
            for (int i = 0; i < 6; ++i) { if (rect_contains(st->chip_rects[i], x, y)) { nc = i; break; } }
            bool nl = rect_contains(st->lock_cb, x, y);
            int nb = -1;
            if (rect_contains(st->btn_cancel, x, y)) nb = 0;
            else if (rect_contains(st->btn_save_as, x, y)) nb = 1;
            else if (st->allow_overwrite && rect_contains(st->btn_apply, x, y)) nb = 2;

            bool ndis = !st->allow_overwrite && rect_contains(st->btn_apply, x, y);
            if (ndis != st->hover_disabled_apply) {
                st->hover_disabled_apply = ndis;
                if (st->tooltip) {
                    if (ndis) show_disabled_apply_tooltip(hwnd, *st->tooltip, st->btn_apply, scale, st->disabled_reason, st->theme_mgr->palette());
                    else st->tooltip->hide();
                }
            }

            if (nf != st->hover_field || nc != st->hover_chip || nl != st->hover_lock || nb != st->hover_btn) {
                st->hover_field = nf; st->hover_chip = nc; st->hover_lock = nl; st->hover_btn = nb;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            st->cursor = (nc >= 0 || nl || nb >= 0) ? IDC_HAND : (nf >= 0 ? IDC_IBEAM : IDC_ARROW);
            ::SetCursor(::LoadCursorW(nullptr, st->cursor));
            return 0;
        }
        case WM_MOUSELEAVE:
            st->tracking_leave = false;
            if (st->hover_disabled_apply) {
                st->hover_disabled_apply = false;
                if (st->tooltip) st->tooltip->hide();
            }
            if (st->hover_field != -1 || st->hover_chip != -1 || st->hover_lock || st->hover_btn != -1) {
                st->hover_field = -1; st->hover_chip = -1; st->hover_lock = false; st->hover_btn = -1;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_LBUTTONDBLCLK: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            for (int i = 0; i < 3; ++i) {
                if (rect_contains(st->field_rects[static_cast<size_t>(i)], x, y)) {
                    st->focus_field(i, /*select_all=*/true);
                    return 0;
                }
            }
            return 0;
        }
        case WM_LBUTTONDOWN: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            ::SetFocus(hwnd);
            for (int i = 0; i < 3; ++i) {
                if (rect_contains(st->field_rects[static_cast<size_t>(i)], x, y)) {
                    st->focus_field(i, /*select_all=*/false);
                    auto& f = st->fields[static_cast<size_t>(i)];
                    const uint32_t pos = st->hit_test_field_caret(i, x);
                    if ((::GetKeyState(VK_SHIFT) & 0x8000) == 0) {
                        f.anchor = pos;
                    }
                    f.caret = pos;
                    st->dragging_field = i;
                    st->reset_caret_blink();
                    ::SetCapture(hwnd);
                    ::InvalidateRect(hwnd, nullptr, FALSE);
                    return 0;
                }
            }
            return 0;
        }
        case WM_LBUTTONUP: {
            if (st->dragging_field != -1) {
                st->dragging_field = -1;
                if (::GetCapture() == hwnd) ::ReleaseCapture();
                return 0;
            }
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            for (int i = 0; i < 6; ++i) {
                if (rect_contains(st->chip_rects[i], x, y)) {
                    st->on_pct_edited(ResizeState::kPresets[i]);
                    return 0;
                }
            }
            if (rect_contains(st->lock_cb, x, y)) {
                st->sync_all_fields_clamped();
                st->lock_aspect = !st->lock_aspect;
                if (st->lock_aspect) st->on_width_edited();
                else ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (rect_contains(st->btn_cancel, x, y)) { st->mode = EditSaveMode::Cancelled; st->done = true; return 0; }
            if (rect_contains(st->btn_save_as, x, y)) { st->sync_all_fields_clamped(); st->mode = EditSaveMode::SaveAs; st->done = true; return 0; }
            if (st->allow_overwrite && rect_contains(st->btn_apply, x, y)) { st->sync_all_fields_clamped(); st->mode = EditSaveMode::Overwrite; st->done = true; return 0; }
            return 0;
        }
        case WM_CHAR: {
            if (st->focused_field < 0 || st->focused_field >= 3) return 0;
            const wchar_t ch = static_cast<wchar_t>(wp);
            if (ch >= L'0' && ch <= L'9') {
                auto& f = st->fields[static_cast<size_t>(st->focused_field)];
                const size_t max_digits = (st->focused_field == 2) ? 4u : 5u;
                wchar_t buf[2] = {ch, L'\0'};
                if (f.replace_selection(std::wstring_view(buf, 1), max_digits)) {
                    st->notify_active_field_changed();
                }
                st->reset_caret_blink();
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        }
        case WM_KEYDOWN: {
            const bool ctrl = (::GetKeyState(VK_CONTROL) & 0x8000) != 0;
            const bool shift = (::GetKeyState(VK_SHIFT) & 0x8000) != 0;

            if (wp == VK_ESCAPE) {
                st->mode = EditSaveMode::Cancelled;
                st->done = true;
                return 0;
            }
            if (wp == VK_RETURN) {
                st->sync_all_fields_clamped();
                st->mode = st->allow_overwrite ? EditSaveMode::Overwrite : EditSaveMode::SaveAs;
                st->done = true;
                return 0;
            }
            if (wp == VK_TAB) {
                int next = (st->focused_field < 0) ? 0 : ((st->focused_field + (shift ? 2 : 1)) % 3);
                st->focus_field(next, /*select_all=*/true);
                return 0;
            }
            if (st->focused_field < 0 || st->focused_field >= 3) return 0;
            auto& f = st->fields[static_cast<size_t>(st->focused_field)];
            const uint32_t len = static_cast<uint32_t>(f.text.size());

            if (ctrl) {
                if (wp == 'A') {
                    f.select_all();
                    st->reset_caret_blink();
                    ::InvalidateRect(hwnd, nullptr, FALSE);
                    return 0;
                }
                if (wp == 'C') {
                    copy_text_to_clipboard(hwnd, f.has_selection() ? f.selected_text() : f.text);
                    return 0;
                }
                if (wp == 'X') {
                    if (f.has_selection()) {
                        copy_text_to_clipboard(hwnd, f.selected_text());
                        f.replace_selection(L"");
                        st->notify_active_field_changed();
                        st->reset_caret_blink();
                        ::InvalidateRect(hwnd, nullptr, FALSE);
                    }
                    return 0;
                }
                if (wp == 'V') {
                    std::wstring digits = paste_digits_from_clipboard(hwnd);
                    if (!digits.empty()) {
                        const size_t max_digits = (st->focused_field == 2) ? 4u : 5u;
                        f.replace_selection(digits, max_digits);
                        st->notify_active_field_changed();
                        st->reset_caret_blink();
                        ::InvalidateRect(hwnd, nullptr, FALSE);
                    }
                    return 0;
                }
                return 0;
            }

            if (wp == VK_BACK) {
                if (f.has_selection()) {
                    f.replace_selection(L"");
                } else if (f.caret > 0) {
                    f.text.erase(f.caret - 1, 1);
                    f.anchor = --f.caret;
                }
                st->notify_active_field_changed();
                st->reset_caret_blink();
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (wp == VK_DELETE) {
                if (f.has_selection()) {
                    f.replace_selection(L"");
                } else if (f.caret < len) {
                    f.text.erase(f.caret, 1);
                }
                st->notify_active_field_changed();
                st->reset_caret_blink();
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (wp == VK_LEFT) {
                if (!shift && f.has_selection()) {
                    f.caret = f.anchor = f.sel_lo();
                } else {
                    if (f.caret > 0) --f.caret;
                    if (!shift) f.anchor = f.caret;
                }
                st->reset_caret_blink();
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (wp == VK_RIGHT) {
                if (!shift && f.has_selection()) {
                    f.caret = f.anchor = f.sel_hi();
                } else {
                    if (f.caret < len) ++f.caret;
                    if (!shift) f.anchor = f.caret;
                }
                st->reset_caret_blink();
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (wp == VK_HOME) {
                f.caret = 0;
                if (!shift) f.anchor = 0;
                st->reset_caret_blink();
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (wp == VK_END) {
                f.caret = len;
                if (!shift) f.anchor = len;
                st->reset_caret_blink();
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (wp == VK_UP || wp == VK_DOWN) {
                const int step = (wp == VK_UP) ? 1 : -1;
                if (st->focused_field == 0) {
                    st->cur_w = std::clamp(st->parse_field_int(0, 1, 16384, st->cur_w) + step, 1, 16384);
                    f.set_text(std::to_wstring(st->cur_w));
                    st->on_width_edited();
                } else if (st->focused_field == 1) {
                    st->cur_h = std::clamp(st->parse_field_int(1, 1, 16384, st->cur_h) + step, 1, 16384);
                    f.set_text(std::to_wstring(st->cur_h));
                    st->on_height_edited();
                } else if (st->focused_field == 2) {
                    const int np = std::clamp(st->parse_field_int(2, 1, 1000, st->cur_pct) + step, 1, 1000);
                    st->on_pct_edited(np);
                }
                st->reset_caret_blink();
                return 0;
            }
            return 0;
        }
        case WM_CLOSE:
            st->mode = EditSaveMode::Cancelled;
            st->done = true;
            return 0;
    }
    return ::DefWindowProcW(hwnd, msg, wp, lp);
}

// ============================================================================
// 2. CropDialog (GPU CropCanvas + 8 handles + 11 aspect ratio presets)
// ============================================================================

struct CropState {
    RenderContext* rc = nullptr;
    ThemeManager* theme_mgr = nullptr;
    WindowRenderTarget rt;
    ComPtr<ID2D1Bitmap1> preview_bmp;
    std::function<ComPtr<ID2D1Bitmap1>()> rebuild_preview;
    std::unique_ptr<FluentToolTip> tooltip;
    HWND hwnd = nullptr;

    int orig_w = 1;
    int orig_h = 1;
    bool allow_overwrite = true;
    std::wstring disabled_reason;

    double crop_l = 0.0, crop_t = 0.0, crop_r = 1.0, crop_b = 1.0;
    double locked_ratio = 0.0; // <=0 means Free
    int active_preset = 0;

    struct RatioDef { const wchar_t* label; double ratio; };
    std::vector<RatioDef> presets;
    std::vector<D2D1_RECT_F> chip_rects;

    D2D1_RECT_F canvas_rect{};
    D2D1_RECT_F btn_reset{}, btn_cancel{}, btn_save_as{}, btn_apply{};

    int hover_chip = -1;
    int hover_btn = -1; // 0=reset, 1=cancel, 2=save_as, 3=apply
    bool hover_disabled_apply = false;
    bool tracking_leave = false;
    LPCWSTR cursor = IDC_ARROW;

    std::string drag_mode;
    double drag_start_ix = 0.0, drag_start_iy = 0.0;
    double drag_sl = 0.0, drag_st = 0.0, drag_sr = 0.0, drag_sb = 0.0;

    EditSaveMode mode = EditSaveMode::Cancelled;
    bool done = false;

    D2D1_RECT_F display_rect() const {
        const float pad = 12.0f;
        const float aw = std::max(1.0f, (canvas_rect.right - canvas_rect.left) - 2.0f * pad);
        const float ah = std::max(1.0f, (canvas_rect.bottom - canvas_rect.top) - 2.0f * pad);
        const float s = std::min(aw / static_cast<float>(orig_w), ah / static_cast<float>(orig_h));
        const float dw = orig_w * s;
        const float dh = orig_h * s;
        const float ox = (canvas_rect.left + canvas_rect.right - dw) * 0.5f;
        const float oy = (canvas_rect.top + canvas_rect.bottom - dh) * 0.5f;
        return {ox, oy, ox + dw, oy + dh};
    }

    D2D1_RECT_F crop_widget_rect() const {
        auto d = display_rect();
        const float sx = (d.right - d.left) / static_cast<float>(orig_w);
        const float sy = (d.bottom - d.top) / static_cast<float>(orig_h);
        return {
            d.left + static_cast<float>(crop_l) * sx,
            d.top + static_cast<float>(crop_t) * sy,
            d.left + static_cast<float>(crop_r) * sx,
            d.top + static_cast<float>(crop_b) * sy,
        };
    }

    std::pair<double, double> widget_to_img(float x, float y) const {
        auto d = display_rect();
        double ix = ((x - d.left) / std::max(1.0f, d.right - d.left)) * orig_w;
        double iy = ((y - d.top) / std::max(1.0f, d.bottom - d.top)) * orig_h;
        return {std::clamp(ix, 0.0, static_cast<double>(orig_w)), std::clamp(iy, 0.0, static_cast<double>(orig_h))};
    }

    std::string hit_test(float x, float y) const {
        if (!rect_contains(canvas_rect, x, y)) return {};
        auto wr = crop_widget_rect();
        const float cx = (wr.left + wr.right) * 0.5f;
        const float cy = (wr.top + wr.bottom) * 0.5f;
        const std::pair<const char*, D2D1_POINT_2F> handles[8] = {
            {"tl", {wr.left, wr.top}}, {"tr", {wr.right, wr.top}},
            {"bl", {wr.left, wr.bottom}}, {"br", {wr.right, wr.bottom}},
            {"t", {cx, wr.top}}, {"b", {cx, wr.bottom}},
            {"l", {wr.left, cy}}, {"r", {wr.right, cy}},
        };
        for (const auto& [name, pt] : handles) {
            if (std::abs(x - pt.x) <= 9.0f && std::abs(y - pt.y) <= 9.0f) return name;
        }
        if (rect_contains(wr, x, y)) return "move";
        return "draw";
    }

    void fit_ratio_in_bounds(double ratio) {
        if (ratio <= 0.0) return;
        double bw = static_cast<double>(orig_w);
        double bh = static_cast<double>(orig_h);
        double nw = bw, nh = bh;
        if (bw / bh > ratio) { nh = bh; nw = nh * ratio; }
        else { nw = bw; nh = nw / ratio; }
        crop_l = (bw - nw) * 0.5;
        crop_t = (bh - nh) * 0.5;
        crop_r = crop_l + nw;
        crop_b = crop_t + nh;
    }

    void select_preset(int idx) {
        if (idx < 0 || idx >= static_cast<int>(presets.size())) return;
        active_preset = idx;
        locked_ratio = presets[idx].ratio;
        if (locked_ratio > 0.0) fit_ratio_in_bounds(locked_ratio);
        if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
    }

    void reset_crop() {
        active_preset = 0;
        locked_ratio = 0.0;
        crop_l = 0.0; crop_t = 0.0;
        crop_r = static_cast<double>(orig_w);
        crop_b = static_cast<double>(orig_h);
        if (hwnd) ::InvalidateRect(hwnd, nullptr, FALSE);
    }

    void pixel_rect(int& x, int& y, int& w, int& h) const {
        x = std::clamp(static_cast<int>(std::lround(crop_l)), 0, orig_w - 1);
        y = std::clamp(static_cast<int>(std::lround(crop_t)), 0, orig_h - 1);
        int r = std::clamp(static_cast<int>(std::lround(crop_r)), x + 1, orig_w);
        int b = std::clamp(static_cast<int>(std::lround(crop_b)), y + 1, orig_h);
        w = r - x;
        h = b - y;
    }

    void recover_target() {
        if (!hwnd || !::IsWindow(hwnd)) return;
        preview_bmp.Reset();
        if (tooltip) tooltip->release_gpu_resources();
        rt.reset();
        if (rc->recover_device_lost(rt.device_generation)) {
            RECT cr{};
            ::GetClientRect(hwnd, &cr);
            if (rc->create_window_target(hwnd, cr.right, cr.bottom, static_cast<float>(::GetDpiForWindow(hwnd)), rt)) {
                if (rebuild_preview) preview_bmp = rebuild_preview();
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
        }
    }

    void paint() {
        if (!rt.valid()) {
            recover_target();
            return;
        }
        const auto& p = theme_mgr->palette();
        const float w = static_cast<float>(rt.pixel_width) * 96.0f / rt.dpi;
        const float h = static_cast<float>(rt.pixel_height) * 96.0f / rt.dpi;

        rt.dc->BeginDraw();
        rt.dc->Clear(p.surface_panel);

        const float footer_h = 30.0f;
        const float card_h = 44.0f;
        canvas_rect = {18.0f, 14.0f, w - 18.0f, std::max(234.0f, h - 14.0f - footer_h - 10.0f - card_h - 10.0f)};

        fluent::fill_rounded(rt.dc.Get(), canvas_rect, 8.0f, p.canvas_bg);
        rt.dc->PushAxisAlignedClip(canvas_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        auto disp = display_rect();
        if (preview_bmp) {
            rt.dc->DrawBitmap(preview_bmp.Get(), &disp, 1.0f, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
        }

        auto cw = crop_widget_rect();
        ComPtr<ID2D1SolidColorBrush> scrim, dark_line, light_line, acc_b, white_b;
        rt.dc->CreateSolidColorBrush(D2D1::ColorF(0, 0, 0, 145.0f / 255.0f), &scrim);
        rt.dc->CreateSolidColorBrush(D2D1::ColorF(0, 0, 0, 85.0f / 255.0f), &dark_line);
        rt.dc->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 125.0f / 255.0f), &light_line);
        rt.dc->CreateSolidColorBrush(p.accent, &acc_b);
        rt.dc->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 1), &white_b);

        rt.dc->FillRectangle(D2D1::RectF(disp.left, disp.top, disp.right, cw.top), scrim.Get());
        rt.dc->FillRectangle(D2D1::RectF(disp.left, cw.bottom, disp.right, disp.bottom), scrim.Get());
        rt.dc->FillRectangle(D2D1::RectF(disp.left, cw.top, cw.left, cw.bottom), scrim.Get());
        rt.dc->FillRectangle(D2D1::RectF(cw.right, cw.top, disp.right, cw.bottom), scrim.Get());

        if ((cw.right - cw.left) >= 36.0f && (cw.bottom - cw.top) >= 36.0f) {
            for (int pass = 0; pass < 2; ++pass) {
                auto* b = (pass == 0) ? dark_line.Get() : light_line.Get();
                const float sw = (pass == 0) ? 1.8f : 1.0f;
                for (float f : {1.0f / 3.0f, 2.0f / 3.0f}) {
                    float gx = cw.left + (cw.right - cw.left) * f;
                    float gy = cw.top + (cw.bottom - cw.top) * f;
                    rt.dc->DrawLine({gx, cw.top}, {gx, cw.bottom}, b, sw);
                    rt.dc->DrawLine({cw.left, gy}, {cw.right, gy}, b, sw);
                }
            }
        }

        rt.dc->DrawRectangle(cw, acc_b.Get(), 1.8f);
        const float cx = (cw.left + cw.right) * 0.5f;
        const float cy = (cw.top + cw.bottom) * 0.5f;
        const D2D1_POINT_2F pts[8] = {
            {cw.left, cw.top}, {cw.right, cw.top}, {cw.left, cw.bottom}, {cw.right, cw.bottom},
            {cx, cw.top}, {cx, cw.bottom}, {cw.left, cy}, {cw.right, cy},
        };
        for (const auto& pt : pts) {
            D2D1_RECT_F hr{pt.x - 4.0f, pt.y - 4.0f, pt.x + 4.0f, pt.y + 4.0f};
            rt.dc->FillRectangle(hr, white_b.Get());
            rt.dc->DrawRectangle(hr, acc_b.Get(), 1.5f);
        }

        rt.dc->PopAxisAlignedClip();
        fluent::stroke_rounded(rt.dc.Get(), canvas_rect, 8.0f, p.border_subtle, 1.0f);

        // 2. Bottom Aspect Ratio Card (adaptive chip padding so all 11 presets fit cleanly at 700 DIP)
        D2D1_RECT_F card{18.0f, canvas_rect.bottom + 10.0f, w - 18.0f, canvas_rect.bottom + 10.0f + card_h};
        fluent::draw_card(rt.dc.Get(), card, p, 8.0f);

        ComPtr<ID2D1SolidColorBrush> sec_b, div_b;
        rt.dc->CreateSolidColorBrush(p.text_secondary, &sec_b);
        rt.dc->CreateSolidColorBrush(p.border_subtle, &div_b);
        auto key_fmt = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        rt.dc->DrawTextW(L"Aspect Ratio", 12, key_fmt.Get(), D2D1::RectF(card.left + 12.0f, card.top, card.left + 90.0f, card.bottom), sec_b.Get());

        const float avail_chips_w = std::max(100.0f, (card.right - 8.0f) - (card.left + 94.0f));
        float total_label_w = 0.0f;
        std::vector<float> label_ws(presets.size(), 0.0f);
        for (size_t i = 0; i < presets.size(); ++i) {
            label_ws[i] = fluent::measure_text_width(*rc, presets[i].label, 12.0f, DWRITE_FONT_WEIGHT_NORMAL);
            total_label_w += label_ws[i];
        }
        const float chip_gap = (avail_chips_w < 610.0f) ? 3.0f : 5.0f;
        const float max_extra = std::max(8.0f, (avail_chips_w - total_label_w - chip_gap * static_cast<float>(presets.size() - 1)) / static_cast<float>(presets.size()));
        const float chip_pad = std::min(20.0f, max_extra);

        chip_rects.assign(presets.size(), D2D1_RECT_F{});
        float rx = card.left + 94.0f;
        const float cy_card = (card.top + card.bottom) * 0.5f;
        for (int i = 0; i < static_cast<int>(presets.size()); ++i) {
            float bw = label_ws[i] + chip_pad;
            D2D1_RECT_F r{rx, cy_card - 13.0f, rx + bw, cy_card + 13.0f};
            if (r.right <= card.right - 6.0f) {
                chip_rects[i] = r;
                fluent::draw_button(rt.dc.Get(), *rc, r, presets[i].label, ButtonVariant::PresetChip,
                                    {.hovered = (hover_chip == i), .checked = (active_preset == i)}, p);
            }
            rx += bw + chip_gap;
        }

        // 3. Footer row
        const float by = h - 14.0f - footer_h;
        int px = 0, py = 0, pw = orig_w, ph = orig_h;
        pixel_rect(px, py, pw, ph);
        const bool modified = (px != 0 || py != 0 || pw != orig_w || ph != orig_h);
        std::wstring dims = L"Output: " + std::to_wstring(pw) + L" × " + std::to_wstring(ph) + L" px";
        auto dims_fmt = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL,
                                               DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        rt.dc->DrawTextW(dims.c_str(), static_cast<UINT32>(dims.size()), dims_fmt.Get(),
                         D2D1::RectF(18.0f, by, 300.0f, by + footer_h), modified ? acc_b.Get() : sec_b.Get());

        btn_apply = {w - 18.0f - 104.0f, by, w - 18.0f, by + footer_h};
        btn_save_as = {btn_apply.left - 8.0f - 88.0f, by, btn_apply.left - 8.0f, by + footer_h};
        btn_cancel = {btn_save_as.left - 8.0f - 74.0f, by, btn_save_as.left - 8.0f, by + footer_h};
        const float sep_x = btn_cancel.left - 8.0f;
        rt.dc->FillRectangle(D2D1::RectF(sep_x - 1.0f, by + 6.0f, sep_x, by + 24.0f), div_b.Get());
        btn_reset = {sep_x - 9.0f - 68.0f, by, sep_x - 9.0f, by + footer_h};

        fluent::draw_button(rt.dc.Get(), *rc, btn_reset, L"Reset", ButtonVariant::Secondary, {.hovered = (hover_btn == 0)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_cancel, L"Cancel", ButtonVariant::Secondary, {.hovered = (hover_btn == 1)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_save_as, L"Save As...",
                            allow_overwrite ? ButtonVariant::Secondary : ButtonVariant::Primary, {.hovered = (hover_btn == 2)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_apply, L"Apply & Save", ButtonVariant::Primary,
                            {.hovered = (hover_btn == 3), .disabled = !allow_overwrite}, p);

        HRESULT hr = rt.dc->EndDraw();
        if (hr == D2DERR_RECREATE_TARGET) {
            recover_target();
        } else {
            hr = rc->present(rt, false);
            if (hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
                recover_target();
            }
        }
    }
};

LRESULT CALLBACK crop_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* st = reinterpret_cast<CropState*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (!st) return ::DefWindowProcW(hwnd, msg, wp, lp);

    const float scale = (st->rt.dpi > 0.0f ? st->rt.dpi : 96.0f) / 96.0f;
    switch (msg) {
        case WM_SETCURSOR:
            if (LOWORD(lp) == HTCLIENT) {
                ::SetCursor(::LoadCursorW(nullptr, st->cursor));
                return TRUE;
            }
            break;
        case WM_CAPTURECHANGED:
        case WM_CANCELMODE:
            if (!st->drag_mode.empty()) {
                st->drag_mode.clear();
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            ::BeginPaint(hwnd, &ps);
            st->paint();
            ::EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_ERASEBKGND: return 1;
        case WM_GETMINMAXINFO: {
            const UINT wdpi = ::GetDpiForWindow(hwnd);
            const float mscale = static_cast<float>(wdpi > 0 ? wdpi : 96u) / 96.0f;
            auto* mmi = reinterpret_cast<MINMAXINFO*>(lp);
            mmi->ptMinTrackSize.x = static_cast<LONG>(std::lround(700.0f * mscale));
            mmi->ptMinTrackSize.y = static_cast<LONG>(std::lround(460.0f * mscale));
            return 0;
        }
        case WM_SIZE: {
            UINT w = LOWORD(lp), h = HIWORD(lp);
            if (w > 0 && h > 0) {
                if (!st->rc->resize_window_target(st->rt, w, h, static_cast<float>(::GetDpiForWindow(hwnd)))) {
                    st->recover_target();
                } else {
                    ::InvalidateRect(hwnd, nullptr, FALSE);
                }
            }
            return 0;
        }
        case WM_DPICHANGED: {
            const float new_dpi = static_cast<float>(HIWORD(wp));
            auto* sug = reinterpret_cast<RECT*>(lp);
            ::SetWindowPos(hwnd, nullptr, sug->left, sug->top, sug->right - sug->left, sug->bottom - sug->top,
                           SWP_NOZORDER | SWP_NOACTIVATE);
            RECT cr{};
            ::GetClientRect(hwnd, &cr);
            if (!st->rc->resize_window_target(st->rt, cr.right, cr.bottom, new_dpi)) {
                st->recover_target();
            } else {
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        }
        case WM_LBUTTONDOWN: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            std::string hit = st->hit_test(x, y);
            if (!hit.empty()) {
                st->drag_mode = hit;
                auto [ix, iy] = st->widget_to_img(x, y);
                st->drag_start_ix = ix;
                st->drag_start_iy = iy;
                st->drag_sl = st->crop_l; st->drag_st = st->crop_t;
                st->drag_sr = st->crop_r; st->drag_sb = st->crop_b;
                ::SetCapture(hwnd);
                return 0;
            }
            return 0;
        }
        case WM_MOUSEMOVE: {
            if (!st->tracking_leave) {
                TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
                ::TrackMouseEvent(&tme);
                st->tracking_leave = true;
            }
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;

            if (!st->drag_mode.empty()) {
                auto [cx, cy] = st->widget_to_img(x, y);
                const double dx = cx - st->drag_start_ix;
                const double dy = cy - st->drag_start_iy;
                const double mw = std::min(4.0, static_cast<double>(st->orig_w));
                const double mh = std::min(4.0, static_cast<double>(st->orig_h));
                const double ow = static_cast<double>(st->orig_w);
                const double oh = static_cast<double>(st->orig_h);

                if (st->drag_mode == "move") {
                    const double rw = st->drag_sr - st->drag_sl;
                    const double rh = st->drag_sb - st->drag_st;
                    st->crop_l = std::clamp(st->drag_sl + dx, 0.0, std::max(0.0, ow - rw));
                    st->crop_t = std::clamp(st->drag_st + dy, 0.0, std::max(0.0, oh - rh));
                    st->crop_r = st->crop_l + rw;
                    st->crop_b = st->crop_t + rh;
                } else if (st->drag_mode == "draw") {
                    double ax = std::clamp(st->drag_start_ix, 0.0, ow);
                    double ay = std::clamp(st->drag_start_iy, 0.0, oh);
                    if (st->locked_ratio > 0.0) {
                        double ratio = st->locked_ratio;
                        double sx = (cx >= ax) ? 1.0 : -1.0;
                        double sy = (cy >= ay) ? 1.0 : -1.0;
                        double maxw = (sx > 0) ? (ow - ax) : ax;
                        double maxh = (sy > 0) ? (oh - ay) : ay;
                        // Single-step maximum feasible box preserving exact ratio inside [0, ow] x [0, oh]
                        double lim_w = std::min(maxw, maxh * ratio);
                        double w = std::max(mw, std::abs(cx - ax));
                        double h = w / ratio;
                        if (std::abs(cy - ay) > h) { h = std::max(mh, std::abs(cy - ay)); w = h * ratio; }
                        w = std::min(w, lim_w);
                        h = w / ratio;
                        if (w >= 1.0 && h >= 1.0) {
                            st->crop_l = std::clamp((sx > 0) ? ax : (ax - w), 0.0, std::max(0.0, ow - w));
                            st->crop_t = std::clamp((sy > 0) ? ay : (ay - h), 0.0, std::max(0.0, oh - h));
                            st->crop_r = std::min(ow, st->crop_l + w);
                            st->crop_b = std::min(oh, st->crop_t + h);
                        }
                    } else {
                        double l = std::min(ax, cx);
                        double r = std::max(ax, cx);
                        double t = std::min(ay, cy);
                        double b = std::max(ay, cy);
                        if (r - l < mw) {
                            if (l + mw <= ow) r = l + mw;
                            else { r = ow; l = std::max(0.0, ow - mw); }
                        }
                        if (b - t < mh) {
                            if (t + mh <= oh) b = t + mh;
                            else { b = oh; t = std::max(0.0, oh - mh); }
                        }
                        st->crop_l = std::clamp(l, 0.0, ow);
                        st->crop_r = std::clamp(r, 0.0, ow);
                        st->crop_t = std::clamp(t, 0.0, oh);
                        st->crop_b = std::clamp(b, 0.0, oh);
                    }
                } else {
                    double l = st->drag_sl, t = st->drag_st, r = st->drag_sr, b = st->drag_sb;
                    if (st->drag_mode.find('l') != std::string::npos) l = std::clamp(l + dx, 0.0, r - mw);
                    if (st->drag_mode.find('r') != std::string::npos) r = std::clamp(r + dx, l + mw, ow);
                    if (st->drag_mode.find('t') != std::string::npos) t = std::clamp(t + dy, 0.0, b - mh);
                    if (st->drag_mode.find('b') != std::string::npos) b = std::clamp(b + dy, t + mh, oh);

                    if (st->locked_ratio > 0.0) {
                        double ratio = st->locked_ratio;
                        double w = std::max(mw, r - l), h = std::max(mh, b - t);
                        if (st->drag_mode == "t" || st->drag_mode == "b") {
                            w = std::min(h * ratio, ow); h = w / ratio;
                            double midx = (st->drag_sl + st->drag_sr) * 0.5;
                            l = std::clamp(midx - w * 0.5, 0.0, std::max(0.0, ow - w)); r = l + w;
                            if (st->drag_mode == "t") t = std::max(0.0, b - h); else b = std::min(oh, t + h);
                        } else if (st->drag_mode == "l" || st->drag_mode == "r") {
                            h = std::min(w / ratio, oh); w = h * ratio;
                            double midy = (st->drag_st + st->drag_sb) * 0.5;
                            t = std::clamp(midy - h * 0.5, 0.0, std::max(0.0, oh - h)); b = t + h;
                            if (st->drag_mode == "l") l = std::max(0.0, r - w); else r = std::min(ow, l + w);
                        } else {
                            if (w / h > ratio) h = w / ratio; else w = h * ratio;
                            bool left_edge = st->drag_mode.find('l') != std::string::npos;
                            bool top_edge = st->drag_mode.find('t') != std::string::npos;
                            double ax = left_edge ? st->drag_sr : st->drag_sl;
                            double ay = top_edge ? st->drag_sb : st->drag_st;
                            double maxw = left_edge ? ax : (ow - ax);
                            double maxh = top_edge ? ay : (oh - ay);
                            double lim_w = std::min(maxw, maxh * ratio);
                            w = std::min(w, lim_w);
                            h = w / ratio;
                            l = std::clamp(left_edge ? (ax - w) : ax, 0.0, ow);
                            r = std::clamp(left_edge ? ax : (ax + w), 0.0, ow);
                            t = std::clamp(top_edge ? (ay - h) : ay, 0.0, oh);
                            b = std::clamp(top_edge ? ay : (ay + h), 0.0, oh);
                        }
                    }
                    st->crop_l = l; st->crop_t = t; st->crop_r = r; st->crop_b = b;
                }
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }

            std::string hit = st->hit_test(x, y);
            if (!hit.empty()) {
                LPCWSTR cur = IDC_CROSS;
                if (hit == "tl" || hit == "br") cur = IDC_SIZENWSE;
                else if (hit == "tr" || hit == "bl") cur = IDC_SIZENESW;
                else if (hit == "l" || hit == "r") cur = IDC_SIZEWE;
                else if (hit == "t" || hit == "b") cur = IDC_SIZENS;
                else if (hit == "move") cur = IDC_SIZEALL;
                st->cursor = cur;
                ::SetCursor(::LoadCursorW(nullptr, cur));
                return 0;
            }

            int nc = -1;
            for (int i = 0; i < static_cast<int>(st->chip_rects.size()); ++i) {
                if (st->chip_rects[i].right > st->chip_rects[i].left && rect_contains(st->chip_rects[i], x, y)) { nc = i; break; }
            }
            int nb = -1;
            if (rect_contains(st->btn_reset, x, y)) nb = 0;
            else if (rect_contains(st->btn_cancel, x, y)) nb = 1;
            else if (rect_contains(st->btn_save_as, x, y)) nb = 2;
            else if (st->allow_overwrite && rect_contains(st->btn_apply, x, y)) nb = 3;

            bool ndis = !st->allow_overwrite && rect_contains(st->btn_apply, x, y);
            if (ndis != st->hover_disabled_apply) {
                st->hover_disabled_apply = ndis;
                if (st->tooltip) {
                    if (ndis) show_disabled_apply_tooltip(hwnd, *st->tooltip, st->btn_apply, scale, st->disabled_reason, st->theme_mgr->palette());
                    else st->tooltip->hide();
                }
            }

            if (nc != st->hover_chip || nb != st->hover_btn) {
                st->hover_chip = nc; st->hover_btn = nb;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            st->cursor = (nc >= 0 || nb >= 0) ? IDC_HAND : IDC_ARROW;
            ::SetCursor(::LoadCursorW(nullptr, st->cursor));
            return 0;
        }
        case WM_MOUSELEAVE:
            st->tracking_leave = false;
            if (st->hover_disabled_apply) {
                st->hover_disabled_apply = false;
                if (st->tooltip) st->tooltip->hide();
            }
            if (st->hover_chip != -1 || st->hover_btn != -1) {
                st->hover_chip = -1; st->hover_btn = -1;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_LBUTTONUP: {
            if (!st->drag_mode.empty()) {
                st->drag_mode.clear();
                if (::GetCapture() == hwnd) ::ReleaseCapture();
                return 0;
            }
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            for (int i = 0; i < static_cast<int>(st->chip_rects.size()); ++i) {
                if (st->chip_rects[i].right > st->chip_rects[i].left && rect_contains(st->chip_rects[i], x, y)) {
                    st->select_preset(i);
                    return 0;
                }
            }
            if (rect_contains(st->btn_reset, x, y)) { st->reset_crop(); return 0; }
            if (rect_contains(st->btn_cancel, x, y)) { st->mode = EditSaveMode::Cancelled; st->done = true; return 0; }
            if (rect_contains(st->btn_save_as, x, y)) { st->mode = EditSaveMode::SaveAs; st->done = true; return 0; }
            if (st->allow_overwrite && rect_contains(st->btn_apply, x, y)) { st->mode = EditSaveMode::Overwrite; st->done = true; return 0; }
            return 0;
        }
        case WM_KEYDOWN:
            if (wp == VK_ESCAPE) { st->mode = EditSaveMode::Cancelled; st->done = true; return 0; }
            if (wp == VK_RETURN) { st->mode = st->allow_overwrite ? EditSaveMode::Overwrite : EditSaveMode::SaveAs; st->done = true; return 0; }
            break;
        case WM_CLOSE:
            st->mode = EditSaveMode::Cancelled; st->done = true; return 0;
    }
    return ::DefWindowProcW(hwnd, msg, wp, lp);
}

// ============================================================================
// 3. TransformDialog (GPU TransformCanvas + Rotate/Flip/Mirror + FlatAngleSlider)
// ============================================================================

struct TransformState {
    RenderContext* rc = nullptr;
    ThemeManager* theme_mgr = nullptr;
    WindowRenderTarget rt;
    ComPtr<ID2D1Bitmap1> preview_bmp;
    std::function<ComPtr<ID2D1Bitmap1>()> rebuild_preview;
    std::unique_ptr<FluentToolTip> tooltip;
    HWND hwnd = nullptr;

    int orig_w = 1;
    int orig_h = 1;
    bool allow_overwrite = true;
    std::wstring disabled_reason;

    int rot90_steps = 0;
    bool flip_h = false;
    bool flip_v = false;
    int angle_deg = 0;
    bool dragging_slider = false;

    D2D1_RECT_F canvas_rect{};
    D2D1_RECT_F btn_rot_l{}, btn_rot_r{}, btn_flip{}, btn_mirror{};
    D2D1_RECT_F slider_rect{};
    D2D1_RECT_F btn_reset{}, btn_cancel{}, btn_save_as{}, btn_apply{};

    int hover_ctrl = -1; // 0..3 chips, 4=slider, 5=reset, 6=cancel, 7=save_as, 8=apply
    bool hover_disabled_apply = false;
    bool tracking_leave = false;
    LPCWSTR cursor = IDC_ARROW;
    EditSaveMode mode = EditSaveMode::Cancelled;
    bool done = false;

    void recover_target() {
        if (!hwnd || !::IsWindow(hwnd)) return;
        preview_bmp.Reset();
        if (tooltip) tooltip->release_gpu_resources();
        rt.reset();
        if (rc->recover_device_lost(rt.device_generation)) {
            RECT cr{};
            ::GetClientRect(hwnd, &cr);
            if (rc->create_window_target(hwnd, cr.right, cr.bottom, static_cast<float>(::GetDpiForWindow(hwnd)), rt)) {
                if (rebuild_preview) preview_bmp = rebuild_preview();
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
        }
    }

    void paint() {
        if (!rt.valid()) {
            recover_target();
            return;
        }
        const auto& p = theme_mgr->palette();
        const float w = static_cast<float>(rt.pixel_width) * 96.0f / rt.dpi;
        const float h = static_cast<float>(rt.pixel_height) * 96.0f / rt.dpi;

        rt.dc->BeginDraw();
        rt.dc->Clear(p.surface_panel);

        const float footer_h = 30.0f;
        const float card_h = 46.0f;
        canvas_rect = {18.0f, 14.0f, w - 18.0f, std::max(234.0f, h - 14.0f - footer_h - 10.0f - card_h - 10.0f)};

        fluent::fill_rounded(rt.dc.Get(), canvas_rect, 8.0f, p.canvas_bg);
        rt.dc->PushAxisAlignedClip(canvas_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        auto [out_w, out_h] = rotated_bounding_size(orig_w, orig_h, rot90_steps, static_cast<double>(angle_deg));
        const float pad = 16.0f;
        const float aw = std::max(1.0f, (canvas_rect.right - canvas_rect.left) - 2.0f * pad);
        const float ah = std::max(1.0f, (canvas_rect.bottom - canvas_rect.top) - 2.0f * pad);
        const float s = std::min(aw / static_cast<float>(out_w), ah / static_cast<float>(out_h));
        const float cx = (canvas_rect.left + canvas_rect.right) * 0.5f;
        const float cy = (canvas_rect.top + canvas_rect.bottom) * 0.5f;
        const float dw = static_cast<float>(out_w) * s;
        const float dh = static_cast<float>(out_h) * s;
        D2D1_RECT_F bbox{cx - dw * 0.5f, cy - dh * 0.5f, cx + dw * 0.5f, cy + dh * 0.5f};

        if (preview_bmp) {
            rt.dc->PushAxisAlignedClip(bbox, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            D2D1_MATRIX_3X2_F xf =
                D2D1::Matrix3x2F::Rotation(static_cast<float>(rot90_steps * 90)) *
                D2D1::Matrix3x2F::Scale(flip_h ? -1.0f : 1.0f, flip_v ? -1.0f : 1.0f) *
                D2D1::Matrix3x2F::Rotation(static_cast<float>(angle_deg)) *
                D2D1::Matrix3x2F::Scale(s, s) *
                D2D1::Matrix3x2F::Translation(cx, cy);
            rt.dc->SetTransform(xf);
            D2D1_RECT_F dst{-static_cast<float>(orig_w) * 0.5f, -static_cast<float>(orig_h) * 0.5f,
                             static_cast<float>(orig_w) * 0.5f,  static_cast<float>(orig_h) * 0.5f};
            const D2D1_INTERPOLATION_MODE interp =
                dragging_slider ? D2D1_INTERPOLATION_MODE_LINEAR : D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;
            rt.dc->DrawBitmap(preview_bmp.Get(), &dst, 1.0f, interp);
            rt.dc->SetTransform(D2D1::Matrix3x2F::Identity());
            rt.dc->PopAxisAlignedClip();
        }

        ComPtr<ID2D1SolidColorBrush> acc_b, div_b, sec_b;
        rt.dc->CreateSolidColorBrush(p.accent, &acc_b);
        rt.dc->CreateSolidColorBrush(p.border_subtle, &div_b);
        rt.dc->CreateSolidColorBrush(p.text_secondary, &sec_b);

        if ((dragging_slider || angle_deg != 0) && dw >= 36.0f && dh >= 36.0f) {
            ComPtr<ID2D1SolidColorBrush> d55, l55, d85, l125;
            rt.dc->CreateSolidColorBrush(D2D1::ColorF(0, 0, 0, 55.0f / 255.0f), &d55);
            rt.dc->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 55.0f / 255.0f), &l55);
            rt.dc->CreateSolidColorBrush(D2D1::ColorF(0, 0, 0, 85.0f / 255.0f), &d85);
            rt.dc->CreateSolidColorBrush(D2D1::ColorF(1, 1, 1, 125.0f / 255.0f), &l125);

            for (int pass = 0; pass < 2; ++pass) {
                auto* b = (pass == 0) ? d55.Get() : l55.Get();
                float sw = (pass == 0) ? 1.6f : 1.0f;
                for (int i = 1; i < 9; ++i) {
                    if (i % 3 == 0) continue;
                    float f = static_cast<float>(i) / 9.0f;
                    rt.dc->DrawLine({bbox.left + dw * f, bbox.top}, {bbox.left + dw * f, bbox.bottom}, b, sw);
                    rt.dc->DrawLine({bbox.left, bbox.top + dh * f}, {bbox.right, bbox.top + dh * f}, b, sw);
                }
            }
            for (int pass = 0; pass < 2; ++pass) {
                auto* b = (pass == 0) ? d85.Get() : l125.Get();
                float sw = (pass == 0) ? 1.8f : 1.0f;
                for (float f : {1.0f / 3.0f, 2.0f / 3.0f}) {
                    rt.dc->DrawLine({bbox.left + dw * f, bbox.top}, {bbox.left + dw * f, bbox.bottom}, b, sw);
                    rt.dc->DrawLine({bbox.left, bbox.top + dh * f}, {bbox.right, bbox.top + dh * f}, b, sw);
                }
            }
            rt.dc->DrawRectangle(bbox, acc_b.Get(), 1.5f);
        } else {
            rt.dc->DrawRectangle(bbox, div_b.Get(), 1.0f);
        }

        rt.dc->PopAxisAlignedClip();
        fluent::stroke_rounded(rt.dc.Get(), canvas_rect, 8.0f, p.border_subtle, 1.0f);

        D2D1_RECT_F card{18.0f, canvas_rect.bottom + 10.0f, w - 18.0f, canvas_rect.bottom + 10.0f + card_h};
        fluent::draw_card(rt.dc.Get(), card, p, 8.0f);

        auto key_fmt = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        const float cy_c = (card.top + card.bottom) * 0.5f;
        float x = card.left + 12.0f;
        rt.dc->DrawTextW(L"Transform", 9, key_fmt.Get(), D2D1::RectF(x, card.top, x + 64.0f, card.bottom), sec_b.Get());
        x += 68.0f;

        auto make_chip = [&](const wchar_t* lbl, D2D1_RECT_F& out, int cid, bool checked) {
            float cw = fluent::measure_text_width(*rc, lbl, 12.0f, DWRITE_FONT_WEIGHT_NORMAL) + 20.0f;
            out = {x, cy_c - 13.0f, x + cw, cy_c + 13.0f};
            fluent::draw_button(rt.dc.Get(), *rc, out, lbl, ButtonVariant::PresetChip,
                                {.hovered = (hover_ctrl == cid), .checked = checked}, p);
            x += cw + 6.0f;
        };
        make_chip(L"Rotate Left", btn_rot_l, 0, false);
        make_chip(L"Rotate Right", btn_rot_r, 1, false);
        make_chip(L"Flip", btn_flip, 2, flip_v);
        make_chip(L"Mirror", btn_mirror, 3, flip_h);

        x += 2.0f;
        rt.dc->FillRectangle(D2D1::RectF(x, cy_c - 9.0f, x + 1.0f, cy_c + 9.0f), div_b.Get());
        x += 9.0f;

        rt.dc->DrawTextW(L"Angle", 5, key_fmt.Get(), D2D1::RectF(x, card.top, x + 38.0f, card.bottom), sec_b.Get());
        x += 40.0f;
        rt.dc->DrawTextW(L"-180°", 5, key_fmt.Get(), D2D1::RectF(x, card.top, x + 36.0f, card.bottom), sec_b.Get());
        x += 38.0f;

        const float badge_w = 54.0f;
        D2D1_RECT_F badge{card.right - 12.0f - badge_w, cy_c - 13.0f, card.right - 12.0f, cy_c + 13.0f};
        const float max_lbl_x = badge.left - 44.0f;
        rt.dc->DrawTextW(L"+180°", 5, key_fmt.Get(), D2D1::RectF(max_lbl_x, card.top, badge.left - 6.0f, card.bottom), sec_b.Get());

        slider_rect = {x, cy_c - 13.0f, std::max(x + 80.0f, max_lbl_x - 6.0f), cy_c + 13.0f};
        fluent::draw_angle_slider(rt.dc.Get(), slider_rect, angle_deg, -180, 180, 45,
                                  {.hovered = (hover_ctrl == 4), .pressed = dragging_slider}, p);

        fluent::fill_rounded(rt.dc.Get(), badge, 4.0f, p.surface_card);
        fluent::stroke_rounded(rt.dc.Get(), badge, 4.0f, p.border_subtle, 1.0f);
        std::wstring btxt = (angle_deg > 0 ? L"+" : L"") + std::to_wstring(angle_deg) + L"°";
        auto badge_fmt = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        rt.dc->DrawTextW(btxt.c_str(), static_cast<UINT32>(btxt.size()), badge_fmt.Get(), badge, angle_deg != 0 ? acc_b.Get() : sec_b.Get());

        const float by = h - 14.0f - footer_h;
        std::wstring dims = L"Output: " + std::to_wstring(out_w) + L" × " + std::to_wstring(out_h) + L" px";
        if (rot90_steps == 1) dims += L"  •  90° CW";
        else if (rot90_steps == 2) dims += L"  •  180°";
        else if (rot90_steps == 3) dims += L"  •  90° CCW";

        const bool modified = (out_w != orig_w || out_h != orig_h || angle_deg != 0 || rot90_steps != 0 || flip_v || flip_h);
        auto dims_fmt = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL,
                                               DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        rt.dc->DrawTextW(dims.c_str(), static_cast<UINT32>(dims.size()), dims_fmt.Get(),
                         D2D1::RectF(18.0f, by, 360.0f, by + footer_h), modified ? acc_b.Get() : sec_b.Get());

        btn_apply = {w - 18.0f - 104.0f, by, w - 18.0f, by + footer_h};
        btn_save_as = {btn_apply.left - 8.0f - 88.0f, by, btn_apply.left - 8.0f, by + footer_h};
        btn_cancel = {btn_save_as.left - 8.0f - 74.0f, by, btn_save_as.left - 8.0f, by + footer_h};
        const float sep_x = btn_cancel.left - 8.0f;
        rt.dc->FillRectangle(D2D1::RectF(sep_x - 1.0f, by + 6.0f, sep_x, by + 24.0f), div_b.Get());
        btn_reset = {sep_x - 9.0f - 68.0f, by, sep_x - 9.0f, by + footer_h};

        fluent::draw_button(rt.dc.Get(), *rc, btn_reset, L"Reset", ButtonVariant::Secondary, {.hovered = (hover_ctrl == 5)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_cancel, L"Cancel", ButtonVariant::Secondary, {.hovered = (hover_ctrl == 6)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_save_as, L"Save As...",
                            allow_overwrite ? ButtonVariant::Secondary : ButtonVariant::Primary, {.hovered = (hover_ctrl == 7)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_apply, L"Apply & Save", ButtonVariant::Primary,
                            {.hovered = (hover_ctrl == 8), .disabled = !allow_overwrite}, p);

        HRESULT hr = rt.dc->EndDraw();
        if (hr == D2DERR_RECREATE_TARGET) {
            recover_target();
        } else {
            hr = rc->present(rt, false);
            if (hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
                recover_target();
            }
        }
    }
};

LRESULT CALLBACK transform_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* st = reinterpret_cast<TransformState*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (!st) return ::DefWindowProcW(hwnd, msg, wp, lp);

    const float scale = (st->rt.dpi > 0.0f ? st->rt.dpi : 96.0f) / 96.0f;
    switch (msg) {
        case WM_SETCURSOR:
            if (LOWORD(lp) == HTCLIENT) {
                ::SetCursor(::LoadCursorW(nullptr, st->cursor));
                return TRUE;
            }
            break;
        case WM_CAPTURECHANGED:
        case WM_CANCELMODE:
            if (st->dragging_slider) {
                st->dragging_slider = false;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            ::BeginPaint(hwnd, &ps);
            st->paint();
            ::EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_ERASEBKGND: return 1;
        case WM_GETMINMAXINFO: {
            const UINT wdpi = ::GetDpiForWindow(hwnd);
            const float mscale = static_cast<float>(wdpi > 0 ? wdpi : 96u) / 96.0f;
            auto* mmi = reinterpret_cast<MINMAXINFO*>(lp);
            mmi->ptMinTrackSize.x = static_cast<LONG>(std::lround(700.0f * mscale));
            mmi->ptMinTrackSize.y = static_cast<LONG>(std::lround(460.0f * mscale));
            return 0;
        }
        case WM_SIZE: {
            UINT w = LOWORD(lp), h = HIWORD(lp);
            if (w > 0 && h > 0) {
                if (!st->rc->resize_window_target(st->rt, w, h, static_cast<float>(::GetDpiForWindow(hwnd)))) {
                    st->recover_target();
                } else {
                    ::InvalidateRect(hwnd, nullptr, FALSE);
                }
            }
            return 0;
        }
        case WM_DPICHANGED: {
            const float new_dpi = static_cast<float>(HIWORD(wp));
            auto* sug = reinterpret_cast<RECT*>(lp);
            ::SetWindowPos(hwnd, nullptr, sug->left, sug->top, sug->right - sug->left, sug->bottom - sug->top,
                           SWP_NOZORDER | SWP_NOACTIVATE);
            RECT cr{};
            ::GetClientRect(hwnd, &cr);
            if (!st->rc->resize_window_target(st->rt, cr.right, cr.bottom, new_dpi)) {
                st->recover_target();
            } else {
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        }
        case WM_LBUTTONDBLCLK: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            if (rect_contains(st->slider_rect, x, y)) {
                st->angle_deg = 0;
                st->dragging_slider = false;
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            return 0;
        }
        case WM_LBUTTONDOWN: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            if (rect_contains(st->slider_rect, x, y)) {
                st->dragging_slider = true;
                st->angle_deg = fluent::angle_slider_x_to_value(st->slider_rect, x, -180, 180);
                ::SetCapture(hwnd);
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            return 0;
        }
        case WM_MOUSEMOVE: {
            if (!st->tracking_leave) {
                TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
                ::TrackMouseEvent(&tme);
                st->tracking_leave = true;
            }
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            if (st->dragging_slider) {
                int nv = fluent::angle_slider_x_to_value(st->slider_rect, x, -180, 180);
                if (nv != st->angle_deg) { st->angle_deg = nv; ::InvalidateRect(hwnd, nullptr, FALSE); }
                return 0;
            }
            int nh = -1;
            if (rect_contains(st->btn_rot_l, x, y)) nh = 0;
            else if (rect_contains(st->btn_rot_r, x, y)) nh = 1;
            else if (rect_contains(st->btn_flip, x, y)) nh = 2;
            else if (rect_contains(st->btn_mirror, x, y)) nh = 3;
            else if (rect_contains(st->slider_rect, x, y)) nh = 4;
            else if (rect_contains(st->btn_reset, x, y)) nh = 5;
            else if (rect_contains(st->btn_cancel, x, y)) nh = 6;
            else if (rect_contains(st->btn_save_as, x, y)) nh = 7;
            else if (st->allow_overwrite && rect_contains(st->btn_apply, x, y)) nh = 8;

            bool ndis = !st->allow_overwrite && rect_contains(st->btn_apply, x, y);
            if (ndis != st->hover_disabled_apply) {
                st->hover_disabled_apply = ndis;
                if (st->tooltip) {
                    if (ndis) show_disabled_apply_tooltip(hwnd, *st->tooltip, st->btn_apply, scale, st->disabled_reason, st->theme_mgr->palette());
                    else st->tooltip->hide();
                }
            }

            if (nh != st->hover_ctrl) { st->hover_ctrl = nh; ::InvalidateRect(hwnd, nullptr, FALSE); }
            st->cursor = (nh >= 0) ? IDC_HAND : IDC_ARROW;
            ::SetCursor(::LoadCursorW(nullptr, st->cursor));
            return 0;
        }
        case WM_MOUSELEAVE:
            st->tracking_leave = false;
            if (st->hover_disabled_apply) {
                st->hover_disabled_apply = false;
                if (st->tooltip) st->tooltip->hide();
            }
            if (st->hover_ctrl != -1) {
                st->hover_ctrl = -1;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_LBUTTONUP: {
            if (st->dragging_slider) {
                st->dragging_slider = false;
                if (::GetCapture() == hwnd) ::ReleaseCapture();
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            if (rect_contains(st->btn_rot_l, x, y)) {
                st->rot90_steps = (st->rot90_steps + 3) % 4;
                std::swap(st->flip_h, st->flip_v);
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (rect_contains(st->btn_rot_r, x, y)) {
                st->rot90_steps = (st->rot90_steps + 1) % 4;
                std::swap(st->flip_h, st->flip_v);
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (rect_contains(st->btn_flip, x, y)) {
                st->flip_v = !st->flip_v;
                st->angle_deg = -st->angle_deg;
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (rect_contains(st->btn_mirror, x, y)) {
                st->flip_h = !st->flip_h;
                st->angle_deg = -st->angle_deg;
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (rect_contains(st->btn_reset, x, y)) {
                st->rot90_steps = 0; st->flip_h = false; st->flip_v = false; st->angle_deg = 0;
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            if (rect_contains(st->btn_cancel, x, y)) { st->mode = EditSaveMode::Cancelled; st->done = true; return 0; }
            if (rect_contains(st->btn_save_as, x, y)) { st->mode = EditSaveMode::SaveAs; st->done = true; return 0; }
            if (st->allow_overwrite && rect_contains(st->btn_apply, x, y)) { st->mode = EditSaveMode::Overwrite; st->done = true; return 0; }
            return 0;
        }
        case WM_KEYDOWN:
            if (wp == VK_ESCAPE) { st->mode = EditSaveMode::Cancelled; st->done = true; return 0; }
            if (wp == VK_RETURN) { st->mode = st->allow_overwrite ? EditSaveMode::Overwrite : EditSaveMode::SaveAs; st->done = true; return 0; }
            if (wp == VK_LEFT) { st->angle_deg = std::max(-180, st->angle_deg - 1); ::InvalidateRect(hwnd, nullptr, FALSE); return 0; }
            if (wp == VK_RIGHT) { st->angle_deg = std::min(180, st->angle_deg + 1); ::InvalidateRect(hwnd, nullptr, FALSE); return 0; }
            break;
        case WM_CLOSE:
            st->mode = EditSaveMode::Cancelled; st->done = true; return 0;
    }
    return ::DefWindowProcW(hwnd, msg, wp, lp);
}

} // namespace

ResizeDialogResult show_resize_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    int orig_width,
    int orig_height,
    bool allow_overwrite,
    std::wstring_view overwrite_disabled_reason
) {
    static bool reg = false;
    if (!reg) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_DBLCLKS;
        wc.lpfnWndProc = &resize_wnd_proc;
        wc.hInstance = ::GetModuleHandleW(nullptr);
        wc.hCursor = ::LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kResizeClass;
        wc.hIcon = ::LoadIconW(wc.hInstance, MAKEINTRESOURCEW(101));
        ::RegisterClassExW(&wc);
        reg = true;
    }

    ResizeState st;
    st.rc = &rc;
    st.theme_mgr = &theme_mgr;
    st.tooltip = std::make_unique<FluentToolTip>(rc);
    st.orig_w = std::max(1, orig_width);
    st.orig_h = std::max(1, orig_height);
    st.aspect = static_cast<double>(st.orig_w) / static_cast<double>(st.orig_h);
    st.cur_w = st.orig_w;
    st.cur_h = st.orig_h;
    st.cur_pct = 100;
    st.allow_overwrite = allow_overwrite;
    st.disabled_reason = std::wstring(overwrite_disabled_reason);
    st.fields[0].set_text(std::to_wstring(st.orig_w), /*select_all=*/true);
    st.fields[1].set_text(std::to_wstring(st.orig_h), false);
    st.fields[2].set_text(L"100", false);
    st.focused_field = 0;

    const float dpi = static_cast<float>(owner ? ::GetDpiForWindow(owner) : 96u);
    const float scale = dpi / 96.0f;
    RECT wr{0, 0, static_cast<LONG>(std::lround(440.0f * scale)), static_cast<LONG>(std::lround(310.0f * scale))};
    const DWORD style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    ::AdjustWindowRectExForDpi(&wr, style, FALSE, 0, static_cast<UINT>(dpi));

    st.hwnd = ::CreateWindowExW(
        0, kResizeClass, L"Resize Image", style,
        CW_USEDEFAULT, CW_USEDEFAULT, wr.right - wr.left, wr.bottom - wr.top,
        owner, nullptr, ::GetModuleHandleW(nullptr), nullptr);
    if (!st.hwnd) {
        return {};
    }

    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&st));
    theme_mgr.apply_window_titlebar(st.hwnd);
    theme_mgr.add_listener(&st, [&](const ThemePalette&) {
        if (st.hwnd) ::InvalidateRect(st.hwnd, nullptr, FALSE);
    });
    center_dialog(st.hwnd, owner, wr.right - wr.left, wr.bottom - wr.top);

    RECT cr{};
    ::GetClientRect(st.hwnd, &cr);
    rc.create_window_target(st.hwnd, cr.right, cr.bottom, dpi, st.rt);

    if (owner && ::IsWindow(owner)) ::EnableWindow(owner, FALSE);
    st.reset_caret_blink();
    st.paint();
    ::ShowWindow(st.hwnd, SW_SHOW);
    ::SetFocus(st.hwnd);

    MSG msg{};
    BOOL gm = 0;
    while (!st.done && (gm = ::GetMessageW(&msg, nullptr, 0, 0)) > 0) {
        ::TranslateMessage(&msg);
        ::DispatchMessageW(&msg);
    }
    if (gm == 0) {
        ::PostQuitMessage(static_cast<int>(msg.wParam));
    }

    // Safe teardown order: stop timer, unhook listeners, re-enable owner, detach GWLP_USERDATA, DestroyWindow BEFORE freeing D2D handles
    ::KillTimer(st.hwnd, kTimerResizeCaret);
    theme_mgr.remove_listener(&st);
    theme_mgr.untrack_window(st.hwnd);
    if (st.tooltip) st.tooltip->hide();
    if (owner && ::IsWindow(owner)) ::EnableWindow(owner, TRUE);
    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, 0);
    ::DestroyWindow(st.hwnd);
    st.tooltip.reset();
    st.icons.clear();
    st.rt.reset();
    if (owner && ::IsWindow(owner)) ::SetActiveWindow(owner);

    return {st.mode, st.cur_w, st.cur_h};
}

CropDialogResult show_crop_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    int orig_width,
    int orig_height,
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> preview_bitmap,
    std::function<Microsoft::WRL::ComPtr<ID2D1Bitmap1>()> rebuild_preview,
    bool allow_overwrite,
    std::wstring_view overwrite_disabled_reason
) {
    static bool reg = false;
    if (!reg) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = &crop_wnd_proc;
        wc.hInstance = ::GetModuleHandleW(nullptr);
        wc.hCursor = ::LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kCropClass;
        wc.hIcon = ::LoadIconW(wc.hInstance, MAKEINTRESOURCEW(101));
        ::RegisterClassExW(&wc);
        reg = true;
    }

    CropState st;
    st.rc = &rc;
    st.theme_mgr = &theme_mgr;
    st.tooltip = std::make_unique<FluentToolTip>(rc);
    st.orig_w = std::max(1, orig_width);
    st.orig_h = std::max(1, orig_height);
    st.crop_r = static_cast<double>(st.orig_w);
    st.crop_b = static_cast<double>(st.orig_h);
    st.allow_overwrite = allow_overwrite;
    st.disabled_reason = std::wstring(overwrite_disabled_reason);
    st.preview_bmp = std::move(preview_bitmap);
    st.rebuild_preview = std::move(rebuild_preview);
    st.presets = {
        {L"Free", 0.0},
        {L"Original", static_cast<double>(st.orig_w) / static_cast<double>(st.orig_h)},
        {L"1:1", 1.0}, {L"5:4", 5.0 / 4.0}, {L"4:5", 4.0 / 5.0},
        {L"4:3", 4.0 / 3.0}, {L"3:4", 3.0 / 4.0}, {L"3:2", 3.0 / 2.0},
        {L"2:3", 2.0 / 3.0}, {L"16:9", 16.0 / 9.0}, {L"9:16", 9.0 / 16.0},
    };

    const float dpi = static_cast<float>(owner ? ::GetDpiForWindow(owner) : 96u);
    const float scale = dpi / 96.0f;
    RECT wr{0, 0, static_cast<LONG>(std::lround(880.0f * scale)), static_cast<LONG>(std::lround(640.0f * scale))};
    const DWORD style = WS_OVERLAPPEDWINDOW & ~WS_MINIMIZEBOX;
    ::AdjustWindowRectExForDpi(&wr, style, FALSE, 0, static_cast<UINT>(dpi));

    st.hwnd = ::CreateWindowExW(
        0, kCropClass, L"Crop Image", style,
        CW_USEDEFAULT, CW_USEDEFAULT, wr.right - wr.left, wr.bottom - wr.top,
        owner, nullptr, ::GetModuleHandleW(nullptr), nullptr);
    if (!st.hwnd) return {};

    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&st));
    theme_mgr.apply_window_titlebar(st.hwnd);
    theme_mgr.add_listener(&st, [&](const ThemePalette&) {
        if (st.hwnd) ::InvalidateRect(st.hwnd, nullptr, FALSE);
    });
    center_dialog(st.hwnd, owner, wr.right - wr.left, wr.bottom - wr.top);

    RECT cr{};
    ::GetClientRect(st.hwnd, &cr);
    rc.create_window_target(st.hwnd, cr.right, cr.bottom, dpi, st.rt);

    if (owner && ::IsWindow(owner)) ::EnableWindow(owner, FALSE);
    st.paint();
    ::ShowWindow(st.hwnd, SW_SHOW);

    MSG msg{};
    BOOL gm = 0;
    while (!st.done && (gm = ::GetMessageW(&msg, nullptr, 0, 0)) > 0) {
        ::TranslateMessage(&msg);
        ::DispatchMessageW(&msg);
    }
    if (gm == 0) {
        ::PostQuitMessage(static_cast<int>(msg.wParam));
    }

    theme_mgr.remove_listener(&st);
    theme_mgr.untrack_window(st.hwnd);
    if (st.tooltip) st.tooltip->hide();
    if (owner && ::IsWindow(owner)) ::EnableWindow(owner, TRUE);
    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, 0);
    ::DestroyWindow(st.hwnd);
    st.tooltip.reset();
    st.preview_bmp.Reset();
    st.rt.reset();
    if (owner && ::IsWindow(owner)) ::SetActiveWindow(owner);

    int x = 0, y = 0, w = st.orig_w, h = st.orig_h;
    st.pixel_rect(x, y, w, h);
    return {st.mode, x, y, w, h};
}

TransformDialogResult show_transform_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    int orig_width,
    int orig_height,
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> preview_bitmap,
    std::function<Microsoft::WRL::ComPtr<ID2D1Bitmap1>()> rebuild_preview,
    bool allow_overwrite,
    std::wstring_view overwrite_disabled_reason
) {
    static bool reg = false;
    if (!reg) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_DBLCLKS;
        wc.lpfnWndProc = &transform_wnd_proc;
        wc.hInstance = ::GetModuleHandleW(nullptr);
        wc.hCursor = ::LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kTransformClass;
        wc.hIcon = ::LoadIconW(wc.hInstance, MAKEINTRESOURCEW(101));
        ::RegisterClassExW(&wc);
        reg = true;
    }

    TransformState st;
    st.rc = &rc;
    st.theme_mgr = &theme_mgr;
    st.tooltip = std::make_unique<FluentToolTip>(rc);
    st.orig_w = std::max(1, orig_width);
    st.orig_h = std::max(1, orig_height);
    st.allow_overwrite = allow_overwrite;
    st.disabled_reason = std::wstring(overwrite_disabled_reason);
    st.preview_bmp = std::move(preview_bitmap);
    st.rebuild_preview = std::move(rebuild_preview);

    const float dpi = static_cast<float>(owner ? ::GetDpiForWindow(owner) : 96u);
    const float scale = dpi / 96.0f;
    RECT wr{0, 0, static_cast<LONG>(std::lround(880.0f * scale)), static_cast<LONG>(std::lround(640.0f * scale))};
    const DWORD style = WS_OVERLAPPEDWINDOW & ~WS_MINIMIZEBOX;
    ::AdjustWindowRectExForDpi(&wr, style, FALSE, 0, static_cast<UINT>(dpi));

    st.hwnd = ::CreateWindowExW(
        0, kTransformClass, L"Transform Image", style,
        CW_USEDEFAULT, CW_USEDEFAULT, wr.right - wr.left, wr.bottom - wr.top,
        owner, nullptr, ::GetModuleHandleW(nullptr), nullptr);
    if (!st.hwnd) return {};

    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&st));
    theme_mgr.apply_window_titlebar(st.hwnd);
    theme_mgr.add_listener(&st, [&](const ThemePalette&) {
        if (st.hwnd) ::InvalidateRect(st.hwnd, nullptr, FALSE);
    });
    center_dialog(st.hwnd, owner, wr.right - wr.left, wr.bottom - wr.top);

    RECT cr{};
    ::GetClientRect(st.hwnd, &cr);
    rc.create_window_target(st.hwnd, cr.right, cr.bottom, dpi, st.rt);

    if (owner && ::IsWindow(owner)) ::EnableWindow(owner, FALSE);
    st.paint();
    ::ShowWindow(st.hwnd, SW_SHOW);

    MSG msg{};
    BOOL gm = 0;
    while (!st.done && (gm = ::GetMessageW(&msg, nullptr, 0, 0)) > 0) {
        ::TranslateMessage(&msg);
        ::DispatchMessageW(&msg);
    }
    if (gm == 0) {
        ::PostQuitMessage(static_cast<int>(msg.wParam));
    }

    theme_mgr.remove_listener(&st);
    theme_mgr.untrack_window(st.hwnd);
    if (st.tooltip) st.tooltip->hide();
    if (owner && ::IsWindow(owner)) ::EnableWindow(owner, TRUE);
    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, 0);
    ::DestroyWindow(st.hwnd);
    st.tooltip.reset();
    st.preview_bmp.Reset();
    st.rt.reset();
    if (owner && ::IsWindow(owner)) ::SetActiveWindow(owner);

    return {st.mode, st.rot90_steps, st.flip_h, st.flip_v, static_cast<double>(st.angle_deg)};
}

} // namespace viewra::ui
