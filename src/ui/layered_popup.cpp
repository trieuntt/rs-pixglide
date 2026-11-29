#include "ui/layered_popup.hpp"
#include "ui/fluent_widgets.hpp"

#include <windowsx.h>
#include <algorithm>
#include <cmath>
#include <cstring>

using Microsoft::WRL::ComPtr;

namespace viewra::ui {
namespace {

constexpr UINT_PTR kTipHideTimerId = 9001;
constexpr wchar_t kToolTipClass[] = L"ViewraFluentToolTip";
constexpr wchar_t kPopupMenuClass[] = L"ViewraFluentPopupMenu";

float dpi_for_hwnd(HWND hwnd) {
    UINT d = hwnd ? ::GetDpiForWindow(hwnd) : 96u;
    return static_cast<float>(d > 0 ? d : 96u);
}

RECT monitor_work_area_for_point(POINT pt) {
    HMONITOR mon = ::MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (mon && ::GetMonitorInfoW(mon, &mi)) {
        return mi.rcWork;
    }
    return {0, 0, ::GetSystemMetrics(SM_CXSCREEN), ::GetSystemMetrics(SM_CYSCREEN)};
}

} // namespace

void LayeredSurface::reset() noexcept {
    if (dc_) dc_->SetTarget(nullptr);
    stage_.Reset();
    target_.Reset();
    dc_.Reset();
    device_gen_ = 0;
    cached_w_ = 0;
    cached_h_ = 0;
    cached_dpi_ = 0.0f;
}

bool LayeredSurface::render_to_hwnd(
    HWND hwnd,
    RenderContext& rc,
    int screen_x,
    int screen_y,
    int logical_w,
    int logical_h,
    float dpi,
    const std::function<void(ID2D1DeviceContext5* dc, float w, float h)>& paint_fn
) {
    if (!hwnd || !rc.valid() || logical_w <= 0 || logical_h <= 0) return false;

    const float scale = dpi / 96.0f;
    const int px_w = std::max(1, static_cast<int>(std::lround(logical_w * scale)));
    const int px_h = std::max(1, static_cast<int>(std::lround(logical_h * scale)));

    if (!dc_ || device_gen_ != rc.device_generation()) {
        reset();
        if (FAILED(rc.d2d_device()->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &dc_))) {
            return false;
        }
        device_gen_ = rc.device_generation();
    }

    if (!target_ || !stage_ || cached_w_ != px_w || cached_h_ != px_h || std::abs(cached_dpi_ - dpi) > 0.01f) {
        dc_->SetTarget(nullptr);
        target_.Reset();
        stage_.Reset();

        D2D1_BITMAP_PROPERTIES1 target_props = D2D1::BitmapProperties1(
            D2D1_BITMAP_OPTIONS_TARGET,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            dpi, dpi);
        if (FAILED(dc_->CreateBitmap(D2D1::SizeU(px_w, px_h), nullptr, 0, &target_props, &target_))) {
            return false;
        }

        D2D1_BITMAP_PROPERTIES1 read_props = D2D1::BitmapProperties1(
            D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            dpi, dpi);
        if (FAILED(dc_->CreateBitmap(D2D1::SizeU(px_w, px_h), nullptr, 0, &read_props, &stage_))) {
            target_.Reset();
            return false;
        }

        cached_w_ = px_w;
        cached_h_ = px_h;
        cached_dpi_ = dpi;
    }

    dc_->SetTarget(target_.Get());
    dc_->SetDpi(dpi, dpi);
    rc.apply_crisp_text_params(dc_.Get(), hwnd, dpi, /*opaque_target=*/false);

    dc_->BeginDraw();
    dc_->Clear(D2D1::ColorF(0, 0, 0, 0));
    paint_fn(dc_.Get(), static_cast<float>(logical_w), static_cast<float>(logical_h));
    HRESULT hr = dc_->EndDraw();
    if (FAILED(hr)) {
        reset();
        return false;
    }

    if (FAILED(stage_->CopyFromBitmap(nullptr, target_.Get(), nullptr))) return false;
    D2D1_MAPPED_RECT mapped{};
    if (FAILED(stage_->Map(D2D1_MAP_OPTIONS_READ, &mapped))) return false;

