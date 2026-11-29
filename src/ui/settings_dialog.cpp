#include "ui/settings_dialog.hpp"
#include "core/types.hpp"
#include "ui/fluent_widgets.hpp"
#include "ui/layered_popup.hpp"
#include "win32/win_utils.hpp"

#include <windowsx.h>

#include <algorithm>
#include <cmath>
#include <set>
#include <string>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace viewra::ui {
namespace {

constexpr wchar_t kNoticeDlgClass[] = L"ViewraNoticeDialog";
constexpr wchar_t kSettingsDlgClass[] = L"ViewraSettingsDialog";

void center_over_owner(HWND hwnd, HWND owner, int px_w, int px_h) {
    RECT ref{};
    if (owner && ::IsWindow(owner)) {
        ::GetWindowRect(owner, &ref);
    } else {
        ::SystemParametersInfoW(SPI_GETWORKAREA, 0, &ref, 0);
    }
    HMONITOR mon = ::MonitorFromRect(&ref, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    ::GetMonitorInfoW(mon, &mi);
    int x = (ref.left + ref.right - px_w) / 2;
    int y = (ref.top + ref.bottom - px_h) / 2;
    x = std::clamp(x, static_cast<int>(mi.rcWork.left + 8), std::max<int>(mi.rcWork.left + 8, mi.rcWork.right - px_w - 8));
    y = std::clamp(y, static_cast<int>(mi.rcWork.top + 8), std::max<int>(mi.rcWork.top + 8, mi.rcWork.bottom - px_h - 8));
    ::SetWindowPos(hwnd, nullptr, x, y, px_w, px_h, SWP_NOZORDER | SWP_NOACTIVATE);
}

// ============================================================================
// NoticeDialog & ConfirmDialog
// ============================================================================

struct NoticeState {
    RenderContext* rc = nullptr;
    ThemeManager* theme_mgr = nullptr;
    WindowRenderTarget rt;
    IconRenderer icons;
    HWND hwnd = nullptr;

    std::wstring title;
    std::wstring message;
    bool is_error = false;
    bool is_confirm = false;
    IconId icon = IconId::Info;

    D2D1_RECT_F btn_ok{};
    D2D1_RECT_F btn_no{};
    D2D1_RECT_F btn_yes{};
    int hovered_btn = -1; // 0=ok/yes, 1=no
    int pressed_btn = -1;
    int focused_btn = -1;
    bool tracking_leave = false;
    LPCWSTR cursor = IDC_ARROW;
    bool accepted = false;
    bool done = false;

    void recover_target() {
        if (!hwnd || !::IsWindow(hwnd)) return;
        icons.clear();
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
        const auto& p = theme_mgr->palette();
        const float w = static_cast<float>(rt.pixel_width) * 96.0f / rt.dpi;
        const float h = static_cast<float>(rt.pixel_height) * 96.0f / rt.dpi;

        rt.dc->BeginDraw();
        rt.dc->Clear(p.surface_panel);

        const D2D1_COLOR_F ic_col = is_error ? p.danger_icon : p.accent;
        icons.draw_icon(rt.dc.Get(), icon, D2D1::RectF(20.0f, 18.0f, 44.0f, 42.0f), ic_col);

        const float text_x = 18.0f + 28.0f + 12.0f;
        const float text_w = std::max(120.0f, w - text_x - 18.0f);

        ComPtr<ID2D1SolidColorBrush> pri_b, sec_b;
        rt.dc->CreateSolidColorBrush(p.text_primary, &pri_b);
        rt.dc->CreateSolidColorBrush(p.text_secondary, &sec_b);

        auto t_fmt = rc->create_text_format(16.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        auto m_fmt = rc->create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        if (t_fmt) t_fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        if (m_fmt) m_fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);

        auto t_lay = rc->create_text_layout(title, t_fmt.Get(), text_w, 200.0f);
        float ty = 16.0f;
        if (t_lay && pri_b) {
            rt.dc->DrawTextLayout(D2D1::Point2F(text_x, ty), t_lay.Get(), pri_b.Get());
            DWRITE_TEXT_METRICS tm{};
            t_lay->GetMetrics(&tm);
            ty += tm.height + 6.0f;
        }
        auto m_lay = rc->create_text_layout(message, m_fmt.Get(), text_w, 400.0f);
        if (m_lay && sec_b) {
            rt.dc->DrawTextLayout(D2D1::Point2F(text_x, ty), m_lay.Get(), sec_b.Get());
        }

        const float btn_y = h - 14.0f - 30.0f;
        if (is_confirm) {
            btn_yes = {w - 18.0f - 74.0f, btn_y, w - 18.0f, btn_y + 30.0f};
            btn_no = {btn_yes.left - 8.0f - 74.0f, btn_y, btn_yes.left - 8.0f, btn_y + 30.0f};
            fluent::draw_button(rt.dc.Get(), *rc, btn_no, L"No", ButtonVariant::Secondary,
                                {.hovered = (hovered_btn == 1), .pressed = (pressed_btn == 1), .focused = (focused_btn == 1)}, p);
            fluent::draw_button(rt.dc.Get(), *rc, btn_yes, L"Yes", ButtonVariant::Danger,
                                {.hovered = (hovered_btn == 0), .pressed = (pressed_btn == 0), .focused = (focused_btn == 0)}, p);
        } else {
            btn_ok = {w - 18.0f - 76.0f, btn_y, w - 18.0f, btn_y + 30.0f};
            fluent::draw_button(rt.dc.Get(), *rc, btn_ok, L"OK", ButtonVariant::Primary,
                                {.hovered = (hovered_btn == 0), .pressed = (pressed_btn == 0), .focused = (focused_btn == 0)}, p);
        }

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

LRESULT CALLBACK notice_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* st = reinterpret_cast<NoticeState*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (!st) return ::DefWindowProcW(hwnd, msg, wp, lp);

    const float scale = (st->rt.dpi > 0.0f ? st->rt.dpi : 96.0f) / 96.0f;
    switch (msg) {
        case WM_SETCURSOR:
            if (LOWORD(lp) == HTCLIENT) {
                ::SetCursor(::LoadCursorW(nullptr, st->cursor));
                return TRUE;
            }
            break;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            ::BeginPaint(hwnd, &ps);
            st->paint();
            ::EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_ERASEBKGND:
            return 1;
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
            int nh = -1;
            if (st->is_confirm) {
                if (rect_contains(st->btn_yes, x, y)) nh = 0;
                else if (rect_contains(st->btn_no, x, y)) nh = 1;
            } else if (rect_contains(st->btn_ok, x, y)) {
                nh = 0;
            }
            if (nh != st->hovered_btn) {
                st->hovered_btn = nh;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            st->cursor = (nh >= 0) ? IDC_HAND : IDC_ARROW;
            ::SetCursor(::LoadCursorW(nullptr, st->cursor));
            return 0;
        }
        case WM_MOUSELEAVE:
            st->tracking_leave = false;
            if (st->hovered_btn != -1) {
                st->hovered_btn = -1;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_LBUTTONDOWN: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            st->pressed_btn = -1;
            if (st->is_confirm) {
                if (rect_contains(st->btn_yes, x, y)) st->pressed_btn = 0;
                else if (rect_contains(st->btn_no, x, y)) st->pressed_btn = 1;
            } else if (rect_contains(st->btn_ok, x, y)) {
                st->pressed_btn = 0;
            }
            if (st->pressed_btn != -1) ::InvalidateRect(hwnd, nullptr, FALSE);
            return 0;
        }
        case WM_LBUTTONUP: {
            const int pressed = st->pressed_btn;
            st->pressed_btn = -1;
            if (pressed == -1) return 0;
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            if (st->is_confirm) {
                if (pressed == 0 && rect_contains(st->btn_yes, x, y)) { st->accepted = true; st->done = true; }
                else if (pressed == 1 && rect_contains(st->btn_no, x, y)) { st->accepted = false; st->done = true; }
            } else if (pressed == 0 && rect_contains(st->btn_ok, x, y)) {
                st->accepted = true;
                st->done = true;
            }
            if (!st->done) ::InvalidateRect(hwnd, nullptr, FALSE);
            return 0;
        }
        case WM_CAPTURECHANGED:
        case WM_CANCELMODE:
        case WM_KILLFOCUS:
            if (st->pressed_btn != -1) {
                st->pressed_btn = -1;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_KEYDOWN: {
            if (wp == VK_ESCAPE) { st->accepted = false; st->done = true; return 0; }
            if (wp == VK_RETURN) {
                st->accepted = (st->focused_btn != 1);
                st->done = true;
                return 0;
            }
            if (wp == VK_TAB && st->is_confirm) {
                st->focused_btn = (st->focused_btn == 1) ? 0 : 1;
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            break;
        }
        case WM_CLOSE:
            st->accepted = false;
            st->done = true;
            return 0;
    }
    return ::DefWindowProcW(hwnd, msg, wp, lp);
}

bool run_notice_modal(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    std::wstring_view title,
    std::wstring_view message,
    bool is_error,
    bool is_confirm,
    IconId icon
) {
    static bool reg = false;
    if (!reg) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = &notice_wnd_proc;
        wc.hInstance = ::GetModuleHandleW(nullptr);
        wc.hCursor = ::LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kNoticeDlgClass;
        wc.hIcon = ::LoadIconW(wc.hInstance, MAKEINTRESOURCEW(101));
        ::RegisterClassExW(&wc);
        reg = true;
    }

    NoticeState st;
    st.rc = &rc;
    st.theme_mgr = &theme_mgr;
    st.title = std::wstring(title);
    st.message = std::wstring(message);
    st.is_error = is_error;
    st.is_confirm = is_confirm;
    st.icon = icon;

    const float dpi = static_cast<float>(owner ? ::GetDpiForWindow(owner) : 96u);
    const float scale = dpi / 96.0f;

    const float min_w = is_confirm ? 380.0f : 360.0f;
    const float max_w = 480.0f;
    auto t_fmt = rc.create_text_format(16.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    auto m_fmt = rc.create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL);
    if (t_fmt) t_fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    if (m_fmt) m_fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);

    const float text_w = max_w - (18.0f + 28.0f + 12.0f + 18.0f);
    float title_h = 22.0f, msg_h = 22.0f, need_w = min_w;
    if (auto tl = rc.create_text_layout(st.title, t_fmt.Get(), text_w, 200.0f)) {
        DWRITE_TEXT_METRICS tm{};
        tl->GetMetrics(&tm);
        title_h = tm.height;
        need_w = std::max(need_w, tm.width + 78.0f);
    }
    if (auto ml = rc.create_text_layout(st.message, m_fmt.Get(), text_w, 400.0f)) {
        DWRITE_TEXT_METRICS tm{};
        ml->GetMetrics(&tm);
        msg_h = tm.height + 4.0f;
        need_w = std::max(need_w, tm.width + 78.0f);
    }

    const float dip_w = std::clamp(std::ceil(need_w), min_w, max_w);
    const float dip_h = std::max(132.0f, std::ceil(16.0f + title_h + 6.0f + msg_h + 18.0f + 30.0f + 14.0f));

    RECT wr{0, 0, static_cast<LONG>(std::lround(dip_w * scale)), static_cast<LONG>(std::lround(dip_h * scale))};
    const DWORD style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    ::AdjustWindowRectExForDpi(&wr, style, FALSE, WS_EX_DLGMODALFRAME, static_cast<UINT>(dpi));

    st.hwnd = ::CreateWindowExW(
        WS_EX_DLGMODALFRAME, kNoticeDlgClass, st.title.c_str(), style,
        CW_USEDEFAULT, CW_USEDEFAULT, wr.right - wr.left, wr.bottom - wr.top,
        owner, nullptr, ::GetModuleHandleW(nullptr), nullptr);
    if (!st.hwnd) return false;

    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&st));
    theme_mgr.apply_window_titlebar(st.hwnd);
    theme_mgr.add_listener(&st, [&](const ThemePalette&) {
        if (st.hwnd) ::InvalidateRect(st.hwnd, nullptr, FALSE);
    });
    center_over_owner(st.hwnd, owner, wr.right - wr.left, wr.bottom - wr.top);

    RECT cr{};
    ::GetClientRect(st.hwnd, &cr);
    rc.create_window_target(st.hwnd, cr.right, cr.bottom, dpi, st.rt);

    if (owner && ::IsWindow(owner)) ::EnableWindow(owner, FALSE);
    st.paint(); // Present first frame before ShowWindow to avoid white/black flash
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
    if (owner && ::IsWindow(owner)) ::EnableWindow(owner, TRUE);
    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, 0);
    ::DestroyWindow(st.hwnd);
    st.icons.clear();
    st.rt.reset();
    if (owner && ::IsWindow(owner)) ::SetActiveWindow(owner);
    return st.accepted;
}

