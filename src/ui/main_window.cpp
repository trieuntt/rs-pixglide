#include "ui/main_window.hpp"
#include "core/image_loader.hpp"
#include "core/image_ops.hpp"
#include "core/natural_sort.hpp"
#include "ui/edit_dialogs.hpp"
#include "ui/fluent_widgets.hpp"
#include "ui/settings_dialog.hpp"
#include "win32/ipc.hpp"
#include "win32/shell_ops.hpp"
#include "win32/win_utils.hpp"

#include <shellapi.h>
#include <windowsx.h>

#include <algorithm>
#include <cmath>
#include <ctime>

using Microsoft::WRL::ComPtr;

namespace viewra::ui {
namespace {

constexpr wchar_t kMainWndClass[] = L"ViewraMainWindow";
constexpr float kToolbarHeight = 42.0f;

constexpr UINT kMsgImageLoaded = WM_APP + 10;
constexpr UINT kMsgImageFailed = WM_APP + 11;
constexpr UINT kMsgRotationSaved = WM_APP + 12;

constexpr UINT_PTR kTimerZoom = 1;
constexpr UINT_PTR kTimerSpinner = 2;
constexpr UINT_PTR kTimerToast = 3;
constexpr UINT_PTR kTimerAnim = 4;
constexpr UINT_PTR kTimerTooltip = 5;

struct LoadedPayload {
    std::filesystem::path path;
    LoadedImage loaded;
};
struct FailedPayload {
    std::filesystem::path path;
    std::string error;
};
struct RotatedPayload {
    std::filesystem::path path;
    bool ok = false;
    std::string message;
};

bool paths_equal_icase(const std::filesystem::path& a, const std::filesystem::path& b) noexcept {
    return ::_wcsicmp(a.c_str(), b.c_str()) == 0;
}

int64_t query_file_mtime_unix(const std::filesystem::path& path) noexcept {
    WIN32_FILE_ATTRIBUTE_DATA fad{};
    if (!::GetFileAttributesExW(path.c_str(), GetFileExInfoStandard, &fad)) return 0;
    ULARGE_INTEGER ft{};
    ft.LowPart = fad.ftLastWriteTime.dwLowDateTime;
    ft.HighPart = fad.ftLastWriteTime.dwHighDateTime;
    constexpr uint64_t kEpochDiff = 116444736000000000ULL;
    return (ft.QuadPart >= kEpochDiff) ? static_cast<int64_t>((ft.QuadPart - kEpochDiff) / 10000000ULL) : 0;
}

} // namespace

MainWindow::MainWindow(
    RenderContext& rc,
    win32::SettingsManager& settings,
    ThemeManager& theme_mgr,
    win32::FileAssociationManager& file_assoc,
    WorkerPool* shared_pool,
    std::function<void(MainWindow*)> on_closed
)
    : rc_(rc),
      settings_(settings),
      theme_mgr_(theme_mgr),
      file_assoc_(file_assoc),
      cache_manager_(shared_pool, 500),
      on_closed_(std::move(on_closed)),
      tooltip_(rc) {
    ::QueryPerformanceFrequency(&qpc_freq_);
    saved_placement_.length = sizeof(saved_placement_);
}

MainWindow::~MainWindow() {
    if (device_lost_listener_id_ != 0) {
        rc_.remove_device_lost_listener(device_lost_listener_id_);
        device_lost_listener_id_ = 0;
    }
    cache_manager_.shutdown();
    theme_mgr_.remove_listener(this);
    if (hwnd_ && ::IsWindow(hwnd_)) {
        theme_mgr_.untrack_window(hwnd_);
        ::SetWindowLongPtrW(hwnd_, GWLP_USERDATA, 0);
        ::DestroyWindow(hwnd_);
    }
    hwnd_ = nullptr;
    canvas_.clear();
    tooltip_.release_gpu_resources();
    icons_.clear();
    rt_.reset();
}

void MainWindow::invalidate() noexcept {
    if (hwnd_ && ::IsWindow(hwnd_)) {
        ::InvalidateRect(hwnd_, nullptr, FALSE);
    }
}

void MainWindow::handle_device_lost_recovery() {
    if (!hwnd_ || !::IsWindow(hwnd_)) return;
    if (!rc_.recover_device_lost(rt_.device_generation)) return;
    // If our listener was not triggered because another window already rebuilt the device, rebuild locally
    if (rt_.device_generation != rc_.device_generation() || !rt_.valid()) {
        icons_.clear();
        canvas_.release_gpu_resources();
        tooltip_.release_gpu_resources();
        rt_.reset();
        RECT cr{};
        ::GetClientRect(hwnd_, &cr);
        const float dpi = static_cast<float>(::GetDpiForWindow(hwnd_));
        if (rc_.create_window_target(hwnd_, cr.right, cr.bottom, dpi, rt_)) {
            update_layout();
            canvas_.reupload_after_device_reset(rt_.dc.Get(), rc_);
            if (current_path_.has_value() && !canvas_.has_image()) {
                cache_manager_.load_image(*current_path_);
            }
            invalidate();
        }
    }
}

bool MainWindow::create_and_show(bool show) {
    static bool registered = false;
    if (!registered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_DBLCLKS;
        wc.lpfnWndProc = &MainWindow::wnd_proc;
        wc.hInstance = ::GetModuleHandleW(nullptr);
        wc.hIcon = ::LoadIconW(wc.hInstance, MAKEINTRESOURCEW(101));
        wc.hIconSm = static_cast<HICON>(::LoadImageW(wc.hInstance, MAKEINTRESOURCEW(101), IMAGE_ICON, 16, 16, LR_DEFAULTCOLOR));
        wc.hCursor = ::LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kMainWndClass;
        ::RegisterClassExW(&wc);
        registered = true;
    }

    const UINT sys_dpi = ::GetDpiForSystem();
    const float scale = static_cast<float>(sys_dpi) / 96.0f;
    const int init_w = static_cast<int>(std::lround(1120.0f * scale));
    const int init_h = static_cast<int>(std::lround(740.0f * scale));

    hwnd_ = ::CreateWindowExW(
        WS_EX_ACCEPTFILES,
        kMainWndClass,
        L"Viewra",
        WS_OVERLAPPEDWINDOW,
        CW_USEDEFAULT, CW_USEDEFAULT, init_w, init_h,
        nullptr, nullptr, ::GetModuleHandleW(nullptr), this);
    if (!hwnd_) return false;

    theme_mgr_.apply_window_titlebar(hwnd_);
    theme_mgr_.add_listener(this, [this](const ThemePalette&) {
        if (hwnd_) {
            tooltip_.hide();
            invalidate();
        }
    });

    device_lost_listener_id_ = rc_.add_device_lost_listener({
        .on_release = [this]() {
            icons_.clear();
            canvas_.release_gpu_resources();
            tooltip_.release_gpu_resources();
            rt_.reset();
        },
        .on_restore = [this]() {
            if (!hwnd_ || !::IsWindow(hwnd_)) return;
            RECT cr{};
            ::GetClientRect(hwnd_, &cr);
            const float dpi = static_cast<float>(::GetDpiForWindow(hwnd_));
            if (rc_.create_window_target(hwnd_, cr.right, cr.bottom, dpi, rt_)) {
                update_layout();
                canvas_.reupload_after_device_reset(rt_.dc.Get(), rc_);
                if (current_path_.has_value() && !canvas_.has_image()) {
                    cache_manager_.load_image(*current_path_);
                }
                invalidate();
            }
        }
    });

    // Wire async worker callbacks -> post safely to this HWND on UI thread
    HWND target_hwnd = hwnd_;
    cache_manager_.set_callbacks({
        .on_loaded = [target_hwnd](const std::filesystem::path& p, LoadedImage img) {
            auto* payload = new LoadedPayload{p, std::move(img)};
            if (!::PostMessageW(target_hwnd, kMsgImageLoaded, 0, reinterpret_cast<LPARAM>(payload))) {
                delete payload;
            }
        },
        .on_failed = [target_hwnd](const std::filesystem::path& p, const std::string& err) {
            auto* payload = new FailedPayload{p, err};
            if (!::PostMessageW(target_hwnd, kMsgImageFailed, 0, reinterpret_cast<LPARAM>(payload))) {
                delete payload;
            }
        },
        .on_rotated = [target_hwnd](const std::filesystem::path& p, bool ok, const std::string& msg) {
            auto* payload = new RotatedPayload{p, ok, msg};
            if (!::PostMessageW(target_hwnd, kMsgRotationSaved, 0, reinterpret_cast<LPARAM>(payload))) {
                delete payload;
            }
        }
    });

    RECT cr{};
    ::GetClientRect(hwnd_, &cr);
    const float dpi = static_cast<float>(::GetDpiForWindow(hwnd_));
    if (!rc_.create_window_target(hwnd_, cr.right, cr.bottom, dpi, rt_)) {
        ::DestroyWindow(hwnd_);
        hwnd_ = nullptr;
        return false;
    }

    if (show) {
        // Apply initial window state (Maximized by default, or restored if enabled)
        bool restored = false;
        if (settings_.remember_window_state()) {
            if (auto wp = settings_.window_placement()) {
                WINDOWPLACEMENT p = *wp;
                if (p.showCmd == SW_SHOWMINIMIZED) p.showCmd = SW_SHOWNORMAL;
                if (::SetWindowPlacement(hwnd_, &p)) {
                    restored = true;
                }
            }
        }
        if (!restored) {
            ::ShowWindow(hwnd_, SW_SHOWMAXIMIZED);
        }
    }

    theme_mgr_.apply_window_titlebar(hwnd_);
    update_layout();
    invalidate();
    if (show) {
        ::UpdateWindow(hwnd_);
    }
    return true;
}

void MainWindow::bring_to_front() {
    if (hwnd_) win32::activate_windows_window(hwnd_);
}

void MainWindow::close_window() {
    if (hwnd_ && ::IsWindow(hwnd_)) {
        ::PostMessageW(hwnd_, WM_CLOSE, 0, 0);
    }
}

LRESULT CALLBACK MainWindow::wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    MainWindow* self = nullptr;
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        self = static_cast<MainWindow*>(cs->lpCreateParams);
        ::SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        self->hwnd_ = hwnd;
    } else {
        self = reinterpret_cast<MainWindow*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }
    if (self) {
        return self->handle_message(msg, wp, lp);
    }
    return ::DefWindowProcW(hwnd, msg, wp, lp);
}