    HDC screen_dc = ::GetDC(nullptr);
    HDC mem_dc = ::CreateCompatibleDC(screen_dc);
    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = px_w;
    bmi.bmiHeader.biHeight = -px_h; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* dib_bits = nullptr;
    HBITMAP hBmp = ::CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &dib_bits, nullptr, 0);
    if (hBmp && dib_bits) {
        const size_t row_bytes = static_cast<size_t>(px_w) * 4;
        for (int y = 0; y < px_h; ++y) {
            std::memcpy(static_cast<uint8_t*>(dib_bits) + static_cast<size_t>(y) * row_bytes,
                        mapped.bits + static_cast<size_t>(y) * mapped.pitch,
                        row_bytes);
        }
        HGDIOBJ old_obj = ::SelectObject(mem_dc, hBmp);
        POINT dst_pt{screen_x, screen_y};
        SIZE dst_sz{px_w, px_h};
        POINT src_pt{0, 0};
        BLENDFUNCTION bf{};
        bf.BlendOp = AC_SRC_OVER;
        bf.SourceConstantAlpha = 255;
        bf.AlphaFormat = AC_SRC_ALPHA;
        ::UpdateLayeredWindow(hwnd, screen_dc, &dst_pt, &dst_sz, mem_dc, &src_pt, 0, &bf, ULW_ALPHA);
        ::SelectObject(mem_dc, old_obj);
        ::DeleteObject(hBmp);
    }

    stage_->Unmap();
    ::DeleteDC(mem_dc);
    ::ReleaseDC(nullptr, screen_dc);
    return true;
}

// ---------------------------------------------------------------------------
// FluentToolTip
// ---------------------------------------------------------------------------

FluentToolTip::FluentToolTip(RenderContext& rc) : rc_(rc) {}

FluentToolTip::~FluentToolTip() {
    surface_.reset();
    if (hwnd_) {
        ::SetWindowLongPtrW(hwnd_, GWLP_USERDATA, 0);
        ::DestroyWindow(hwnd_);
        hwnd_ = nullptr;
    }
}

LRESULT CALLBACK FluentToolTip::wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* self = reinterpret_cast<FluentToolTip*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_TIMER && wp == kTipHideTimerId && self) {
        self->hide();
        return 0;
    }
    if (msg == WM_NCHITTEST) return HTTRANSPARENT;
    return ::DefWindowProcW(hwnd, msg, wp, lp);
}

void FluentToolTip::ensure_created() {
    if (hwnd_) return;
    static bool registered = false;
    if (!registered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = &FluentToolTip::wnd_proc;
        wc.hInstance = ::GetModuleHandleW(nullptr);
        wc.hCursor = ::LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kToolTipClass;
        ::RegisterClassExW(&wc);
        registered = true;
    }
    hwnd_ = ::CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        kToolTipClass, L"", WS_POPUP,
        0, 0, 1, 1, nullptr, nullptr, ::GetModuleHandleW(nullptr), nullptr);
    if (hwnd_) {
        ::SetWindowLongPtrW(hwnd_, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    }
}

