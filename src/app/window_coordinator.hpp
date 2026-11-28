#pragma once

#include "core/image_cache.hpp"
#include "ui/main_window.hpp"
#include "ui/render_context.hpp"
#include "ui/theme.hpp"
#include "win32/file_assoc.hpp"
#include "win32/ipc.hpp"
#include "win32/settings.hpp"

#include <windows.h>

#include <filesystem>
#include <memory>
#include <optional>
#include <string>
#include <vector>

namespace viewra::app {

// Single-process multi-window coordinator hosting shared GPU device, thread pool,
// settings, theme, file associations, and Named-Pipe IPC listener.
class WindowCoordinator {
public:
    WindowCoordinator(
        ui::RenderContext& rc,
        win32::SettingsManager& settings,
        ui::ThemeManager& theme_mgr,
        win32::FileAssociationManager& file_assoc,
        std::wstring server_name
    );
    ~WindowCoordinator();

    bool start_server();
    void open_window(const std::optional<std::filesystem::path>& file_path);
    void shutdown();

private:
    static LRESULT CALLBACK msg_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);
    void on_window_closed(ui::MainWindow* win);

    ui::RenderContext& rc_;
    win32::SettingsManager& settings_;
    ui::ThemeManager& theme_mgr_;
    win32::FileAssociationManager& file_assoc_;
    WorkerPool shared_pool_;
    std::wstring server_name_;

    HWND msg_hwnd_ = nullptr;
    std::unique_ptr<win32::IpcServer> ipc_server_;
    std::vector<std::unique_ptr<ui::MainWindow>> windows_;
};

} // namespace viewra::app