LRESULT MainWindow::handle_message(UINT msg, WPARAM wp, LPARAM lp) {
    const float scale = (rt_.dpi > 0.0f ? rt_.dpi : 96.0f) / 96.0f;

    switch (msg) {
        case WM_ERASEBKGND:
            return 1;
        case WM_SETCURSOR:
            if (LOWORD(lp) == HTCLIENT) {
                ::SetCursor(::LoadCursorW(nullptr, current_cursor_));
                return TRUE;
            }
            break;
        case WM_ACTIVATE:
            if (LOWORD(wp) == WA_INACTIVE) {
                tooltip_.hide();
                ::KillTimer(hwnd_, kTimerTooltip);
                tooltip_pending_tb_ = -1;
                tooltip_pending_info_close_ = false;
            }
            return 0;
        case WM_CAPTURECHANGED:
        case WM_CANCELMODE: {
            bool dirty = false;
            if (canvas_.is_panning()) {
                canvas_.end_pan();
                dirty = true;
            }
            if (pressed_tb_ != -1) {
                pressed_tb_ = -1;
                dirty = true;
            }
            info_panel_.cancel_drag(dirty);
            if (dirty) invalidate();
            return 0;
        }
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            ::BeginPaint(hwnd_, &ps);
            paint();
            ::EndPaint(hwnd_, &ps);
            return 0;
        }
        case WM_GETMINMAXINFO: {
            const UINT wdpi = hwnd_ ? ::GetDpiForWindow(hwnd_) : 96u;
            const float mscale = static_cast<float>(wdpi > 0 ? wdpi : 96u) / 96.0f;
            auto* mmi = reinterpret_cast<MINMAXINFO*>(lp);
            mmi->ptMinTrackSize.x = static_cast<LONG>(std::lround(480.0f * mscale));
            mmi->ptMinTrackSize.y = static_cast<LONG>(std::lround(360.0f * mscale));
            return 0;
        }
        case WM_SIZE: {
            if (wp != SIZE_MINIMIZED) {
                UINT pw = LOWORD(lp), ph = HIWORD(lp);
                if (pw > 0 && ph > 0) {
                    const float dpi = static_cast<float>(::GetDpiForWindow(hwnd_));
                    bool ok = !rt_.valid()
                                  ? rc_.create_window_target(hwnd_, pw, ph, dpi, rt_)
                                  : rc_.resize_window_target(rt_, pw, ph, dpi);
                    if (!ok) {
                        handle_device_lost_recovery();
                        return 0;
                    }
                    update_layout();
                    invalidate();
                }
            }
            return 0;
        }
        case WM_DPICHANGED: {
            const float new_dpi = static_cast<float>(HIWORD(wp));
            auto* suggested = reinterpret_cast<RECT*>(lp);
            ::SetWindowPos(hwnd_, nullptr, suggested->left, suggested->top,
                           suggested->right - suggested->left, suggested->bottom - suggested->top,
                           SWP_NOZORDER | SWP_NOACTIVATE);
            RECT cr{};
            ::GetClientRect(hwnd_, &cr);
            if (!rc_.resize_window_target(rt_, cr.right, cr.bottom, new_dpi)) {
                handle_device_lost_recovery();
                return 0;
            }
            icons_.clear();
            update_layout();
            invalidate();
            return 0;
        }
        case WM_SETTINGCHANGE: {
            if (lp && std::wstring_view(reinterpret_cast<const wchar_t*>(lp)) == L"ImmersiveColorSet") {
                theme_mgr_.on_system_theme_changed();
            }
            return 0;
        }
        case WM_DROPFILES: {
            HDROP drop = reinterpret_cast<HDROP>(wp);
            UINT count = ::DragQueryFileW(drop, 0xFFFFFFFF, nullptr, 0);
            for (UINT i = 0; i < count; ++i) {
                UINT len = ::DragQueryFileW(drop, i, nullptr, 0);
                if (len == 0) continue;
                std::wstring buf(len + 1, L'\0');
                ::DragQueryFileW(drop, i, buf.data(), len + 1);
                buf.resize(len);
                std::filesystem::path p(buf);
                std::error_code ec;
                if (is_supported_extension(p.extension().wstring()) && std::filesystem::is_regular_file(p, ec)) {
                    open_image(p);
                    break;
                }
            }
            ::DragFinish(drop);
            return 0;
        }
        case WM_MOUSEMOVE: {
            if (!tracking_mouse_leave_) {
                TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd_, 0};
                ::TrackMouseEvent(&tme);
                tracking_mouse_leave_ = true;
            }
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;

            if (canvas_.is_panning()) {
                if (canvas_.update_pan(x, y)) invalidate();
                current_cursor_ = canvas_.cursor_id();
                ::SetCursor(::LoadCursorW(nullptr, current_cursor_));
                return 0;
            }

            bool dirty = false;
            if (info_panel_.is_visible() && info_panel_.on_mouse_move(x, y, dirty)) {
                if (hovered_tb_ != -1) {
                    hovered_tb_ = -1;
                    tooltip_pending_tb_ = -1;
                    tooltip_.hide();
                    ::KillTimer(hwnd_, kTimerTooltip);
                    dirty = true;
                }
                const bool over_close = info_panel_.is_close_hovered();
                if (over_close != tooltip_pending_info_close_) {
                    tooltip_pending_info_close_ = over_close;
                    tooltip_.hide();
                    ::KillTimer(hwnd_, kTimerTooltip);
                    if (over_close) {
                        ::SetTimer(hwnd_, kTimerTooltip, 420, nullptr);
                    }
                }
                if (dirty) invalidate();
                current_cursor_ = info_panel_.cursor_at(x, y);
                ::SetCursor(::LoadCursorW(nullptr, current_cursor_));
                return 0;
            }

            if (tooltip_pending_info_close_) {
                tooltip_pending_info_close_ = false;
                tooltip_.hide();
                ::KillTimer(hwnd_, kTimerTooltip);
            }

            int ntb = -1;
            if (!is_fullscreen_ && rect_contains(toolbar_rect_, x, y)) {
                for (int i = 0; i < BtnCount; ++i) {
                    if (rect_contains(tb_rects_[i], x, y)) { ntb = i; break; }
                }
            }
            if (ntb != hovered_tb_) {
                hovered_tb_ = ntb;
                dirty = true;
                tooltip_.hide();
                ::KillTimer(hwnd_, kTimerTooltip);
                tooltip_pending_tb_ = ntb;
                if (ntb >= 0) {
                    ::SetTimer(hwnd_, kTimerTooltip, 420, nullptr);
                }
            }

            bool n_empty = is_empty_window() && rect_contains(empty_open_btn_, x, y);
            if (n_empty != hovered_empty_btn_) { hovered_empty_btn_ = n_empty; dirty = true; }

            if (dirty) invalidate();

            LPCWSTR cur = IDC_ARROW;
            if (ntb >= 0 && is_toolbar_btn_enabled(ntb)) cur = IDC_HAND;
            else if (n_empty) cur = IDC_HAND;
            else if (rect_contains(canvas_rect_, x, y) && canvas_.has_image()) cur = canvas_.cursor_id();
            current_cursor_ = cur;
            ::SetCursor(::LoadCursorW(nullptr, cur));
            return 0;
        }
        case WM_MOUSELEAVE: {
            tracking_mouse_leave_ = false;
            bool dirty = false;
            info_panel_.on_mouse_leave(dirty);
            if (hovered_tb_ != -1 || hovered_empty_btn_) {
                hovered_tb_ = -1;
                hovered_empty_btn_ = false;
                dirty = true;
            }
            tooltip_pending_tb_ = -1;
            tooltip_pending_info_close_ = false;
            tooltip_.hide();
            ::KillTimer(hwnd_, kTimerTooltip);
            if (dirty) invalidate();
            return 0;
        }
        case WM_LBUTTONDBLCLK: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;
            if (rect_contains(canvas_rect_, x, y) && canvas_.has_image()) {
                canvas_.camera().toggle_fit_actual(true);
                start_zoom_timer();
                invalidate();
                return 0;
            }
            // Outside the image canvas (e.g., rapid clicks on toolbar buttons or InfoPanel),
            // treat the second click of a double-click identically to a normal left-button press.
            [[fallthrough]];
        }
        case WM_LBUTTONDOWN: {
            tooltip_.hide();
            ::KillTimer(hwnd_, kTimerTooltip);
            tooltip_pending_tb_ = -1;
            tooltip_pending_info_close_ = false;
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;

            bool dirty = false;
            if (info_panel_.is_visible() && info_panel_.on_mouse_down(x, y, dirty)) {
                if (dirty) invalidate();
                ::SetCapture(hwnd_);
                return 0;
            }

            if (!is_fullscreen_ && rect_contains(toolbar_rect_, x, y)) {
                for (int i = 0; i < BtnCount; ++i) {
                    if (rect_contains(tb_rects_[i], x, y) && is_toolbar_btn_enabled(i)) {
                        pressed_tb_ = i;
                        invalidate();
                        ::SetCapture(hwnd_);
                        return 0;
                    }
                }
                return 0;
            }

            if (is_empty_window() && rect_contains(empty_open_btn_, x, y)) {
                open_file_dialog();
                return 0;
            }

            if (rect_contains(canvas_rect_, x, y) && canvas_.has_image()) {
                canvas_.begin_pan(x, y);
                if (canvas_.is_panning()) {
                    ::SetCapture(hwnd_);
                    current_cursor_ = canvas_.cursor_id();
                    ::SetCursor(::LoadCursorW(nullptr, current_cursor_));
                }
                stop_zoom_timer();
            }
            return 0;
        }
        case WM_LBUTTONUP: {
            float x = static_cast<float>(GET_X_LPARAM(lp)) / scale;
            float y = static_cast<float>(GET_Y_LPARAM(lp)) / scale;

            // Consume press/drag state BEFORE ReleaseCapture(), because ReleaseCapture()
            // synchronously sends WM_CAPTURECHANGED which cancels any still-active state.
            bool dirty = false;
            bool close_info = false;
            info_panel_.on_mouse_up(x, y, close_info, dirty);

            const bool was_panning = canvas_.is_panning();
            if (was_panning) {
                canvas_.end_pan();
            }

            const int clicked_tb = pressed_tb_;
            if (pressed_tb_ >= 0) {
                pressed_tb_ = -1;
                dirty = true;
            }

            // Release capture BEFORE invoking click actions (menus / modal dialogs / fullscreen)
            // so MainWindow never retains mouse capture while a popup or dialog is open.
            if (::GetCapture() == hwnd_) {
                ::ReleaseCapture();
            }

            if (was_panning) {
                current_cursor_ = canvas_.cursor_id();
                ::SetCursor(::LoadCursorW(nullptr, current_cursor_));
            }

            if (close_info) {
                toggle_info_panel();
                return 0;
            }

            if (clicked_tb >= 0 && rect_contains(tb_rects_[clicked_tb], x, y) && is_toolbar_btn_enabled(clicked_tb)) {
                handle_toolbar_click(clicked_tb);
            }
            if (dirty) invalidate();
            return 0;
        }
        case WM_MOUSEWHEEL: {
            tooltip_.hide();
            const int delta = GET_WHEEL_DELTA_WPARAM(wp);
            if (delta == 0) return 0;

            POINT pt{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
            ::ScreenToClient(hwnd_, &pt);
            const float x = static_cast<float>(pt.x) / scale;
            const float y = static_cast<float>(pt.y) / scale;

            if (info_panel_.is_visible() && rect_contains(info_panel_.bounds(), x, y)) {
                bool dirty = false;
                info_panel_.on_mouse_wheel(delta, dirty);
                if (dirty) invalidate();
                return 0;
            }

            const bool ctrl = (::GetKeyState(VK_CONTROL) & 0x8000) != 0;
            if (settings_.wheel_action() == "navigate" && !ctrl) {
                int step = wheel_nav_.add_delta(delta, static_cast<int64_t>(::GetTickCount64()));
                if (step != 0) navigate_step(step);
                return 0;
            }

            if (canvas_.has_image()) {
                if (canvas_.camera().wheel_zoom(delta, {x - canvas_rect_.left, y - canvas_rect_.top})) {
                    start_zoom_timer();
                    invalidate();
                }
            }
            return 0;
        }
        case WM_KEYDOWN: {
            tooltip_.hide();
            handle_keydown(wp);
            return 0;
        }
        case WM_TIMER: {
            if (wp == kTimerZoom) {
                LARGE_INTEGER now{};
                ::QueryPerformanceCounter(&now);
                double dt = static_cast<double>(now.QuadPart - zoom_last_qpc_.QuadPart) /
                            std::max(1.0, static_cast<double>(qpc_freq_.QuadPart));
                zoom_last_qpc_ = now;
                if (!canvas_.camera().step_animation(dt)) {
                    stop_zoom_timer();
                }
                invalidate();
                return 0;
            }
            if (wp == kTimerSpinner) {
                spinner_angle_ = std::fmod(spinner_angle_ + 9.0f, 360.0f);
                invalidate();
                return 0;
            }
            if (wp == kTimerToast) {
                ::KillTimer(hwnd_, kTimerToast);
                toast_visible_ = false;
                invalidate();
                return 0;
            }
            if (wp == kTimerAnim) {
                const uint64_t now = ::GetTickCount64();
                if (canvas_.tick_animation(rt_.dc.Get(), rc_, now)) {
                    invalidate();
                }
                // Always re-arm for exact remaining delay (prevents early-wakeup double-delay stalls)
                if (canvas_.is_playing_animation()) {
                    ::SetTimer(hwnd_, kTimerAnim, canvas_.next_animation_delay_ms(now), nullptr);
                } else {
                    ::KillTimer(hwnd_, kTimerAnim);
                }
                return 0;
            }
            if (wp == kTimerTooltip) {
                ::KillTimer(hwnd_, kTimerTooltip);
                if (tooltip_pending_info_close_ && info_panel_.is_visible() && info_panel_.is_close_hovered()) {
                    const auto r = info_panel_.close_button_rect();
                    POINT tl{static_cast<LONG>(std::lround(r.left * scale)), static_cast<LONG>(std::lround(r.top * scale))};
                    POINT br{static_cast<LONG>(std::lround(r.right * scale)), static_cast<LONG>(std::lround(r.bottom * scale))};
                    ::ClientToScreen(hwnd_, &tl);
                    ::ClientToScreen(hwnd_, &br);
                    tooltip_.show_for_rect(hwnd_, L"Close Properties (I)", {tl.x, tl.y, br.x, br.y}, theme_mgr_.palette());
                } else if (hovered_tb_ >= 0 && hovered_tb_ == tooltip_pending_tb_) {
                    const auto& r = tb_rects_[hovered_tb_];
                    POINT tl{static_cast<LONG>(std::lround(r.left * scale)), static_cast<LONG>(std::lround(r.top * scale))};
                    POINT br{static_cast<LONG>(std::lround(r.right * scale)), static_cast<LONG>(std::lround(r.bottom * scale))};
                    ::ClientToScreen(hwnd_, &tl);
                    ::ClientToScreen(hwnd_, &br);
                    tooltip_.show_for_rect(hwnd_, toolbar_tooltip(hovered_tb_), {tl.x, tl.y, br.x, br.y}, theme_mgr_.palette());
                }
                return 0;
            }
            break;
        }
        case kMsgImageLoaded: {
            std::unique_ptr<LoadedPayload> payload(reinterpret_cast<LoadedPayload*>(lp));
            if (payload) on_image_loaded_ui(std::move(payload->path), std::move(payload->loaded));
            return 0;
        }
        case kMsgImageFailed: {
            std::unique_ptr<FailedPayload> payload(reinterpret_cast<FailedPayload*>(lp));
            if (payload) on_image_load_failed_ui(std::move(payload->path), std::move(payload->error));
            return 0;
        }
        case kMsgRotationSaved: {
            std::unique_ptr<RotatedPayload> payload(reinterpret_cast<RotatedPayload*>(lp));
            if (payload) on_rotation_saved_ui(std::move(payload->path), payload->ok, std::move(payload->message));
            return 0;
        }
        case WM_CLOSE: {
            // Defer close if a modal dialog or popup is currently on the call stack (prevents UAF!)
            if (modal_depth_ > 0) {
                close_pending_ = true;
                return 0;
            }
            if (settings_.remember_window_state()) {
                if (is_fullscreen_) toggle_fullscreen();
                WINDOWPLACEMENT wp_save{};
                wp_save.length = sizeof(wp_save);
                if (::GetWindowPlacement(hwnd_, &wp_save)) {
                    settings_.set_window_placement(wp_save);
                }
            }
            set_loading(false);
            stop_zoom_timer();
            ::KillTimer(hwnd_, kTimerAnim);
            ::KillTimer(hwnd_, kTimerToast);
            ::KillTimer(hwnd_, kTimerTooltip);
            tooltip_.hide();
            canvas_.clear();
            cache_manager_.shutdown();
            theme_mgr_.remove_listener(this);
            theme_mgr_.untrack_window(hwnd_);
            if (device_lost_listener_id_ != 0) {
                rc_.remove_device_lost_listener(device_lost_listener_id_);
                device_lost_listener_id_ = 0;
            }
            ::DestroyWindow(hwnd_);
            return 0;
        }
        case WM_NCDESTROY: {
            HWND closing_hwnd = hwnd_;
            MSG pending{};
            while (::PeekMessageW(&pending, closing_hwnd, kMsgImageLoaded, kMsgRotationSaved, PM_REMOVE)) {
                if (pending.message == kMsgImageLoaded) delete reinterpret_cast<LoadedPayload*>(pending.lParam);
                else if (pending.message == kMsgImageFailed) delete reinterpret_cast<FailedPayload*>(pending.lParam);
                else if (pending.message == kMsgRotationSaved) delete reinterpret_cast<RotatedPayload*>(pending.lParam);
            }
            ::SetWindowLongPtrW(closing_hwnd, GWLP_USERDATA, 0);
            hwnd_ = nullptr;
            tooltip_.release_gpu_resources();
            icons_.clear();
            rt_.reset();
            auto cb = std::move(on_closed_);
            if (cb) cb(this);
            return 0;
        }
    }
    return ::DefWindowProcW(hwnd_, msg, wp, lp);
}