void FluentToolTip::show_for_rect(
    HWND owner,
    const std::wstring& text,
    RECT control_screen_rect,
    const ThemePalette& palette
) {
    if (text.empty()) {
        hide();
        return;
    }
    ensure_created();
    if (!hwnd_) return;

    const float dpi = dpi_for_hwnd(owner);
    const float scale = dpi / 96.0f;
    constexpr float kMargin = 4.0f;
    constexpr float kPadX = 10.0f;
    constexpr float kPadY = 5.0f;
    constexpr float kRadius = 6.0f;

    auto fmt = rc_.create_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    auto layout = rc_.create_text_layout(text, fmt.Get(), 360.0f, 120.0f);
    if (!layout) return;
    DWRITE_TEXT_METRICS tm{};
    layout->GetMetrics(&tm);

    const int logical_w = static_cast<int>(std::ceil(tm.width + kPadX * 2.0f + kMargin * 2.0f + 2.0f));
    const int logical_h = static_cast<int>(std::ceil(tm.height + kPadY * 2.0f + kMargin * 2.0f + 2.0f));
    const int px_w = static_cast<int>(std::lround(logical_w * scale));
    const int px_h = static_cast<int>(std::lround(logical_h * scale));
    const int margin_px = static_cast<int>(std::lround(kMargin * scale));
    const int gap_px = static_cast<int>(std::lround(6.0f * scale));

    const int cx = (control_screen_rect.left + control_screen_rect.right) / 2;
    int sx = cx - px_w / 2;
    int sy = control_screen_rect.top - px_h + margin_px - gap_px;

    RECT work = monitor_work_area_for_point({cx, control_screen_rect.top});
    if (sy < work.top + 2) {
        sy = control_screen_rect.bottom - margin_px + gap_px;
    }
    sx = std::clamp(sx, static_cast<int>(work.left + 2), std::max<int>(work.left + 2, work.right - px_w - 2));
    sy = std::clamp(sy, static_cast<int>(work.top + 2), std::max<int>(work.top + 2, work.bottom - px_h - 2));

    surface_.render_to_hwnd(hwnd_, rc_, sx, sy, logical_w, logical_h, dpi, [&](ID2D1DeviceContext5* dc, float w, float h) {
        D2D1_RECT_F box{kMargin + 0.5f, kMargin + 0.5f, w - kMargin - 0.5f, h - kMargin - 0.5f};
        const float sa = (palette.is_dark ? 46.0f : 24.0f) / 255.0f;
        fluent::fill_rounded(dc, D2D1::RectF(box.left - 1.0f, box.top + 1.0f, box.right + 1.0f, box.bottom + 3.0f), kRadius + 1.0f, D2D1::ColorF(0, 0, 0, sa));
        fluent::fill_rounded(dc, D2D1::RectF(box.left, box.top + 1.0f, box.right, box.bottom + 1.0f), kRadius, D2D1::ColorF(0, 0, 0, sa));
        fluent::fill_rounded(dc, box, kRadius, palette.surface_card);
        fluent::stroke_rounded(dc, box, kRadius, palette.border_strong, 1.0f);

        ComPtr<ID2D1SolidColorBrush> fg;
        dc->CreateSolidColorBrush(palette.text_primary, &fg);
        if (fg && fmt) {
            D2D1_RECT_F tbox{box.left + kPadX, box.top + kPadY, box.right - kPadX, box.bottom - kPadY};
            dc->DrawTextW(text.c_str(), static_cast<UINT32>(text.size()), fmt.Get(), tbox, fg.Get());
        }
    });

    ::ShowWindow(hwnd_, SW_SHOWNOACTIVATE);
    ::SetTimer(hwnd_, kTipHideTimerId, 6000, nullptr);
    visible_ = true;
    last_text_ = text;
}

void FluentToolTip::hide() {
    if (hwnd_ && visible_) {
        ::KillTimer(hwnd_, kTipHideTimerId);
        ::ShowWindow(hwnd_, SW_HIDE);
    }
    visible_ = false;
}

// ---------------------------------------------------------------------------
// Modal Fluent Popup Menu (EditMenu & ComboBox Dropdown)
// ---------------------------------------------------------------------------

namespace {

struct PopupMenuState {
    RenderContext* rc = nullptr;
    const ThemePalette* palette = nullptr;
    const std::vector<PopupMenuItem>* items = nullptr;
    LayeredSurface surface;
    IconRenderer icons;
    HWND hwnd = nullptr;
    float dpi = 96.0f;
    int screen_x = 0;
    int screen_y = 0;
    int logical_w = 140;
    int logical_h = 40;
    float item_h = 32.0f;
    float margin = 4.0f;
    float pad = 4.0f;
    float radius = 8.0f;
    int hovered = -1;
    int chosen = -1;
    bool lbutton_pressed = false;
    bool done = false;
    LPCWSTR cursor = IDC_ARROW;