// ============================================================================
// SettingsDialog (2 Tabs: General + Windows Integration)
// ============================================================================

struct SettingsState {
    RenderContext* rc = nullptr;
    ThemeManager* theme_mgr = nullptr;
    win32::SettingsManager* settings = nullptr;
    win32::FileAssociationManager* file_assoc = nullptr;
    WindowRenderTarget rt;
    IconRenderer icons;
    HWND hwnd = nullptr;

    int active_tab = 0; // 0=General, 1=Integration
    int hover_tab = -1;
    int pressed_tab = -1;
    std::vector<D2D1_RECT_F> tab_rects;

    // Tab 0 (General) rects & scroll
    float gen_scroll_y = 0.0f;
    float gen_content_h = 0.0f;
    D2D1_RECT_F gen_view_rect{};
    D2D1_RECT_F gen_thumb_rect{};
    D2D1_RECT_F theme_combo_rect{};
    D2D1_RECT_F wheel_combo_rect{};
    D2D1_RECT_F loop_cb_rect{};
    D2D1_RECT_F confirm_cb_rect{};
    D2D1_RECT_F remember_cb_rect{};
    int hover_gen = -1;
    int pressed_gen = -1;
    bool dragging_gen_thumb = false;
    float gen_thumb_offset = 0.0f;

