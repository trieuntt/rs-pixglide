#include <mimalloc.h>
#include <mimalloc-new-delete.h>

#include "app/window_coordinator.hpp"
#include "core/codec_heif.hpp"
#include "core/codec_jxl.hpp"
#include "core/codec_raw.hpp"
#include "core/image_loader.hpp"
#include "ui/render_context.hpp"
#include "ui/theme.hpp"
#include "win32/file_assoc.hpp"
#include "win32/ipc.hpp"
#include "win32/settings.hpp"
#include "win32/win_utils.hpp"

#include <windows.h>
#include <objbase.h>
#include <shellapi.h>
#include <shobjidl.h>

#include <chrono>
#include <filesystem>
#include <fstream>
#include <optional>
#include <string>
#include <thread>

namespace {

int run_self_test(const std::filesystem::path& report_path) {
    const bool com_init = SUCCEEDED(::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED));
    try {
        auto dir = std::filesystem::temp_directory_path() / L"viewra_cpp_selftest";
        std::error_code ec;
        std::filesystem::create_directories(dir, ec);
        auto sample = dir / L"selftest.png";

        auto img = viewra::ImageBuffer::allocate(320, 120, false);
        for (size_t i = 0; i < img.pixels.size(); i += 4) {
            img.pixels[i + 0] = 210;
            img.pixels[i + 1] = 120;
            img.pixels[i + 2] = 40;
            img.pixels[i + 3] = 255;
        }

        auto [sok, smsg] = viewra::save_image_to_path(img, sample, 92);
        if (!sok) throw std::runtime_error("save_image_to_path failed: " + smsg);

        auto loaded = viewra::load_image_sync(sample);
        if (!loaded.error.empty() || loaded.image.empty()) {
            throw std::runtime_error("load_image_sync failed: " + loaded.error);
        }
        if (loaded.image.width != 320 || loaded.image.height != 120) {
            throw std::runtime_error("Unexpected dimensions");
        }
        if (!viewra::is_heif_decoder_ready()) {
            throw std::runtime_error("HEIF decoder not ready");
        }
        if (!viewra::is_jxl_decoder_ready()) {
            throw std::runtime_error("JXL decoder not ready");
        }
        if (!viewra::is_raw_decoder_ready()) {
            throw std::runtime_error("RAW decoder not ready");
        }
        if (mi_version() <= 0) {
            throw std::runtime_error("mimalloc runtime not active");
        }

        std::filesystem::remove_all(dir, ec);
        std::ofstream out(report_path, std::ios::binary | std::ios::trunc);
        out << "OK: Image Loader + HEIF + JXL + RAW + lcms2 + TurboJPEG + mimalloc ready";
        if (com_init) ::CoUninitialize();
        return 0;
    } catch (const std::exception& ex) {
        std::ofstream out(report_path, std::ios::binary | std::ios::trunc);
        out << "FAIL: " << ex.what();
        if (com_init) ::CoUninitialize();
        return 1;
    }
}

std::optional<std::filesystem::path> parse_initial_file() {
    int argc = 0;
    LPWSTR* argv = ::CommandLineToArgvW(::GetCommandLineW(), &argc);
    std::optional<std::filesystem::path> result;
    if (argv && argc > 1 && argv[1] && argv[1][0] != L'\0') {
        std::filesystem::path cand(argv[1]);
        std::error_code ec;
        if (std::filesystem::is_regular_file(cand, ec)) {
            result = std::move(cand);
        }
    }
    if (argv) ::LocalFree(argv);
    return result;
}

} // namespace

int WINAPI wWinMain(HINSTANCE, HINSTANCE, PWSTR, int) {
    // Ensure mimalloc.dll is bound at process startup for C++ allocations
    (void)mi_version();

    // 1. Optional build/CI self-test hook (VIEWRA_SELF_TEST_OUT)
    wchar_t env_buf[32768]{};
    DWORD env_len = ::GetEnvironmentVariableW(L"VIEWRA_SELF_TEST_OUT", env_buf, 32768);
    if (env_len > 0 && env_len < 32768) {
        return run_self_test(std::filesystem::path(env_buf));
    }

    auto initial_file = parse_initial_file();
    const std::wstring server_name = viewra::win32::default_ipc_server_name();

    // 2. Fast-path: hand off to running primary process before GUI/GPU init
    if (viewra::win32::try_send_to_primary(server_name, initial_file, 1500)) {
        return 0;
    }

    // 3. Primary-election lock coalesces concurrent Explorer launches into one process
    viewra::win32::PrimaryElectionLock primary_lock(server_name);
    if (!primary_lock.try_lock()) {
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(8);
        while (std::chrono::steady_clock::now() < deadline) {
            if (viewra::win32::try_send_to_primary(server_name, initial_file, 1500)) {
                return 0;
            }
            if (primary_lock.try_lock()) break;
            std::this_thread::sleep_for(std::chrono::milliseconds(50));
        }
        if (!primary_lock.is_locked() && viewra::win32::try_send_to_primary(server_name, initial_file, 1500)) {
            return 0;
        }
    }

    // 4. Primary process initialization
    ::SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    ::SetCurrentProcessExplicitAppUserModelID(L"Viewra.DesktopImageViewer.1");
    const bool com_init = SUCCEEDED(::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED));

    {
        viewra::ui::RenderContext render_ctx;
        if (!render_ctx.initialize()) {
            ::MessageBoxW(nullptr, L"Failed to initialize Direct2D / Direct3D11 graphics.", L"Viewra", MB_ICONERROR | MB_OK);
            if (com_init) ::CoUninitialize();
            return 1;
        }

        viewra::win32::SettingsManager settings;
        viewra::ui::ThemeManager theme_mgr(settings.theme_mode());
        viewra::win32::FileAssociationManager file_assoc;

        viewra::app::WindowCoordinator coordinator(render_ctx, settings, theme_mgr, file_assoc, server_name);
        coordinator.start_server();
        coordinator.open_window(initial_file);

        MSG msg{};
        while (::GetMessageW(&msg, nullptr, 0, 0) > 0) {
            ::TranslateMessage(&msg);
            ::DispatchMessageW(&msg);
        }
        coordinator.shutdown();
    }

    if (com_init) ::CoUninitialize();
    primary_lock.unlock();
    return 0;
}