    void repaint() {
        surface.render_to_hwnd(hwnd, *rc, screen_x, screen_y, logical_w, logical_h, dpi, [&](ID2D1DeviceContext5* dc, float w, float h) {
            D2D1_RECT_F box{margin, margin, w - margin, h - margin};
            const float sa = (palette->is_dark ? 52.0f : 26.0f) / 255.0f;
            fluent::fill_rounded(dc, D2D1::RectF(box.left - 1.0f, box.top + 1.0f, box.right + 1.0f, box.bottom + 3.0f), radius + 1.0f, D2D1::ColorF(0, 0, 0, sa));
            fluent::fill_rounded(dc, box, radius, palette->surface_card);
            fluent::stroke_rounded(dc, box, radius, palette->border_strong, 1.0f);

            auto fmt = rc->create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            ComPtr<ID2D1SolidColorBrush> fg_b, dis_b;
            dc->CreateSolidColorBrush(palette->text_primary, &fg_b);
            dc->CreateSolidColorBrush(palette->text_disabled, &dis_b);

            float y = box.top + pad;
            for (int i = 0; i < static_cast<int>(items->size()); ++i) {
                const auto& it = (*items)[i];
                D2D1_RECT_F row{box.left + pad, y, box.right - pad, y + item_h};
                if (it.selected) {
                    fluent::fill_rounded(dc, row, 4.0f, palette->accent_subtle);
                    const float pill_cy = (row.top + row.bottom) * 0.5f;
                    fluent::fill_rounded(dc, D2D1::RectF(row.left + 2.0f, pill_cy - 8.0f, row.left + 5.0f, pill_cy + 8.0f), 1.5f, palette->accent);
                } else if (i == hovered && it.enabled) {
                    fluent::fill_rounded(dc, row, 4.0f, palette->surface_hover);
                }

                float text_left = row.left + 12.0f;
                if (it.has_icon) {
                    const float iy = (row.top + row.bottom) * 0.5f - 8.0f;
                    icons.draw_icon(dc, it.icon, D2D1::RectF(row.left + 10.0f, iy, row.left + 26.0f, iy + 16.0f),
                                    it.enabled ? palette->icon_toolbar : palette->text_disabled);
                    text_left = row.left + 34.0f;
                }

                D2D1_RECT_F tr{text_left, row.top, row.right - 10.0f, row.bottom};
                auto* brush = !it.enabled ? dis_b.Get() : fg_b.Get();
                if (fmt && brush) {
                    dc->DrawTextW(it.label.c_str(), static_cast<UINT32>(it.label.size()), fmt.Get(), tr, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
                y += item_h;
            }
        });
    }

    int hit_test_dip(float x, float y) const {
        const float top = margin + pad;
        if (x < margin + pad || x > logical_w - margin - pad || y < top) return -1;
        int idx = static_cast<int>((y - top) / item_h);
        if (idx < 0 || idx >= static_cast<int>(items->size())) return -1;
        return idx;
    }
};

LRESULT CALLBACK popup_menu_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* st = reinterpret_cast<PopupMenuState*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (!st) return ::DefWindowProcW(hwnd, msg, wp, lp);

    const float scale = st->dpi / 96.0f;
    switch (msg) {
        case WM_SETCURSOR:
            if (LOWORD(lp) == HTCLIENT) {
                ::SetCursor(::LoadCursorW(nullptr, st->cursor));
                return TRUE;
            }
            break;
        case WM_MOUSEMOVE: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            int idx = st->hit_test_dip(x, y);
            if (idx != st->hovered) {
                st->hovered = idx;
                st->repaint();
            }
            st->cursor = (idx >= 0 && (*st->items)[idx].enabled) ? IDC_HAND : IDC_ARROW;
            ::SetCursor(::LoadCursorW(nullptr, st->cursor));
            return 0;
        }
        case WM_LBUTTONDOWN:
        case WM_RBUTTONDOWN:
        case WM_MBUTTONDOWN: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            D2D1_RECT_F box{st->margin, st->margin, static_cast<float>(st->logical_w) - st->margin, static_cast<float>(st->logical_h) - st->margin};
            if (!rect_contains(box, x, y) || msg != WM_LBUTTONDOWN) {
                st->lbutton_pressed = false;
                st->done = true;
                return 0;
            }
            // Wait for WM_LBUTTONUP to commit the selection so the popup absorbs the matching
            // mouse-up and never leaks a click-through WM_LBUTTONUP to controls underneath.
            st->lbutton_pressed = true;
            int idx = st->hit_test_dip(x, y);
            if (idx != st->hovered) {
                st->hovered = idx;
                st->repaint();
            }
            return 0;
        }
        case WM_LBUTTONUP: {
            if (!st->lbutton_pressed) return 0;
            st->lbutton_pressed = false;
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            int idx = st->hit_test_dip(x, y);
            if (idx >= 0 && (*st->items)[idx].enabled) {
                st->chosen = idx;
            }
            st->done = true;
            return 0;
        }
        case WM_MOUSEWHEEL:
            st->done = true;
            return 0;
        case WM_KEYDOWN: {
            if (wp == VK_ESCAPE) {
                st->done = true;
                return 0;
            }
            if ((wp == VK_RETURN || wp == VK_SPACE) && st->hovered >= 0 && (*st->items)[st->hovered].enabled) {
                st->chosen = st->hovered;
                st->done = true;
                return 0;
            }
            if (wp == VK_DOWN || wp == VK_UP) {
                int n = static_cast<int>(st->items->size());
                if (n > 0) {
                    int dir = (wp == VK_DOWN) ? 1 : -1;
                    int cur = (st->hovered < 0) ? (dir > 0 ? -1 : 0) : st->hovered;
                    for (int step = 0; step < n; ++step) {
                        cur = (cur + dir + n) % n;
                        if ((*st->items)[cur].enabled) {
                            st->hovered = cur;
                            st->repaint();
                            break;
                        }
                    }
                }
                return 0;
            }
            break;
        }
        case WM_KILLFOCUS:
        case WM_CANCELMODE:
        case WM_CAPTURECHANGED:
        case WM_ACTIVATEAPP:
            if (msg != WM_ACTIVATEAPP || wp == FALSE) {
                st->done = true;
            }
            return 0;
    }
    return ::DefWindowProcW(hwnd, msg, wp, lp);
}

} // namespace