    // Tab 1 (Integration) state & rects
    std::set<std::wstring> assoc_checked;
    std::set<std::wstring> ow_checked;
    float int_scroll_y = 0.0f;
    float int_content_h = 0.0f;
    D2D1_RECT_F int_body_rect{};
    D2D1_RECT_F int_thumb_rect{};
    int hover_row = -1;
    int hover_int_col = -1; // 0=assoc checkbox, 1=open_with checkbox
    int hover_int_btn = -1; // 0=DefaultApps, 1=SelectAll, 2=DeselectAll, 3=Apply
    int pressed_int_btn = -1;
    int pressed_int_row = -1;
    int pressed_int_col = -1; // 0=assoc, 1=open_with
    D2D1_RECT_F btn_default_apps{};
    D2D1_RECT_F btn_select_all{};
    D2D1_RECT_F btn_deselect_all{};
    D2D1_RECT_F btn_apply{};
    bool dragging_int_thumb = false;
    float int_thumb_offset = 0.0f;

    D2D1_RECT_F integration_checkbox_rect(int row, int col) const noexcept {
        const float tw = (int_body_rect.right - int_body_rect.left) - 34.0f;
        const float col2_w = tw * 0.25f;
        const float c2_x = int_body_rect.left + 13.0f + tw * 0.50f;
        const float c3_x = c2_x + col2_w;
        const float cell_l = (col == 0) ? c2_x : c3_x;
        const float cx = cell_l + col2_w * 0.5f;
        const float cy = int_body_rect.top + static_cast<float>(row) * 34.0f - int_scroll_y + 17.0f;
        return {cx - 8.0f, cy - 8.0f, cx + 8.0f, cy + 8.0f};
    }

    int hit_test_integration_checkbox(int row, float x, float y) const noexcept {
        if (row < 0 || row >= static_cast<int>(kSupportedExtensions.size())) return -1;
        if (rect_contains(integration_checkbox_rect(row, 0), x, y)) return 0;
        if (rect_contains(integration_checkbox_rect(row, 1), x, y)) return 1;
        return -1;
    }

    void clear_press_state() noexcept {
        pressed_tab = -1;
        pressed_gen = -1;
        pressed_int_btn = -1;
        pressed_int_row = -1;
        pressed_int_col = -1;
    }

    bool tracking_leave = false;
    LPCWSTR cursor = IDC_ARROW;
    bool done = false;

