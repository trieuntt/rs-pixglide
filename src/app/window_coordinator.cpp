#include "app/window_coordinator.hpp"

#include <algorithm>

namespace viewra::app {
namespace {

constexpr wchar_t kCoordMsgClass[] = L"ViewraCoordinatorMsgWindow";
constexpr UINT kMsgIpcOpen = WM_APP + 100;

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
    if (self && msg == kMsgIpcOpen) {
        std::unique_ptr<IpcOpenPayload> payload(reinterpret_cast<IpcOpenPayload*>(lp));
        if (payload) self->open_window(payload->path);
        return 0;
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
    // Reuse lone empty window when given an image
    if (file_path.has_value() && windows_.size() == 1 && windows_[0]->is_empty_window()) {
        windows_[0]->open_image(*file_path);
        windows_[0]->bring_to_front();
        return;
    }

    auto win = std::make_unique<ui::MainWindow>(
        rc_, settings_, theme_mgr_, file_assoc_, &shared_pool_,
        [this](ui::MainWindow* closed) { on_window_closed(closed); });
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
    windows_.clear();
    shared_pool_.shutdown();
    if (msg_hwnd_) {
        ::DestroyWindow(msg_hwnd_);
        msg_hwnd_ = nullptr;
    }
}

} // namespace viewra::app