void MainWindow::update_layout() {
    if (!rt_.valid()) return;
    const float scale = (rt_.dpi > 0.0f ? rt_.dpi : 96.0f) / 96.0f;
    auto snap = [scale](float v) noexcept { return std::round(v * scale) / scale; };

    const float w = static_cast<float>(rt_.pixel_width) * 96.0f / rt_.dpi;
    const float h = static_cast<float>(rt_.pixel_height) * 96.0f / rt_.dpi;

    const float tb_h = is_fullscreen_ ? 0.0f : kToolbarHeight;
    const float work_h = snap(std::max(1.0f, h - tb_h));
    const float info_w = info_panel_.is_visible() ? InfoPanel::kWidth : 0.0f;

    canvas_rect_ = {0.0f, 0.0f, snap(std::max(1.0f, w - info_w)), work_h};
    canvas_.set_bounds(canvas_rect_);

    if (info_panel_.is_visible()) {
        info_panel_.set_bounds({canvas_rect_.right, 0.0f, w, work_h});
    }

    toolbar_rect_ = {0.0f, work_h, w, h};
    if (!is_fullscreen_) {
        const bool very_compact = (w < 510.0f);
        const bool compact = (w < 560.0f);
        const float gap = compact ? 2.0f : 6.0f;
        const float cy = toolbar_rect_.top + (h - work_h) * 0.5f;
        const float btn_sz = very_compact ? 30.0f : 32.0f;
        const float sep_w = 1.0f;
        const float pill_w = compact ? 48.0f : 52.0f;
        const float edge_pad = very_compact ? 4.0f : 8.0f;

        // Center cluster width: 9 icon buttons + 1 ZoomPill + 3 separators + 12 gaps
        const float center_w = 9.0f * btn_sz + pill_w + 3.0f * sep_w + 12.0f * gap;
        float x = snap(std::max(edge_pad, (w - center_w) * 0.5f));

        // Right cluster (always anchored right)
        const float right_w = 3.0f * btn_sz + 2.0f * gap;
        const float right_x = snap(w - edge_pad - right_w);
        if (x + center_w + 4.0f > right_x) {
            x = snap(std::max(edge_pad, right_x - center_w - 4.0f));
        }

        auto place_btn = [&](int id, float bw, float bh) {
            const float bx = snap(x);
            const float by = snap(cy - bh * 0.5f);
            tb_rects_[id] = {bx, by, snap(bx + bw), snap(by + bh)};
            x += bw + gap;
        };

        place_btn(BtnPrev, btn_sz, btn_sz);
        place_btn(BtnNext, btn_sz, btn_sz);
        x += sep_w + gap;
        place_btn(BtnZoomOut, btn_sz, btn_sz);
        place_btn(BtnZoomPill, pill_w, 30.0f);
        place_btn(BtnZoomIn, btn_sz, btn_sz);
        x += sep_w + gap;
        place_btn(BtnRotateLeft, btn_sz, btn_sz);
        place_btn(BtnRotateRight, btn_sz, btn_sz);
        place_btn(BtnEdit, btn_sz, btn_sz);
        x += sep_w + gap;
        place_btn(BtnExplorer, btn_sz, btn_sz);
        place_btn(BtnDelete, btn_sz, btn_sz);

        x = right_x;
        place_btn(BtnInfo, btn_sz, btn_sz);
        place_btn(BtnFullscreen, btn_sz, btn_sz);
        place_btn(BtnSettings, btn_sz, btn_sz);
    }

    const float ecx = snap((canvas_rect_.left + canvas_rect_.right) * 0.5f);
    const float ecy = snap((canvas_rect_.top + canvas_rect_.bottom) * 0.5f);
    empty_open_btn_ = {snap(ecx - 86.0f), snap(ecy + 42.0f), snap(ecx + 86.0f), snap(ecy + 72.0f)};
}