    void recover_target() {
        if (!hwnd || !::IsWindow(hwnd)) return;
        icons.clear();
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
        const auto& p = theme_mgr->palette();
        const float w = static_cast<float>(rt.pixel_width) * 96.0f / rt.dpi;
        const float h = static_cast<float>(rt.pixel_height) * 96.0f / rt.dpi;

        rt.dc->BeginDraw();
        rt.dc->Clear(p.surface_panel);

        const D2D1_RECT_F tab_bar{18.0f, 12.0f, w - 18.0f, 44.0f};
        fluent::draw_tab_bar(rt.dc.Get(), *rc, tab_bar, {L"General", L"Integration"}, active_tab, hover_tab, -1, p, &tab_rects);

        D2D1_RECT_F pane{18.0f, 54.0f, w - 18.0f, h - 14.0f};
        if (active_tab == 0) {
            paint_general(pane, p);
        } else {
            paint_integration(pane, p);
        }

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

    void paint_general(D2D1_RECT_F pane, const ThemePalette& p) {
        gen_view_rect = pane;
        rt.dc->PushAxisAlignedClip(pane, D2D1_ANTIALIAS_MODE_ALIASED);

        ComPtr<ID2D1SolidColorBrush> pri_b, sec_b;
        rt.dc->CreateSolidColorBrush(p.text_primary, &pri_b);
        rt.dc->CreateSolidColorBrush(p.text_secondary, &sec_b);
        auto title_fmt = rc->create_text_format(14.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        auto help_fmt = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        if (help_fmt) help_fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);

        const float cw = (pane.right - pane.left) - 10.0f;
        float y = pane.top + 4.0f - gen_scroll_y;
        const float start_y = y;

        auto draw_row_card = [&](const wchar_t* title, const wchar_t* helper, const wchar_t* combo_text, int id, D2D1_RECT_F& out_combo) {
            const float text_w = std::max(120.0f, cw - 28.0f - 16.0f - 160.0f);
            float hh = 34.0f;
            auto hl = rc->create_text_layout(helper, help_fmt.Get(), text_w, 100.0f);
            if (hl) { DWRITE_TEXT_METRICS tm{}; hl->GetMetrics(&tm); hh = tm.height; }
            const float card_h = std::max(68.0f, 22.0f + 20.0f + 4.0f + hh);
            D2D1_RECT_F card{pane.left, y, pane.left + cw, y + card_h};
            fluent::draw_card(rt.dc.Get(), card, p, 8.0f);

            rt.dc->DrawTextW(title, static_cast<UINT32>(wcslen(title)), title_fmt.Get(),
                             D2D1::RectF(card.left + 14.0f, card.top + 11.0f, card.left + 14.0f + text_w, card.top + 32.0f), pri_b.Get());
            if (hl) rt.dc->DrawTextLayout(D2D1::Point2F(card.left + 14.0f, card.top + 33.0f), hl.Get(), sec_b.Get());

            const float cy = (card.top + card.bottom) * 0.5f;
            out_combo = {card.right - 14.0f - 160.0f, cy - 15.0f, card.right - 14.0f, cy + 15.0f};
            fluent::draw_combobox(rt.dc.Get(), *rc, icons, out_combo, combo_text, false,
                                  {.hovered = (hover_gen == id), .pressed = (pressed_gen == id)}, p);
            y += card_h + 8.0f;
        };

        auto draw_cb_card = [&](const wchar_t* title, const wchar_t* helper, const wchar_t* cb_label, bool checked, int id, D2D1_RECT_F& out_cb) {
            const float text_w = std::max(120.0f, cw - 28.0f);
            float hh = 0.0f;
            ComPtr<IDWriteTextLayout> hl;
            if (helper && helper[0] != L'\0') {
                hl = rc->create_text_layout(helper, help_fmt.Get(), text_w, 100.0f);
                if (hl) { DWRITE_TEXT_METRICS tm{}; hl->GetMetrics(&tm); hh = tm.height + 6.0f; }
            }
            const float card_h = 22.0f + 20.0f + 6.0f + hh + 24.0f;
            D2D1_RECT_F card{pane.left, y, pane.left + cw, y + card_h};
            fluent::draw_card(rt.dc.Get(), card, p, 8.0f);

            float ty = card.top + 11.0f;
            rt.dc->DrawTextW(title, static_cast<UINT32>(wcslen(title)), title_fmt.Get(),
                             D2D1::RectF(card.left + 14.0f, ty, card.right - 14.0f, ty + 20.0f), pri_b.Get());
            ty += 24.0f;
            if (hl) {
                rt.dc->DrawTextLayout(D2D1::Point2F(card.left + 14.0f, ty), hl.Get(), sec_b.Get());
                ty += hh;
            }
            out_cb = {card.left + 14.0f, ty, card.right - 14.0f, ty + 24.0f};
            fluent::draw_checkbox(rt.dc.Get(), *rc, icons, out_cb, cb_label, {.hovered = (hover_gen == id), .checked = checked}, p);
            y += card_h + 8.0f;
        };

        const std::string tm = settings->theme_mode();
        const wchar_t* tm_lbl = (tm == "dark") ? L"Dark" : ((tm == "light") ? L"Light" : L"System");
        draw_row_card(L"Appearance",
                      L"Choose a color theme. System follows Windows Dark/Light mode in real time.",
                      tm_lbl, 0, theme_combo_rect);

        const std::string wa = settings->wheel_action();
        const wchar_t* wa_lbl = (wa == "navigate") ? L"Navigate Images" : L"Zoom";
        draw_row_card(L"Mouse Wheel Action",
                      L"Select whether scrolling zooms the image or switches between images in the folder.",
                      wa_lbl, 1, wheel_combo_rect);

        draw_cb_card(L"Loop Navigation", L"",
                     L"Wrap around to the first image after the last image in a folder",
                     settings->loop_navigation(), 2, loop_cb_rect);

        draw_cb_card(L"Confirm Delete", L"",
                     L"Ask for confirmation before moving an image to the Recycle Bin",
                     settings->confirm_delete(), 3, confirm_cb_rect);

        draw_cb_card(L"Remember Window State",
                     L"When disabled, the viewer always opens maximized.",
                     L"Remember window size, position, and maximized state on exit",
                     settings->remember_window_state(), 4, remember_cb_rect);

        gen_content_h = (y - start_y) + 8.0f;
        fluent::draw_scrollbar_v(rt.dc.Get(), pane, gen_content_h, pane.bottom - pane.top, gen_scroll_y, dragging_gen_thumb, p, &gen_thumb_rect);
        rt.dc->PopAxisAlignedClip();
    }

    void paint_integration(D2D1_RECT_F pane, const ThemePalette& p) {
        ComPtr<ID2D1SolidColorBrush> pri_b, sec_b, div_b, hdr_b, hov_b;
        rt.dc->CreateSolidColorBrush(p.text_primary, &pri_b);
        rt.dc->CreateSolidColorBrush(p.text_secondary, &sec_b);
        rt.dc->CreateSolidColorBrush(p.border_subtle, &div_b);
        rt.dc->CreateSolidColorBrush(p.surface_toolbar, &hdr_b);
        rt.dc->CreateSolidColorBrush(p.surface_hover, &hov_b);

        auto help_fmt = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        if (help_fmt) help_fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        const wchar_t* help_txt = L"Manage per-user Windows file associations and Explorer 'Open with' entries (saved to HKCU without administrator rights). Uncheck items and click Apply to remove.";
        auto hl = rc->create_text_layout(help_txt, help_fmt.Get(), pane.right - pane.left, 100.0f);
        float help_h = 34.0f;
        if (hl) {
            DWRITE_TEXT_METRICS tm{};
            hl->GetMetrics(&tm);
            help_h = tm.height;
            rt.dc->DrawTextLayout(D2D1::Point2F(pane.left, pane.top + 4.0f), hl.Get(), sec_b.Get());
        }

        const float action_h = 30.0f;
        const float table_top = pane.top + 4.0f + help_h + 10.0f;
        const float table_bottom = pane.bottom - action_h - 10.0f;
        D2D1_RECT_F table{pane.left, table_top, pane.right, std::max(table_top + 100.0f, table_bottom)};
        fluent::draw_card(rt.dc.Get(), table, p, 8.0f);

        const float hdr_h = 36.0f;
        D2D1_RECT_F hdr{table.left + 1.0f, table.top + 1.0f, table.right - 1.0f, table.top + hdr_h};
        fluent::fill_rounded(rt.dc.Get(), hdr, 7.0f, p.surface_toolbar);
        rt.dc->FillRectangle(D2D1::RectF(hdr.left, hdr.bottom - 7.0f, hdr.right, hdr.bottom), hdr_b.Get());
        rt.dc->FillRectangle(D2D1::RectF(table.left + 1.0f, hdr.bottom, table.right - 1.0f, hdr.bottom + 1.0f), div_b.Get());

        const float tw = (table.right - table.left) - 36.0f;
        const float col1_w = tw * 0.50f;
        const float col2_w = tw * 0.25f;
        const float c1_x = table.left + 14.0f;
        const float c2_x = c1_x + col1_w;
        const float c3_x = c2_x + col2_w;

        auto hdr_l = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        auto hdr_c = rc->create_text_format(12.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        rt.dc->DrawTextW(L"File Type", 9, hdr_l.Get(), D2D1::RectF(c1_x, hdr.top, c2_x, hdr.bottom), sec_b.Get());
        rt.dc->DrawTextW(L"Association", 11, hdr_c.Get(), D2D1::RectF(c2_x, hdr.top, c3_x, hdr.bottom), sec_b.Get());
        rt.dc->DrawTextW(L"Open with", 9, hdr_c.Get(), D2D1::RectF(c3_x, hdr.top, c3_x + col2_w, hdr.bottom), sec_b.Get());

        int_body_rect = {table.left + 1.0f, hdr.bottom + 1.0f, table.right - 1.0f, table.bottom - 5.0f};
        const float row_h = 34.0f;
        int_content_h = static_cast<float>(kSupportedExtensions.size()) * row_h + 4.0f;
        const float vp_h = std::max(1.0f, int_body_rect.bottom - int_body_rect.top);
        int_scroll_y = std::clamp(int_scroll_y, 0.0f, std::max(0.0f, int_content_h - vp_h));

        rt.dc->PushAxisAlignedClip(int_body_rect, D2D1_ANTIALIAS_MODE_ALIASED);
        auto ext_fmt = rc->create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

        for (int i = 0; i < static_cast<int>(kSupportedExtensions.size()); ++i) {
            const float ry = int_body_rect.top + i * row_h - int_scroll_y;
            if (ry + row_h < int_body_rect.top || ry > int_body_rect.bottom) continue;

            D2D1_RECT_F row{int_body_rect.left, ry, int_body_rect.right - 8.0f, ry + row_h};
            if (i == hover_row) {
                rt.dc->FillRectangle(row, hov_b.Get());
            }
            rt.dc->FillRectangle(D2D1::RectF(row.left, row.bottom - 1.0f, int_body_rect.right, row.bottom), div_b.Get());

            std::wstring ext(kSupportedExtensions[i]);
            std::wstring upper = ext;
            for (wchar_t& ch : upper) if (ch >= L'a' && ch <= L'z') ch = static_cast<wchar_t>(ch - L'a' + L'A');
            rt.dc->DrawTextW(upper.c_str(), static_cast<UINT32>(upper.size()), ext_fmt.Get(),
                             D2D1::RectF(c1_x, ry, c2_x, ry + row_h), pri_b.Get());

            fluent::draw_checkbox(rt.dc.Get(), *rc, icons, D2D1::RectF(c2_x, ry, c3_x, ry + row_h), L"",
                                  {.hovered = (i == hover_row && hover_int_col == 0), .checked = assoc_checked.contains(ext)}, p);
            fluent::draw_checkbox(rt.dc.Get(), *rc, icons, D2D1::RectF(c3_x, ry, c3_x + col2_w, ry + row_h), L"",
                                  {.hovered = (i == hover_row && hover_int_col == 1), .checked = ow_checked.contains(ext)}, p);
        }

        fluent::draw_scrollbar_v(
            rt.dc.Get(),
            D2D1::RectF(int_body_rect.right - 8.0f, int_body_rect.top, int_body_rect.right - 2.0f, int_body_rect.bottom),
            int_content_h, vp_h, int_scroll_y, dragging_int_thumb, p, &int_thumb_rect);
        rt.dc->PopAxisAlignedClip();

        const float by = pane.bottom - action_h;
        btn_default_apps = {pane.left, by, pane.left + 112.0f, by + action_h};
        btn_apply = {pane.right - 84.0f, by, pane.right, by + action_h};
        btn_deselect_all = {btn_apply.left - 8.0f - 102.0f, by, btn_apply.left - 8.0f, by + action_h};
        btn_select_all = {btn_deselect_all.left - 8.0f - 90.0f, by, btn_deselect_all.left - 8.0f, by + action_h};

        fluent::draw_button(rt.dc.Get(), *rc, btn_default_apps, L"Default Apps", ButtonVariant::Secondary, {.hovered = (hover_int_btn == 0), .pressed = (pressed_int_btn == 0)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_select_all, L"Select All", ButtonVariant::Secondary, {.hovered = (hover_int_btn == 1), .pressed = (pressed_int_btn == 1)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_deselect_all, L"Deselect All", ButtonVariant::Secondary, {.hovered = (hover_int_btn == 2), .pressed = (pressed_int_btn == 2)}, p);
        fluent::draw_button(rt.dc.Get(), *rc, btn_apply, L"Apply", ButtonVariant::Primary, {.hovered = (hover_int_btn == 3), .pressed = (pressed_int_btn == 3)}, p);
    }

    void open_theme_dropdown() {
        const float scale = rt.dpi / 96.0f;
        POINT anchor{static_cast<LONG>(std::lround(theme_combo_rect.left * scale)),
                     static_cast<LONG>(std::lround((theme_combo_rect.bottom + 2.0f) * scale))};
        ::ClientToScreen(hwnd, &anchor);
        const std::string cur = settings->theme_mode();
        std::vector<PopupMenuItem> items = {
            {L"System", IconId::Edit, false, true, cur == "system"},
            {L"Dark", IconId::Edit, false, true, cur == "dark"},
            {L"Light", IconId::Edit, false, true, cur == "light"},
        };
        int sel = show_fluent_popup_menu(hwnd, *rc, theme_mgr->palette(), items, anchor, false, 160);
        if (sel == 0) { settings->set_theme_mode("system"); theme_mgr->set_mode("system"); }
        else if (sel == 1) { settings->set_theme_mode("dark"); theme_mgr->set_mode("dark"); }
        else if (sel == 2) { settings->set_theme_mode("light"); theme_mgr->set_mode("light"); }
        ::InvalidateRect(hwnd, nullptr, FALSE);
    }

    void open_wheel_dropdown() {
        const float scale = rt.dpi / 96.0f;
        POINT anchor{static_cast<LONG>(std::lround(wheel_combo_rect.left * scale)),
                     static_cast<LONG>(std::lround((wheel_combo_rect.bottom + 2.0f) * scale))};
        ::ClientToScreen(hwnd, &anchor);
        const std::string cur = settings->wheel_action();
        std::vector<PopupMenuItem> items = {
            {L"Zoom", IconId::Edit, false, true, cur == "zoom"},
            {L"Navigate Images", IconId::Edit, false, true, cur == "navigate"},
        };
        int sel = show_fluent_popup_menu(hwnd, *rc, theme_mgr->palette(), items, anchor, false, 160);
        if (sel == 0) settings->set_wheel_action("zoom");
        else if (sel == 1) settings->set_wheel_action("navigate");
        ::InvalidateRect(hwnd, nullptr, FALSE);
    }

    void apply_integration() {
        std::vector<std::wstring> a_list(assoc_checked.begin(), assoc_checked.end());
        std::vector<std::wstring> ow_list(ow_checked.begin(), ow_checked.end());
        auto [saved_a, saved_ow] = file_assoc->apply_associations(a_list, ow_list);
        if (saved_a.empty() && saved_ow.empty()) {
            show_notice_dialog(hwnd, *rc, *theme_mgr, L"Integration Updated",
                               L"Cleared all Windows file associations and Open with entries.");
        } else {
            std::wstring msg = L"Applied " + std::to_wstring(saved_a.size()) +
                               (saved_a.size() == 1 ? L" file association and " : L" file associations and ") +
                               std::to_wstring(saved_ow.size()) +
                               (saved_ow.size() == 1 ? L" Open with entry." : L" Open with entries.");
            auto overridden = file_assoc->get_extensions_overridden_by_user_choice(saved_a);
            if (!overridden.empty()) {
                std::wstring list;
                for (size_t i = 0; i < overridden.size(); ++i) {
                    if (i > 0) list += L", ";
                    std::wstring u = overridden[i];
                    for (wchar_t& c : u) if (c >= L'a' && c <= L'z') c = static_cast<wchar_t>(c - L'a' + L'A');
                    list += u;
                }
                msg += L"\n\nWindows currently assigns " + list +
                       L" to another default app. Click 'Default Apps' (or right-click -> Open with -> Always use this app) to set Viewra as the Windows default.";
            }
            show_notice_dialog(hwnd, *rc, *theme_mgr, L"Integration Applied", msg);
        }
        ::InvalidateRect(hwnd, nullptr, FALSE);
    }
};

LRESULT CALLBACK settings_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* st = reinterpret_cast<SettingsState*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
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
        case WM_KILLFOCUS: {
            const bool had_press = (st->pressed_tab != -1 || st->pressed_gen != -1 || st->pressed_int_btn != -1 || st->pressed_int_row != -1);
            if (st->dragging_int_thumb || st->dragging_gen_thumb || had_press) {
                st->dragging_int_thumb = false;
                st->dragging_gen_thumb = false;
                st->clear_press_state();
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        }
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            ::BeginPaint(hwnd, &ps);
            st->paint();
            ::EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_ERASEBKGND:
            return 1;
        case WM_GETMINMAXINFO: {
            const UINT wdpi = ::GetDpiForWindow(hwnd);
            const float mscale = static_cast<float>(wdpi > 0 ? wdpi : 96u) / 96.0f;
            auto* mmi = reinterpret_cast<MINMAXINFO*>(lp);
            mmi->ptMinTrackSize.x = static_cast<LONG>(std::lround(520.0f * mscale));
            mmi->ptMinTrackSize.y = static_cast<LONG>(std::lround(540.0f * mscale));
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

            if (st->dragging_gen_thumb) {
                const float track_h = std::max(1.0f, (st->gen_view_rect.bottom - st->gen_view_rect.top) - 4.0f);
                const float thumb_h = std::max(1.0f, st->gen_thumb_rect.bottom - st->gen_thumb_rect.top);
                const float vp_h = std::max(1.0f, st->gen_view_rect.bottom - st->gen_view_rect.top);
                const float max_s = std::max(0.0f, st->gen_content_h - vp_h);
                float frac = std::clamp((y - st->gen_view_rect.top - 2.0f - st->gen_thumb_offset) / std::max(1.0f, track_h - thumb_h), 0.0f, 1.0f);
                st->gen_scroll_y = frac * max_s;
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }

            if (st->dragging_int_thumb) {
                const float track_h = std::max(1.0f, (st->int_body_rect.bottom - st->int_body_rect.top) - 4.0f);
                const float thumb_h = std::max(1.0f, st->int_thumb_rect.bottom - st->int_thumb_rect.top);
                const float vp_h = std::max(1.0f, st->int_body_rect.bottom - st->int_body_rect.top);
                const float max_s = std::max(0.0f, st->int_content_h - vp_h);
                float frac = std::clamp((y - st->int_body_rect.top - 2.0f - st->int_thumb_offset) / std::max(1.0f, track_h - thumb_h), 0.0f, 1.0f);
                st->int_scroll_y = frac * max_s;
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }

            bool dirty = false;
            int nt = -1;
            for (int i = 0; i < static_cast<int>(st->tab_rects.size()); ++i) {
                if (rect_contains(st->tab_rects[i], x, y)) { nt = i; break; }
            }
            if (nt != st->hover_tab) { st->hover_tab = nt; dirty = true; }

            bool pointer = (nt >= 0);
            if (st->active_tab == 0) {
                int ng = -1;
                if (rect_contains(st->gen_view_rect, x, y)) {
                    if (rect_contains(st->theme_combo_rect, x, y)) ng = 0;
                    else if (rect_contains(st->wheel_combo_rect, x, y)) ng = 1;
                    else if (rect_contains(st->loop_cb_rect, x, y)) ng = 2;
                    else if (rect_contains(st->confirm_cb_rect, x, y)) ng = 3;
                    else if (rect_contains(st->remember_cb_rect, x, y)) ng = 4;
                }
                if (ng != st->hover_gen) { st->hover_gen = ng; dirty = true; }
                if (ng >= 0) pointer = true;
            } else {
                int nr = -1;
                int nc = -1;
                if (rect_contains(st->int_body_rect, x, y) && x < st->int_body_rect.right - 10.0f) {
                    int idx = static_cast<int>((y - st->int_body_rect.top + st->int_scroll_y) / 34.0f);
                    if (idx >= 0 && idx < static_cast<int>(kSupportedExtensions.size())) {
                        nr = idx;
                        nc = st->hit_test_integration_checkbox(idx, x, y);
                    }
                }
                if (nr != st->hover_row || nc != st->hover_int_col) {
                    st->hover_row = nr;
                    st->hover_int_col = nc;
                    dirty = true;
                }
                int nb = -1;
                if (rect_contains(st->btn_default_apps, x, y)) nb = 0;
                else if (rect_contains(st->btn_select_all, x, y)) nb = 1;
                else if (rect_contains(st->btn_deselect_all, x, y)) nb = 2;
                else if (rect_contains(st->btn_apply, x, y)) nb = 3;
                if (nb != st->hover_int_btn) { st->hover_int_btn = nb; dirty = true; }
                if (nc >= 0 || nb >= 0) pointer = true;
            }

            if (dirty) ::InvalidateRect(hwnd, nullptr, FALSE);
            st->cursor = pointer ? IDC_HAND : IDC_ARROW;
            ::SetCursor(::LoadCursorW(nullptr, st->cursor));
            return 0;
        }
        case WM_MOUSELEAVE:
            st->tracking_leave = false;
            if (st->hover_tab != -1 || st->hover_gen != -1 || st->hover_row != -1 || st->hover_int_col != -1 || st->hover_int_btn != -1) {
                st->hover_tab = -1;
                st->hover_gen = -1;
                st->hover_row = -1;
                st->hover_int_col = -1;
                st->hover_int_btn = -1;
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        case WM_LBUTTONDOWN: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            st->clear_press_state();

            if (st->active_tab == 0 && rect_contains(st->gen_thumb_rect, x, y)) {
                st->dragging_gen_thumb = true;
                st->gen_thumb_offset = y - st->gen_thumb_rect.top;
                ::SetCapture(hwnd);
                return 0;
            }
            if (st->active_tab == 1 && rect_contains(st->int_thumb_rect, x, y)) {
                st->dragging_int_thumb = true;
                st->int_thumb_offset = y - st->int_thumb_rect.top;
                ::SetCapture(hwnd);
                return 0;
            }

            for (int i = 0; i < static_cast<int>(st->tab_rects.size()); ++i) {
                if (rect_contains(st->tab_rects[i], x, y)) {
                    st->pressed_tab = i;
                    return 0;
                }
            }

            if (st->active_tab == 0) {
                if (rect_contains(st->gen_view_rect, x, y)) {
                    if (rect_contains(st->theme_combo_rect, x, y)) st->pressed_gen = 0;
                    else if (rect_contains(st->wheel_combo_rect, x, y)) st->pressed_gen = 1;
                    else if (rect_contains(st->loop_cb_rect, x, y)) st->pressed_gen = 2;
                    else if (rect_contains(st->confirm_cb_rect, x, y)) st->pressed_gen = 3;
                    else if (rect_contains(st->remember_cb_rect, x, y)) st->pressed_gen = 4;
                    if (st->pressed_gen != -1) ::InvalidateRect(hwnd, nullptr, FALSE);
                }
            } else {
                if (rect_contains(st->int_body_rect, x, y) && x < st->int_body_rect.right - 10.0f) {
                    int idx = static_cast<int>((y - st->int_body_rect.top + st->int_scroll_y) / 34.0f);
                    int col = st->hit_test_integration_checkbox(idx, x, y);
                    if (col >= 0) {
                        st->pressed_int_row = idx;
                        st->pressed_int_col = col;
                    }
                } else {
                    if (rect_contains(st->btn_default_apps, x, y)) st->pressed_int_btn = 0;
                    else if (rect_contains(st->btn_select_all, x, y)) st->pressed_int_btn = 1;
                    else if (rect_contains(st->btn_deselect_all, x, y)) st->pressed_int_btn = 2;
                    else if (rect_contains(st->btn_apply, x, y)) st->pressed_int_btn = 3;
                    if (st->pressed_int_btn != -1) ::InvalidateRect(hwnd, nullptr, FALSE);
                }
            }
            return 0;
        }
        case WM_LBUTTONUP: {
            if (st->dragging_gen_thumb || st->dragging_int_thumb) {
                st->dragging_gen_thumb = false;
                st->dragging_int_thumb = false;
                if (::GetCapture() == hwnd) ::ReleaseCapture();
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }

            // Require a matching WM_LBUTTONDOWN on this Settings dialog so an orphan WM_LBUTTONUP
            // (e.g. after dismissing or selecting from an overlapping dropdown popup) never clicks through.
            const int p_tab = st->pressed_tab;
            const int p_gen = st->pressed_gen;
            const int p_btn = st->pressed_int_btn;
            const int p_row = st->pressed_int_row;
            const int p_col = st->pressed_int_col;
            st->clear_press_state();
            if (p_tab == -1 && p_gen == -1 && p_btn == -1 && p_row == -1) {
                return 0;
            }

            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;

            if (p_tab >= 0 && p_tab < static_cast<int>(st->tab_rects.size()) &&
                rect_contains(st->tab_rects[static_cast<size_t>(p_tab)], x, y)) {
                st->active_tab = p_tab;
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }

            if (st->active_tab == 0 && p_gen >= 0) {
                if (rect_contains(st->gen_view_rect, x, y)) {
                    if (p_gen == 0 && rect_contains(st->theme_combo_rect, x, y)) {
                        ::InvalidateRect(hwnd, nullptr, FALSE);
                        st->open_theme_dropdown();
                        return 0;
                    }
                    if (p_gen == 1 && rect_contains(st->wheel_combo_rect, x, y)) {
                        ::InvalidateRect(hwnd, nullptr, FALSE);
                        st->open_wheel_dropdown();
                        return 0;
                    }
                    if (p_gen == 2 && rect_contains(st->loop_cb_rect, x, y)) { st->settings->set_loop_navigation(!st->settings->loop_navigation()); ::InvalidateRect(hwnd, nullptr, FALSE); return 0; }
                    if (p_gen == 3 && rect_contains(st->confirm_cb_rect, x, y)) { st->settings->set_confirm_delete(!st->settings->confirm_delete()); ::InvalidateRect(hwnd, nullptr, FALSE); return 0; }
                    if (p_gen == 4 && rect_contains(st->remember_cb_rect, x, y)) { st->settings->set_remember_window_state(!st->settings->remember_window_state()); ::InvalidateRect(hwnd, nullptr, FALSE); return 0; }
                }
                ::InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }

            if (st->active_tab == 1) {
                if (p_row >= 0 && rect_contains(st->int_body_rect, x, y) && x < st->int_body_rect.right - 10.0f) {
                    int idx = static_cast<int>((y - st->int_body_rect.top + st->int_scroll_y) / 34.0f);
                    int col = st->hit_test_integration_checkbox(idx, x, y);
                    if (idx == p_row && col == p_col) {
                        std::wstring ext(kSupportedExtensions[idx]);
                        if (col == 0) {
                            if (st->assoc_checked.contains(ext)) st->assoc_checked.erase(ext);
                            else st->assoc_checked.insert(ext);
                            ::InvalidateRect(hwnd, nullptr, FALSE);
                            return 0;
                        }
                        if (col == 1) {
                            if (st->ow_checked.contains(ext)) st->ow_checked.erase(ext);
                            else st->ow_checked.insert(ext);
                            ::InvalidateRect(hwnd, nullptr, FALSE);
                            return 0;
                        }
                    }
                }
                if (p_btn == 0 && rect_contains(st->btn_default_apps, x, y)) {
                    ::InvalidateRect(hwnd, nullptr, FALSE);
                    if (!win32::FileAssociationManager::open_windows_default_apps()) {
                        show_notice_dialog(hwnd, *st->rc, *st->theme_mgr, L"Default Apps",
                                           L"Could not open Windows Default Apps settings.", true);
                    }
                    return 0;
                }
                if (p_btn == 1 && rect_contains(st->btn_select_all, x, y)) {
                    for (auto e : kSupportedExtensions) { st->assoc_checked.insert(std::wstring(e)); st->ow_checked.insert(std::wstring(e)); }
                    ::InvalidateRect(hwnd, nullptr, FALSE);
                    return 0;
                }
                if (p_btn == 2 && rect_contains(st->btn_deselect_all, x, y)) {
                    st->assoc_checked.clear();
                    st->ow_checked.clear();
                    ::InvalidateRect(hwnd, nullptr, FALSE);
                    return 0;
                }
                if (p_btn == 3 && rect_contains(st->btn_apply, x, y)) {
                    ::InvalidateRect(hwnd, nullptr, FALSE);
                    st->apply_integration();
                    return 0;
                }
                ::InvalidateRect(hwnd, nullptr, FALSE);
            }
            return 0;
        }
        case WM_MOUSEWHEEL: {
            int delta = GET_WHEEL_DELTA_WPARAM(wp);
            if (st->active_tab == 0) {
                float vp_h = std::max(1.0f, st->gen_view_rect.bottom - st->gen_view_rect.top);
                st->gen_scroll_y = std::clamp(st->gen_scroll_y - (delta / 120.0f) * 36.0f, 0.0f, std::max(0.0f, st->gen_content_h - vp_h));
            } else {
                float vp_h = std::max(1.0f, st->int_body_rect.bottom - st->int_body_rect.top);
                st->int_scroll_y = std::clamp(st->int_scroll_y - (delta / 120.0f) * 36.0f, 0.0f, std::max(0.0f, st->int_content_h - vp_h));
            }
            ::InvalidateRect(hwnd, nullptr, FALSE);
            return 0;
        }
        case WM_KEYDOWN:
            if (wp == VK_ESCAPE) { st->done = true; return 0; }
            break;
        case WM_CLOSE:
            st->done = true;
            return 0;
    }
    return ::DefWindowProcW(hwnd, msg, wp, lp);
}

} // namespace

void show_notice_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    std::wstring_view title,
    std::wstring_view message,
    bool is_error,
    IconId icon
) {
    run_notice_modal(owner, rc, theme_mgr, title, message, is_error, false, icon);
}

bool show_confirm_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    std::wstring_view title,
    std::wstring_view message
) {
    return run_notice_modal(owner, rc, theme_mgr, title, message, true, true, IconId::Delete);
}

