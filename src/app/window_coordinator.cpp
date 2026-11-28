#include "app/window_coordinator.hpp"

#include <algorithm>

namespace viewra::app {
namespace {

constexpr wchar_t kCoordMsgClass[] = L"ViewraCoordinatorMsgWindow";
constexpr UINT kMsgIpcOpen = WM_APP + 100;
constexpr UINT kMsgWindowClosed = WM_APP + 101;

struct IpcOpenPayload {
    std::optional<std::filesystem::path> path;
};

} // namespace

WindowCoordinator::WindowCoordinator(
    ui::RenderContext& rc,
    win32::SettingsManager& settings,
    ui::ThemeManager& theme_mgr,
    win32::FileAssociationManager& file_assoc,
    std::wstring server_name
)
    : rc_(rc),
      settings_(settings),
      theme_mgr_(theme_mgr),
      file_assoc_(file_assoc),
      shared_pool_(0),
      server_name_(std::move(server_name)) {
    static bool reg = false;
    if (!reg) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = &WindowCoordinator::msg_wnd_proc;
        wc.hInstance = ::GetModuleHandleW(nullptr);
        wc.lpszClassName = kCoordMsgClass;
        ::RegisterClassExW(&wc);
        reg = true;
    }
    msg_hwnd_ = ::CreateWindowExW(
        0, kCoordMsgClass, L"", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, ::GetModuleHandleW(nullptr), this);
}

WindowCoordinator::~WindowCoordinator() {
    shutdown();
}

LRESULT CALLBACK WindowCoordinator::msg_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    WindowCoordinator* self = nullptr;
    if (msg == WM_NCCREATE) {
        self = static_cast<WindowCoordinator*>(reinterpret_cast<CREATESTRUCTW*>(lp)->lpCreateParams);
        ::SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    } else {
        self = reinterpret_cast<WindowCoordinator*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }
    if (self) {
        if (msg == kMsgIpcOpen) {
            std::unique_ptr<IpcOpenPayload> payload(reinterpret_cast<IpcOpenPayload*>(lp));
            if (payload) self->open_window(payload->path);
            return 0;
        }
        if (msg == kMsgWindowClosed) {
            self->on_window_closed(reinterpret_cast<ui::MainWindow*>(lp));
            return 0;
        }
    }
    return ::DefWindowProcW(hwnd, msg, wp, lp);
}

bool WindowCoordinator::start_server() {
    if (!msg_hwnd_) return false;
    HWND target = msg_hwnd_;
    ipc_server_ = std::make_unique<win32::IpcServer>(
        server_name_,
        [target](const std::optional<std::filesystem::path>& path) {
            auto* payload = new IpcOpenPayload{path};
            if (!::PostMessageW(target, kMsgIpcOpen, 0, reinterpret_cast<LPARAM>(payload))) {
                delete payload;
            }
        });
    return ipc_server_->start();
}

void WindowCoordinator::open_window(const std::optional<std::filesystem::path>& file_path) {
    // Reuse lone empty window ONLY if it is enabled (not currently blocked by a modal dialog)
    if (file_path.has_value() && windows_.size() == 1 &&
        windows_[0]->is_empty_window() &&
        windows_[0]->hwnd() && ::IsWindowEnabled(windows_[0]->hwnd())) {
        windows_[0]->open_image(*file_path);
        windows_[0]->bring_to_front();
        return;
    }

    HWND coord_hwnd = msg_hwnd_;
    auto win = std::make_unique<ui::MainWindow>(
        rc_, settings_, theme_mgr_, file_assoc_, &shared_pool_,
        [this, coord_hwnd](ui::MainWindow* closed) {
            // Defer deletion until MainWindow::handle_message has completely unwound (zero UAF!)
            if (coord_hwnd && ::IsWindow(coord_hwnd)) {
                ::PostMessageW(coord_hwnd, kMsgWindowClosed, 0, reinterpret_cast<LPARAM>(closed));
            } else {
                on_window_closed(closed);
            }
        });
    if (!win->create_and_show()) return;

    ui::MainWindow* raw = win.get();
    windows_.push_back(std::move(win));
    raw->bring_to_front();

    if (file_path.has_value()) {
        std::error_code ec;
        if (std::filesystem::is_regular_file(*file_path, ec)) {
            raw->open_image(*file_path);
        }
    }
}

void WindowCoordinator::on_window_closed(ui::MainWindow* win) {
    windows_.erase(
        std::remove_if(windows_.begin(), windows_.end(), [&](const auto& p) { return p.get() == win; }),
        windows_.end());
    if (windows_.empty()) {
        ::PostQuitMessage(0);
    }
}

void WindowCoordinator::shutdown() {
    if (ipc_server_) {
        ipc_server_->stop();
        ipc_server_.reset();
    }

    // Destroy any remaining live HWNDs cleanly before clearing unique_ptrs
    std::vector<HWND> live_hwnds;
    for (const auto& w : windows_) {
        if (w && w->hwnd() && ::IsWindow(w->hwnd())) {
            live_hwnds.push_back(w->hwnd());
        }
    }
    for (HWND h : live_hwnds) {
        if (::IsWindow(h)) {
            ::DestroyWindow(h);
        }
    }
    windows_.clear();
    shared_pool_.shutdown();

    if (msg_hwnd_) {
        // Drain any queued IPC open payloads to avoid leaks
        MSG m{};
        while (::PeekMessageW(&m, msg_hwnd_, kMsgIpcOpen, kMsgIpcOpen, PM_REMOVE)) {
            delete reinterpret_cast<IpcOpenPayload*>(m.lParam);
        }
        ::SetWindowLongPtrW(msg_hwnd_, GWLP_USERDATA, 0);
        ::DestroyWindow(msg_hwnd_);
        msg_hwnd_ = nullptr;
    }
}

} // namespace viewra::app