void MainWindow::paint() {
    if (!rt_.valid()) {
        handle_device_lost_recovery();
        return;
    }
    const auto& p = theme_mgr_.palette();
    const float w = static_cast<float>(rt_.pixel_width) * 96.0f / rt_.dpi;
    const float h = static_cast<float>(rt_.pixel_height) * 96.0f / rt_.dpi;

    rt_.dc->BeginDraw();
    canvas_.paint(rt_.dc.Get(), p);

    if (is_empty_window()) {
        paint_empty_overlay(p);
    }

    if (is_loading_) {
        D2D1_POINT_2F center{
            (canvas_rect_.left + canvas_rect_.right) * 0.5f,
            (canvas_rect_.top + canvas_rect_.bottom) * 0.5f};
        fluent::draw_loading_spinner(rt_.dc.Get(), rc_, center, spinner_angle_, p);
    }

    if (toast_visible_ && !toast_text_.empty()) {
        fluent::draw_toast_pill(rt_.dc.Get(), rc_, canvas_rect_, toast_text_, p);
    }

    if (info_panel_.is_visible()) {
        info_panel_.paint(rt_.dc.Get(), rc_, icons_, p);
    }

    if (!is_fullscreen_) {
        paint_toolbar(w, h, p);
    }

    HRESULT hr = rt_.dc->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET) {
        handle_device_lost_recovery();
        return;
    }
    const bool use_vsync = zoom_timer_active_ || is_loading_;
    hr = rc_.present(rt_, use_vsync);
    if (hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        handle_device_lost_recovery();
    }
}