void show_settings_dialog(
    HWND owner,
    RenderContext& rc,
    ThemeManager& theme_mgr,
    win32::SettingsManager& settings,
    win32::FileAssociationManager& file_assoc
) {
    static bool reg = false;
    if (!reg) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = &settings_wnd_proc;
        wc.hInstance = ::GetModuleHandleW(nullptr);
        wc.hCursor = ::LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kSettingsDlgClass;
        wc.hIcon = ::LoadIconW(wc.hInstance, MAKEINTRESOURCEW(101));
        ::RegisterClassExW(&wc);
        reg = true;
    }

    SettingsState st;
    st.rc = &rc;
    st.theme_mgr = &theme_mgr;
    st.settings = &settings;
    st.file_assoc = &file_assoc;
    auto [reg_a, reg_ow] = file_assoc.get_integration_state();
    st.assoc_checked = std::move(reg_a);
    st.ow_checked = std::move(reg_ow);

    const float dpi = static_cast<float>(owner ? ::GetDpiForWindow(owner) : 96u);
    const float scale = dpi / 96.0f;
    RECT wr{0, 0, static_cast<LONG>(std::lround(560.0f * scale)), static_cast<LONG>(std::lround(620.0f * scale))};
    const DWORD style = WS_OVERLAPPEDWINDOW & ~(WS_MINIMIZEBOX | WS_MAXIMIZEBOX);
    ::AdjustWindowRectExForDpi(&wr, style, FALSE, 0, static_cast<UINT>(dpi));

    st.hwnd = ::CreateWindowExW(
        0, kSettingsDlgClass, L"Settings", style,
        CW_USEDEFAULT, CW_USEDEFAULT, wr.right - wr.left, wr.bottom - wr.top,
        owner, nullptr, ::GetModuleHandleW(nullptr), nullptr);
    if (!st.hwnd) return;

    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&st));
    theme_mgr.apply_window_titlebar(st.hwnd);
    theme_mgr.add_listener(&st, [&](const ThemePalette&) {
        if (st.hwnd) ::InvalidateRect(st.hwnd, nullptr, FALSE);
    });
    center_over_owner(st.hwnd, owner, wr.right - wr.left, wr.bottom - wr.top);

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
    if (owner && ::IsWindow(owner)) ::EnableWindow(owner, TRUE);
    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, 0);
    ::DestroyWindow(st.hwnd);
    st.icons.clear();
    st.rt.reset();
    if (owner && ::IsWindow(owner)) ::SetActiveWindow(owner);
}

} // namespace viewra::ui