int show_fluent_popup_menu(
    HWND owner,
    RenderContext& rc,
    const ThemePalette& palette,
    const std::vector<PopupMenuItem>& items,
    POINT anchor_screen,
    bool open_upwards,
    int min_width_dip
) {
    if (items.empty()) return -1;

    static bool registered = false;
    if (!registered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = &popup_menu_wnd_proc;
        wc.hInstance = ::GetModuleHandleW(nullptr);
        wc.hCursor = ::LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kPopupMenuClass;
        ::RegisterClassExW(&wc);
        registered = true;
    }

    PopupMenuState st;
    st.rc = &rc;
    st.palette = &palette;
    st.items = &items;
    st.dpi = dpi_for_hwnd(owner);
    const float scale = st.dpi / 96.0f;

    float max_label = static_cast<float>(min_width_dip);
    bool any_icon = false;
    for (const auto& it : items) {
        if (it.has_icon) any_icon = true;
        float w = fluent::measure_text_width(rc, it.label, 13.0f, DWRITE_FONT_WEIGHT_NORMAL);
        max_label = std::max(max_label, w + (it.has_icon ? 56.0f : 28.0f));
    }
    st.item_h = any_icon ? 34.0f : 32.0f;
    st.logical_w = static_cast<int>(std::ceil(max_label + st.pad * 2.0f + st.margin * 2.0f));
    st.logical_h = static_cast<int>(std::ceil(st.item_h * items.size() + st.pad * 2.0f + st.margin * 2.0f));

    const int px_w = static_cast<int>(std::lround(st.logical_w * scale));
    const int px_h = static_cast<int>(std::lround(st.logical_h * scale));
    const int margin_px = static_cast<int>(std::lround(st.margin * scale));

    RECT work = monitor_work_area_for_point(anchor_screen);
    st.screen_x = anchor_screen.x - margin_px;
    st.screen_y = open_upwards ? (anchor_screen.y - px_h + margin_px) : (anchor_screen.y - margin_px);

    if (st.screen_y < work.top + 4) {
        st.screen_y = anchor_screen.y - margin_px;
    }
    if (st.screen_y + px_h > work.bottom - 4) {
        st.screen_y = std::max<int>(work.top + 4, work.bottom - px_h - 4);
    }
    st.screen_x = std::clamp(st.screen_x, static_cast<int>(work.left + 4), std::max<int>(work.left + 4, work.right - px_w - 4));

    st.hwnd = ::CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        kPopupMenuClass, L"", WS_POPUP,
        st.screen_x, st.screen_y, px_w, px_h,
        owner, nullptr, ::GetModuleHandleW(nullptr), nullptr);
    if (!st.hwnd) return -1;

    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&st));
    st.repaint();
    ::ShowWindow(st.hwnd, SW_SHOW);
    ::SetFocus(st.hwnd);
    ::SetCapture(st.hwnd);

    MSG msg{};
    BOOL gm = 0;
    while (!st.done && (gm = ::GetMessageW(&msg, nullptr, 0, 0)) > 0) {
        if (msg.message == WM_LBUTTONDOWN || msg.message == WM_RBUTTONDOWN ||
            msg.message == WM_MBUTTONDOWN || msg.message == WM_NCLBUTTONDOWN) {
            POINT pt{};
            ::GetCursorPos(&pt);
            RECT r{};
            ::GetWindowRect(st.hwnd, &r);
            if (!::PtInRect(&r, pt)) {
                st.done = true;
                break;
            }
        }
        ::TranslateMessage(&msg);
        ::DispatchMessageW(&msg);
    }
    if (gm == 0) {
        ::PostQuitMessage(static_cast<int>(msg.wParam));
    }

    if (::GetCapture() == st.hwnd) ::ReleaseCapture();
    ::SetWindowLongPtrW(st.hwnd, GWLP_USERDATA, 0);
    ::DestroyWindow(st.hwnd);
    st.icons.clear();
    st.surface.reset();
    if (owner && ::IsWindow(owner)) ::SetFocus(owner);
    return st.chosen;
}

} // namespace viewra::ui