void MainWindow::paint_empty_overlay(const ThemePalette& p) {
    const float cx = (canvas_rect_.left + canvas_rect_.right) * 0.5f;
    const float cy = (canvas_rect_.top + canvas_rect_.bottom) * 0.5f;

    icons_.draw_icon(rt_.dc.Get(), IconId::ImagePlaceholder,
                     D2D1::RectF(cx - 24.0f, cy - 72.0f, cx + 24.0f, cy - 24.0f), p.text_secondary);

    ComPtr<ID2D1SolidColorBrush> pri_b, sec_b;
    rt_.dc->CreateSolidColorBrush(p.text_primary, &pri_b);
    rt_.dc->CreateSolidColorBrush(p.text_secondary, &sec_b);

    auto t_fmt = rc_.create_text_format(18.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    auto h_fmt = rc_.create_text_format(13.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    if (t_fmt && pri_b) {
        rt_.dc->DrawTextW(L"No Image Open", 13, t_fmt.Get(), D2D1::RectF(cx - 200.0f, cy - 14.0f, cx + 200.0f, cy + 12.0f), pri_b.Get());
    }
    if (h_fmt && sec_b) {
        rt_.dc->DrawTextW(L"Drop an image anywhere or open one from disk", 44, h_fmt.Get(),
                          D2D1::RectF(cx - 240.0f, cy + 14.0f, cx + 240.0f, cy + 36.0f), sec_b.Get());
    }

    fluent::draw_button(rt_.dc.Get(), rc_, empty_open_btn_, L"Open Image (Ctrl+O)",
                        ButtonVariant::Primary, {.hovered = hovered_empty_btn_}, p);
}

void MainWindow::paint_toolbar(float w, float h, const ThemePalette& p) {
    const float scale = (rt_.dpi > 0.0f ? rt_.dpi : 96.0f) / 96.0f;
    const float px1 = 1.0f / scale;
    auto snap = [scale](float v) noexcept { return std::round(v * scale) / scale; };

    ComPtr<ID2D1SolidColorBrush> bg_b, div_b, meta_b;
    rt_.dc->CreateSolidColorBrush(p.surface_toolbar, &bg_b);
    rt_.dc->CreateSolidColorBrush(p.border_subtle, &div_b);
    rt_.dc->CreateSolidColorBrush(p.text_secondary, &meta_b);

    rt_.dc->FillRectangle(toolbar_rect_, bg_b.Get());
    rt_.dc->FillRectangle(D2D1::RectF(0.0f, toolbar_rect_.top, w, toolbar_rect_.top + px1), div_b.Get());

    // Left metadata label (hidden when w < 720px per responsive spec, ellipsis-trimmed cleanly)
    if (w >= 720.0f) {
        std::wstring meta = build_toolbar_meta_text();
        if (!meta.empty()) {
            auto fmt = rc_.create_ellipsis_text_format(12.0f, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if (fmt && meta_b) {
                D2D1_RECT_F mr{snap(12.0f), snap(toolbar_rect_.top), snap(std::max(12.0f, tb_rects_[BtnPrev].left - 8.0f)), snap(h)};
                rt_.dc->DrawTextW(meta.c_str(), static_cast<UINT32>(meta.size()), fmt.Get(), mr, meta_b.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    auto draw_sep_between = [&](int left_btn, int right_btn) {
        const float sx = snap((tb_rects_[left_btn].right + tb_rects_[right_btn].left) * 0.5f);
        rt_.dc->FillRectangle(D2D1::RectF(sx, snap(toolbar_rect_.top + 10.0f), sx + px1, snap(h - 10.0f)), div_b.Get());
    };
    draw_sep_between(BtnNext, BtnZoomOut);
    draw_sep_between(BtnZoomIn, BtnRotateLeft);
    draw_sep_between(BtnEdit, BtnExplorer);

    auto draw_ic = [&](int id, IconId ic, bool danger = false, bool checked = false, bool accent_chk = false) {
        WidgetState st{
            .hovered = (hovered_tb_ == id),
            .pressed = (pressed_tb_ == id),
            .disabled = !is_toolbar_btn_enabled(id),
            .checked = checked,
        };
        fluent::draw_icon_button(rt_.dc.Get(), icons_, tb_rects_[id], ic, 16.0f, st, p, danger, accent_chk);
    };

    draw_ic(BtnPrev, IconId::Prev);
    draw_ic(BtnNext, IconId::Next);
    draw_ic(BtnZoomOut, IconId::ZoomOut);

    const int pct = std::max(1, static_cast<int>(std::lround(canvas_.camera().zoom_factor() * 100.0)));
    std::wstring ztxt = std::to_wstring(pct) + L"%";
    fluent::draw_button(rt_.dc.Get(), rc_, tb_rects_[BtnZoomPill], ztxt, ButtonVariant::ZoomPill,
                        {.hovered = (hovered_tb_ == BtnZoomPill), .pressed = (pressed_tb_ == BtnZoomPill), .disabled = !canvas_.has_image()}, p);

    draw_ic(BtnZoomIn, IconId::ZoomIn);
    draw_ic(BtnRotateLeft, IconId::RotateLeft);
    draw_ic(BtnRotateRight, IconId::RotateRight);
    draw_ic(BtnEdit, IconId::Edit);
    draw_ic(BtnExplorer, IconId::Explorer);
    draw_ic(BtnDelete, IconId::Delete, true);

    draw_ic(BtnInfo, IconId::Info, false, info_panel_.is_visible(), true);
    draw_ic(BtnFullscreen, is_fullscreen_ ? IconId::ExitFullscreen : IconId::Fullscreen, false, is_fullscreen_, true);
    draw_ic(BtnSettings, IconId::Settings);
}

std::wstring MainWindow::build_toolbar_meta_text() const {
    const int total = static_cast<int>(image_list_.size());
    std::wstring prefix;
    if (total > 0 && current_index_ >= 0 && current_index_ < total) {
        prefix = std::to_wstring(current_index_ + 1) + L" / " + std::to_wstring(total) + L"  •  ";
    }
    if (!current_path_.has_value()) {
        if (current_meta_.has_value() && canvas_.has_image()) {
            const auto& m = *current_meta_;
            return win32::utf8_to_wide(m.image_format) + L"  •  " +
                   std::to_wstring(m.width) + L" × " + std::to_wstring(m.height) + L"  •  " +
                   win32::utf8_to_wide(format_file_size(m.file_size));
        }
        return {};
    }
    if (!current_meta_.has_value()) {
        if (is_loading_) {
            std::wstring ext = current_path_->extension().wstring();
            if (!ext.empty() && ext[0] == L'.') ext.erase(ext.begin());
            for (wchar_t& c : ext) if (c >= L'a' && c <= L'z') c = static_cast<wchar_t>(c - L'a' + L'A');
            return prefix + (ext.empty() ? L"IMAGE" : ext) + L"  •  Loading...";
        }
        return {};
    }
    const auto& m = *current_meta_;
    std::wstring ext = current_path_->extension().wstring();
    if (!ext.empty() && ext[0] == L'.') ext.erase(ext.begin());
    for (wchar_t& c : ext) if (c >= L'a' && c <= L'z') c = static_cast<wchar_t>(c - L'a' + L'A');
    if (ext.empty()) ext = win32::utf8_to_wide(m.image_format);
    return prefix + ext + L"  •  " +
           std::to_wstring(m.width) + L" × " + std::to_wstring(m.height) + L"  •  " +
           win32::utf8_to_wide(format_file_size(m.file_size));
}

bool MainWindow::is_toolbar_btn_enabled(int id) const {
    const bool has_img = canvas_.has_image();
    const bool has_file = current_path_.has_value();
    const bool has_multi = image_list_.size() > 1;
    switch (id) {
        case BtnPrev:
        case BtnNext: return has_multi;
        case BtnZoomOut: return canvas_.camera().can_zoom_out();
        case BtnZoomPill: return has_img;
        case BtnZoomIn: return canvas_.camera().can_zoom_in();
        case BtnRotateLeft:
        case BtnRotateRight:
        case BtnEdit: return has_img;
        case BtnExplorer: return has_file;
        case BtnDelete: return has_file && !is_loading_;
        default: return true;
    }
}

std::wstring MainWindow::toolbar_tooltip(int id) const {
    switch (id) {
        case BtnPrev: return L"Previous Image (Left)";
        case BtnNext: return L"Next Image (Right)";
        case BtnZoomOut: return L"Zoom Out (-)";
        case BtnZoomPill: return L"Toggle Fit / 100% (0 / 1)";
        case BtnZoomIn: return L"Zoom In (+)";
        case BtnRotateLeft: return L"Rotate Left (Shift+R)";
        case BtnRotateRight: return L"Rotate Right (R)";
        case BtnEdit: return L"Edit & Tools";
        case BtnExplorer: return L"Show in folder";
        case BtnDelete: return L"Move to Recycle Bin (Delete)";
        case BtnInfo: return L"Image Properties (I)";
        case BtnFullscreen: return L"Toggle Fullscreen (F11)";
        case BtnSettings: return L"Settings (Ctrl+,)";
        default: return {};
    }
}

void MainWindow::handle_toolbar_click(int id) {
    switch (id) {
        case BtnPrev: navigate_step(-1); break;
        case BtnNext: navigate_step(1); break;
        case BtnZoomOut: canvas_.camera().zoom_out(true); start_zoom_timer(); invalidate(); break;
        case BtnZoomPill: canvas_.camera().toggle_fit_actual(true); start_zoom_timer(); invalidate(); break;
        case BtnZoomIn: canvas_.camera().zoom_in(true); start_zoom_timer(); invalidate(); break;
        case BtnRotateLeft: rotate_current(-1); break;
        case BtnRotateRight: rotate_current(1); break;
        case BtnEdit: open_edit_menu(); break;
        case BtnExplorer: show_in_explorer(); break;
        case BtnDelete: delete_current_image(); break;
        case BtnInfo: toggle_info_panel(); break;
        case BtnFullscreen: toggle_fullscreen(); break;
        case BtnSettings: open_settings_dialog(); break;
        default: break;
    }
}

void MainWindow::handle_keydown(WPARAM vk) {
    const bool alt = (::GetKeyState(VK_MENU) & 0x8000) != 0;
    if (alt) return;
    const bool ctrl = (::GetKeyState(VK_CONTROL) & 0x8000) != 0;
    const bool shift = (::GetKeyState(VK_SHIFT) & 0x8000) != 0;

    if (ctrl && shift && vk == 'S') { save_image_as(); return; }
    if (ctrl && !shift) {
        switch (vk) {
            case 'O': open_file_dialog(); return;
            case 'R': open_resize_dialog(); return;
            case 'K': open_crop_dialog(); return;
            case 'E': open_transform_dialog(); return;
            case VK_OEM_COMMA: open_settings_dialog(); return;
            case 'C': copy_action(); return;
            case 'V': paste_from_clipboard(); return;
            case '0': case VK_NUMPAD0: canvas_.camera().fit_to_window(true); start_zoom_timer(); invalidate(); return;
            case '1': case VK_NUMPAD1: canvas_.camera().zoom_actual_size(true); start_zoom_timer(); invalidate(); return;
            case VK_OEM_PLUS: case VK_ADD: canvas_.camera().zoom_in(true); start_zoom_timer(); invalidate(); return;
            case VK_OEM_MINUS: case VK_SUBTRACT: canvas_.camera().zoom_out(true); start_zoom_timer(); invalidate(); return;
            default: break;
        }
    }
    if (!ctrl) {
        switch (vk) {
            case VK_LEFT: navigate_step(-1); return;
            case VK_RIGHT: navigate_step(1); return;
            case VK_HOME: navigate_first(); return;
            case VK_END: navigate_last(); return;
            case '0': case VK_NUMPAD0: canvas_.camera().fit_to_window(true); start_zoom_timer(); invalidate(); return;
            case '1': case VK_NUMPAD1: canvas_.camera().zoom_actual_size(true); start_zoom_timer(); invalidate(); return;
            case VK_OEM_PLUS: case VK_ADD: canvas_.camera().zoom_in(true); start_zoom_timer(); invalidate(); return;
            case VK_OEM_MINUS: case VK_SUBTRACT: canvas_.camera().zoom_out(true); start_zoom_timer(); invalidate(); return;
            case 'R': rotate_current(shift ? -1 : 1); return;
            case VK_DELETE: delete_current_image(); return;
            case 'I': toggle_info_panel(); return;
            case VK_F11: toggle_fullscreen(); return;
            case VK_ESCAPE: handle_escape(); return;
            default: break;
        }
    }
}

void MainWindow::open_image(const std::filesystem::path& path) {
    std::error_code ec;
    auto target = std::filesystem::weakly_canonical(path, ec);
    if (ec) target = path;
    if (!std::filesystem::is_regular_file(target, ec)) {
        show_toast(L"Image file not found.");
        return;
    }

    settings_.set_last_directory(target.parent_path().wstring());
    auto folder = scan_directory(target.parent_path());
    auto it = std::find_if(folder.begin(), folder.end(), [&](const auto& p) { return paths_equal_icase(p, target); });
    if (it != folder.end()) {
        current_index_ = static_cast<int>(std::distance(folder.begin(), it));
    } else {
        folder.push_back(target);
        current_index_ = static_cast<int>(folder.size()) - 1;
    }
    image_list_ = std::move(folder);
    load_current_index();
}

void MainWindow::load_current_index() {
    stop_zoom_timer();
    if (image_list_.empty() || current_index_ < 0 || current_index_ >= static_cast<int>(image_list_.size())) {
        set_loading(false);
        current_path_.reset();
        current_meta_.reset();
        canvas_.clear();
        ::KillTimer(hwnd_, kTimerAnim);
        info_panel_.set_metadata(std::nullopt);
        ::SetWindowTextW(hwnd_, L"Viewra");
        invalidate();
        return;
    }

    const auto& target = image_list_[static_cast<size_t>(current_index_)];
    current_path_ = target;
    current_meta_.reset();
    ::SetWindowTextW(hwnd_, target.filename().c_str());
    canvas_.clear();
    ::KillTimer(hwnd_, kTimerAnim);
    info_panel_.set_metadata(std::nullopt);
    set_loading(true);
    invalidate();
    cache_manager_.load_image(target);
}

void MainWindow::on_image_loaded_ui(std::filesystem::path path, LoadedImage loaded) {
    if (!current_path_.has_value() || !paths_equal_icase(*current_path_, path)) return;
    set_loading(false);
    current_meta_ = loaded.metadata;
    if (loaded.metadata.has_value() && loaded.metadata->is_animated && loaded.anim_frames.size() > 1) {
        canvas_.set_animated_image(rt_.dc.Get(), rc_, loaded.image, std::move(loaded.anim_frames), true);
        sync_anim_timer();
    } else {
        canvas_.set_image(rt_.dc.Get(), rc_, loaded.image, true, false);
    }
    info_panel_.set_metadata(current_meta_);
    invalidate();
}

void MainWindow::on_image_load_failed_ui(std::filesystem::path path, std::string error) {
    if (!current_path_.has_value() || !paths_equal_icase(*current_path_, path)) return;
    set_loading(false);
    current_meta_.reset();
    canvas_.clear();
    info_panel_.set_metadata(std::nullopt);
    invalidate();
    show_toast(error.empty() ? L"Failed to load image." : win32::utf8_to_wide(error), 3200);
}

void MainWindow::on_rotation_saved_ui(std::filesystem::path path, bool ok, std::string message) {
    if (!current_path_.has_value() || !paths_equal_icase(*current_path_, path)) return;
    if (!ok && !message.empty()) {
        show_toast(win32::utf8_to_wide(message), 2800);
    } else if (ok && current_meta_.has_value()) {
        std::error_code ec;
        if (auto sz = std::filesystem::file_size(path, ec); !ec) {
            current_meta_->file_size = sz;
        }
        if (int64_t mt = query_file_mtime_unix(path); mt > 0) {
            current_meta_->modified_timestamp = mt;
        }
        info_panel_.set_metadata(current_meta_);
        invalidate();
    }
}

void MainWindow::navigate_step(int step) {
    const int total = static_cast<int>(image_list_.size());
    if (total <= 1) return;
    int next = current_index_ + step;
    if (next < 0) {
        if (!settings_.loop_navigation()) {
            show_toast(L"This is the first image; no previous images.");
            return;
        }
        next = total - 1;
    } else if (next >= total) {
        if (!settings_.loop_navigation()) {
            show_toast(L"This is the last image; no more images.");
            return;
        }
        next = 0;
    }
    current_index_ = next;
    load_current_index();
}

void MainWindow::navigate_first() {
    if (image_list_.empty()) return;
    if (current_index_ == 0) {
        show_toast(L"This is the first image; no previous images.");
        return;
    }
    current_index_ = 0;
    load_current_index();
}

void MainWindow::navigate_last() {
    if (image_list_.empty()) return;
    int last = static_cast<int>(image_list_.size()) - 1;
    if (current_index_ == last) {
        show_toast(L"This is the last image; no more images.");
        return;
    }
    current_index_ = last;
    load_current_index();
}

void MainWindow::rotate_current(int delta_cw) {
    if (!canvas_.has_image()) return;
    canvas_.rotate_visual_90(delta_cw);
    if (current_path_.has_value()) {
        cache_manager_.request_rotation(*current_path_, delta_cw);
    }
    if (current_meta_.has_value() && ((delta_cw % 2) != 0)) {
        std::swap(current_meta_->width, current_meta_->height);
        info_panel_.set_metadata(current_meta_);
    }
    invalidate();
}

void MainWindow::open_file_dialog() {
    ModalGuard guard(*this);
    if (auto chosen = win32::open_image_file_dialog(hwnd_, settings_.last_directory())) {
        open_image(*chosen);
    }
}

bool MainWindow::prompt_save_as_buffer(const ImageBuffer& buf, const std::wstring& toast_prefix) {
    ModalGuard guard(*this);
    auto dest = win32::save_image_file_dialog(hwnd_, current_path_.has_value() ? &(*current_path_) : nullptr);
    if (!dest.has_value()) return false;

    HCURSOR prev_cur = ::SetCursor(::LoadCursorW(nullptr, IDC_WAIT));
    auto [ok, msg] = save_image_to_path(buf, *dest, 92, current_path_.has_value() ? &(*current_path_) : nullptr);
    ::SetCursor(prev_cur);
    if (!ok) {
        show_toast(win32::utf8_to_wide(msg), 3200);
        return false;
    }

    std::error_code ec;
    auto resolved = std::filesystem::weakly_canonical(*dest, ec);
    if (ec) resolved = *dest;
    if (!current_path_.has_value()) {
        open_image(resolved);
    } else if (paths_equal_icase(resolved, *current_path_)) {
        apply_saved_buffer_to_current(buf, resolved);
    } else if (paths_equal_icase(resolved.parent_path(), current_path_->parent_path())) {
        auto folder = scan_directory(current_path_->parent_path());
        auto it = std::find_if(folder.begin(), folder.end(), [&](const auto& p) { return paths_equal_icase(p, *current_path_); });
        if (it != folder.end()) {
            image_list_ = std::move(folder);
            current_index_ = static_cast<int>(std::distance(image_list_.begin(), it));
        }
    }
    show_toast(toast_prefix + L" \"" + dest->filename().wstring() + L"\".");
    return true;
}

void MainWindow::apply_saved_buffer_to_current(const ImageBuffer& buf, const std::filesystem::path& path) {
    canvas_.set_image(rt_.dc.Get(), rc_, buf, true, false);
    ::KillTimer(hwnd_, kTimerAnim);
    if (current_meta_.has_value()) {
        current_meta_->width = buf.width;
        current_meta_->height = buf.height;
        current_meta_->is_animated = false;
        std::error_code ec;
        if (auto sz = std::filesystem::file_size(path, ec); !ec) current_meta_->file_size = sz;
        current_meta_->modified_timestamp = static_cast<int64_t>(std::time(nullptr));
        for (auto& kv : current_meta_->exif_info) {
            if (kv.key == "Orientation") kv.value = "Normal (0°)";
        }
        info_panel_.set_metadata(current_meta_);
    }
    invalidate();
}

bool MainWindow::commit_edited_buffer(const ImageBuffer& edited, bool save_as, const std::wstring& action_label) {
    if (edited.empty()) return false;
    if (save_as || !current_path_.has_value()) {
        return prompt_save_as_buffer(edited, action_label + L" & saved as");
    }
    HCURSOR prev_cur = ::SetCursor(::LoadCursorW(nullptr, IDC_WAIT));
    cache_manager_.flush_pending_saves(true);
    auto [ok, msg] = save_image_to_path(edited, *current_path_, 92, &(*current_path_));
    ::SetCursor(prev_cur);
    if (!ok) {
        show_toast(win32::utf8_to_wide(msg), 3200);
        return false;
    }
    apply_saved_buffer_to_current(edited, *current_path_);
    show_toast(action_label + L" to " + std::to_wstring(edited.width) + L" × " + std::to_wstring(edited.height) + L" px.");
    return true;
}

void MainWindow::save_image_as() {
    if (!canvas_.has_image()) return;
    cache_manager_.flush_pending_saves(true);
    auto buf = canvas_.capture_current_buffer(rt_.dc.Get(), rc_);
    if (!buf.empty()) prompt_save_as_buffer(buf);
}

void MainWindow::open_edit_menu() {
    if (!canvas_.has_image()) return;
    int sel = -1;
    {
        ModalGuard guard(*this);
        const float scale = rt_.dpi / 96.0f;
        const auto& r = tb_rects_[BtnEdit];
        POINT anchor{static_cast<LONG>(std::lround(r.left * scale)),
                     static_cast<LONG>(std::lround((r.top - 4.0f) * scale))};
        ::ClientToScreen(hwnd_, &anchor);

        std::vector<PopupMenuItem> items = {
            {L"Save as...", IconId::SaveAs, true, true, false},
            {L"Resize...", IconId::Resize, true, true, false},
            {L"Crop...", IconId::Crop, true, true, false},
            {L"Transform...", IconId::Transform, true, true, false},
        };
        sel = show_fluent_popup_menu(hwnd_, rc_, theme_mgr_.palette(), items, anchor, true, 136);
        hovered_tb_ = -1;
        invalidate();
    }
    if (close_pending_) return;
    if (sel == 0) save_image_as();
    else if (sel == 1) open_resize_dialog();
    else if (sel == 2) open_crop_dialog();
    else if (sel == 3) open_transform_dialog();
}

void MainWindow::open_resize_dialog() {
    if (!canvas_.has_image()) return;
    ModalGuard guard(*this);
    const bool was_anim = canvas_.is_playing_animation();
    if (was_anim) {
        canvas_.set_animation_paused(true);
        sync_anim_timer();
    }

    const int orig_w = canvas_.effective_width();
    const int orig_h = canvas_.effective_height();
    if (orig_w <= 0 || orig_h <= 0) {
        if (was_anim) { canvas_.set_animation_paused(false); sync_anim_timer(); }
        return;
    }

    auto [allow_ow, reason] = current_path_.has_value()
                                  ? can_overwrite_in_place(*current_path_)
                                  : std::make_pair(false, std::string("Clipboard image has no source file; use Save As."));
    auto res = show_resize_dialog(hwnd_, rc_, theme_mgr_, orig_w, orig_h, allow_ow, win32::utf8_to_wide(reason));
    if (res.mode != EditSaveMode::Cancelled) {
        HCURSOR prev_cur = ::SetCursor(::LoadCursorW(nullptr, IDC_WAIT));
        cache_manager_.flush_pending_saves(true);
        auto buf = canvas_.capture_current_buffer(rt_.dc.Get(), rc_);
        if (!buf.empty()) {
            auto resized = resize_buffer_lanczos3(buf, res.width, res.height);
            ::SetCursor(prev_cur);
            commit_edited_buffer(resized, res.mode == EditSaveMode::SaveAs, L"Resized");
        } else {
            ::SetCursor(prev_cur);
        }
    }
    if (was_anim) {
        canvas_.set_animation_paused(false);
        sync_anim_timer();
    }
}

void MainWindow::open_crop_dialog() {
    if (!canvas_.has_image()) return;
    ModalGuard guard(*this);
    const bool was_anim = canvas_.is_playing_animation();
    if (was_anim) {
        canvas_.set_animation_paused(true);
        sync_anim_timer();
    }

    const int orig_w = canvas_.effective_width();
    const int orig_h = canvas_.effective_height();
    auto preview = canvas_.create_gpu_preview_bitmap(rc_, 1920);
    if (orig_w <= 0 || orig_h <= 0 || !preview) {
        if (was_anim) { canvas_.set_animation_paused(false); sync_anim_timer(); }
        return;
    }

    auto [allow_ow, reason] = current_path_.has_value()
                                  ? can_overwrite_in_place(*current_path_)
                                  : std::make_pair(false, std::string("Clipboard image has no source file; use Save As."));
    auto rebuild = [this]() { return canvas_.create_gpu_preview_bitmap(rc_, 1920); };
    auto res = show_crop_dialog(hwnd_, rc_, theme_mgr_, orig_w, orig_h, std::move(preview), rebuild, allow_ow, win32::utf8_to_wide(reason));
    if (res.mode != EditSaveMode::Cancelled) {
        HCURSOR prev_cur = ::SetCursor(::LoadCursorW(nullptr, IDC_WAIT));
        cache_manager_.flush_pending_saves(true);
        auto buf = canvas_.capture_current_buffer(rt_.dc.Get(), rc_);
        if (!buf.empty()) {
            auto cropped = crop_buffer(buf, res.x, res.y, res.width, res.height);
            ::SetCursor(prev_cur);
            commit_edited_buffer(cropped, res.mode == EditSaveMode::SaveAs, L"Cropped");
        } else {
            ::SetCursor(prev_cur);
        }
    }
    if (was_anim) {
        canvas_.set_animation_paused(false);
        sync_anim_timer();
    }
}

void MainWindow::open_transform_dialog() {
    if (!canvas_.has_image()) return;
    ModalGuard guard(*this);
    const bool was_anim = canvas_.is_playing_animation();
    if (was_anim) {
        canvas_.set_animation_paused(true);
        sync_anim_timer();
    }

    const int orig_w = canvas_.effective_width();
    const int orig_h = canvas_.effective_height();
    auto preview = canvas_.create_gpu_preview_bitmap(rc_, 1920);
    if (orig_w <= 0 || orig_h <= 0 || !preview) {
        if (was_anim) { canvas_.set_animation_paused(false); sync_anim_timer(); }
        return;
    }

    auto [allow_ow, reason] = current_path_.has_value()
                                  ? can_overwrite_in_place(*current_path_)
                                  : std::make_pair(false, std::string("Clipboard image has no source file; use Save As."));
    auto rebuild = [this]() { return canvas_.create_gpu_preview_bitmap(rc_, 1920); };
    auto res = show_transform_dialog(hwnd_, rc_, theme_mgr_, orig_w, orig_h, std::move(preview), rebuild, allow_ow, win32::utf8_to_wide(reason));
    if (res.mode != EditSaveMode::Cancelled) {
        HCURSOR prev_cur = ::SetCursor(::LoadCursorW(nullptr, IDC_WAIT));
        cache_manager_.flush_pending_saves(true);
        auto buf = canvas_.capture_current_buffer(rt_.dc.Get(), rc_);
        if (!buf.empty()) {
            auto xformed = transform_buffer(buf, res.rot90_steps, res.flip_h, res.flip_v, res.angle_deg);
            ::SetCursor(prev_cur);
            commit_edited_buffer(xformed, res.mode == EditSaveMode::SaveAs, L"Transformed");
        } else {
            ::SetCursor(prev_cur);
        }
    }
    if (was_anim) {
        canvas_.set_animation_paused(false);
        sync_anim_timer();
    }
}

void MainWindow::open_settings_dialog() {
    ModalGuard guard(*this);
    show_settings_dialog(hwnd_, rc_, theme_mgr_, settings_, file_assoc_);
    wheel_nav_.reset();
    invalidate();
}

void MainWindow::copy_action() {
    if (info_panel_.is_visible() && info_panel_.has_selected_text()) {
        if (win32::copy_text_to_clipboard(hwnd_, info_panel_.selected_text())) {
            show_toast(L"Copied text to clipboard.");
        }
        return;
    }
    if (canvas_.has_image()) {
        auto buf = canvas_.capture_current_buffer(rt_.dc.Get(), rc_);
        if (!buf.empty() && win32::copy_image_to_clipboard(hwnd_, buf)) {
            show_toast(L"Copied image to clipboard.");
        }
    }
}

void MainWindow::paste_from_clipboard() {
    auto clip = win32::read_clipboard_image_or_file(hwnd_);
    if (clip.file_path.has_value()) {
        open_image(*clip.file_path);
        return;
    }
    if (clip.image.empty()) {
        show_toast(L"No image in clipboard.");
        return;
    }

    cache_manager_.flush_pending_saves(false);
    cache_manager_.cancel_active_load();
    set_loading(false);
    stop_zoom_timer();

    current_path_.reset();
    image_list_.clear();
    current_index_ = -1;

    ImageMetadata meta;
    meta.file_name = L"Clipboard Image";
    meta.file_path = L"Clipboard";
    meta.file_size = clip.image.byte_size();
    meta.width = clip.image.width;
    meta.height = clip.image.height;
    meta.image_format = "CLIPBOARD";
    meta.color_mode = clip.image.has_alpha ? "RGBA" : "RGB";
    meta.modified_timestamp = static_cast<int64_t>(std::time(nullptr));
    meta.exif_info.push_back({"Source", "System Clipboard"});
    current_meta_ = std::move(meta);

    ::SetWindowTextW(hwnd_, L"Clipboard Image");
    // Keep CPU backup for clipboard images so they survive GPU device resets
    canvas_.set_image(rt_.dc.Get(), rc_, clip.image, true, /*keep_cpu_backup=*/true);
    info_panel_.set_metadata(current_meta_);
    invalidate();
    show_toast(L"Pasted image from clipboard.");
}

void MainWindow::delete_current_image() {
    if (!current_path_.has_value() || is_loading_) return;
    const auto target = *current_path_;

    if (settings_.confirm_delete()) {
        ModalGuard guard(*this);
        std::wstring msg = L"Move \"" + target.filename().wstring() + L"\" to the Recycle Bin?";
        if (!show_confirm_dialog(hwnd_, rc_, theme_mgr_, L"Move to Recycle Bin", msg)) {
            return;
        }
    }
    if (close_pending_) return;

    cache_manager_.cancel_active_load();
    cache_manager_.invalidate(target);
    if (!cache_manager_.wait_for_save(target, 3000)) {
        show_toast(L"\"" + target.filename().wstring() + L"\" is still being saved; try again shortly.", 3000);
        return;
    }
    if (!win32::move_to_recycle_bin(target)) {
        show_toast(L"Could not move \"" + target.filename().wstring() + L"\" to the Recycle Bin.", 3000);
        return;
    }

    if (current_index_ >= 0 && current_index_ < static_cast<int>(image_list_.size())) {
        image_list_.erase(image_list_.begin() + current_index_);
    }
    if (image_list_.empty()) {
        current_index_ = -1;
    } else if (current_index_ >= static_cast<int>(image_list_.size())) {
        current_index_ = static_cast<int>(image_list_.size()) - 1;
    }
    load_current_index();
    show_toast(L"Moved \"" + target.filename().wstring() + L"\" to Recycle Bin.");
}

void MainWindow::show_in_explorer() {
    if (current_path_.has_value()) {
        if (!win32::show_in_explorer(*current_path_)) {
            show_toast(L"Could not open Explorer.");
        }
    }
}

void MainWindow::toggle_info_panel() {
    info_panel_.set_visible(!info_panel_.is_visible());
    tooltip_.hide();
    ::KillTimer(hwnd_, kTimerTooltip);
    tooltip_pending_info_close_ = false;
    update_layout();
    invalidate();
}

void MainWindow::toggle_fullscreen() {
    tooltip_.hide();
    ::KillTimer(hwnd_, kTimerTooltip);
    tooltip_pending_tb_ = -1;
    tooltip_pending_info_close_ = false;

    if (!is_fullscreen_) {
        saved_placement_.length = sizeof(saved_placement_);
        ::GetWindowPlacement(hwnd_, &saved_placement_);
        saved_style_ = static_cast<DWORD>(::GetWindowLongPtrW(hwnd_, GWL_STYLE));
        saved_ex_style_ = static_cast<DWORD>(::GetWindowLongPtrW(hwnd_, GWL_EXSTYLE));

        HMONITOR mon = ::MonitorFromWindow(hwnd_, MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{sizeof(mi)};
        ::GetMonitorInfoW(mon, &mi);

        is_fullscreen_ = true;
        canvas_.camera().set_fill_viewport_on_fit(true);
        ::SetWindowLongPtrW(hwnd_, GWL_STYLE, saved_style_ & ~(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE));
        ::SetWindowLongPtrW(hwnd_, GWL_EXSTYLE, saved_ex_style_ & ~(WS_EX_DLGMODALFRAME | WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE | WS_EX_STATICEDGE));
        ::SetWindowPos(hwnd_, HWND_TOP,
                       mi.rcMonitor.left, mi.rcMonitor.top,
                       mi.rcMonitor.right - mi.rcMonitor.left,
                       mi.rcMonitor.bottom - mi.rcMonitor.top,
                       SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
        update_layout();
        canvas_.camera().fit_to_window(false);
        invalidate();
    } else {
        is_fullscreen_ = false;
        canvas_.camera().set_fill_viewport_on_fit(false);
        ::SetWindowLongPtrW(hwnd_, GWL_STYLE, saved_style_ & ~WS_MAXIMIZE);
        ::SetWindowLongPtrW(hwnd_, GWL_EXSTYLE, saved_ex_style_);
        ::SetWindowPlacement(hwnd_, &saved_placement_);
        ::SetWindowPos(hwnd_, nullptr, 0, 0, 0, 0,
                       SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
        theme_mgr_.apply_window_titlebar(hwnd_);
        update_layout();
        if (canvas_.camera().is_fit_mode()) canvas_.camera().fit_to_window(false);
        invalidate();
    }
}

void MainWindow::handle_escape() {
    if (is_fullscreen_) {
        toggle_fullscreen();
        return;
    }
    close_window();
}

void MainWindow::show_toast(const std::wstring& text, UINT duration_ms) {
    if (!hwnd_ || text.empty()) return;
    toast_text_ = text;
    toast_visible_ = true;
    if (duration_ms > 0) ::SetTimer(hwnd_, kTimerToast, duration_ms, nullptr);
    else ::KillTimer(hwnd_, kTimerToast);
    invalidate();
}

void MainWindow::set_loading(bool loading) {
    is_loading_ = loading;
    if (!hwnd_) return;
    if (loading) {
        ::SetTimer(hwnd_, kTimerSpinner, 16, nullptr);
    } else {
        ::KillTimer(hwnd_, kTimerSpinner);
    }
}

void MainWindow::start_zoom_timer() {
    if (!hwnd_ || !canvas_.camera().is_animating()) return;
    if (!zoom_timer_active_) {
        zoom_timer_active_ = true;
        ::QueryPerformanceCounter(&zoom_last_qpc_);
        ::SetTimer(hwnd_, kTimerZoom, 8, nullptr);
    }
}

void MainWindow::stop_zoom_timer() {
    if (zoom_timer_active_) {
        zoom_timer_active_ = false;
        if (hwnd_) ::KillTimer(hwnd_, kTimerZoom);
    }
}

void MainWindow::sync_anim_timer() {
    if (!hwnd_) return;
    if (canvas_.is_playing_animation()) {
        ::SetTimer(hwnd_, kTimerAnim, canvas_.next_animation_delay_ms(::GetTickCount64()), nullptr);
    } else {
        ::KillTimer(hwnd_, kTimerAnim);
    }
}

} // namespace viewra::ui
