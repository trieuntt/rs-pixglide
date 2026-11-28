#include <gtest/gtest.h>

#include "ui/edit_dialogs.hpp"
#include "ui/main_window.hpp"

#include <chrono>
#include <cmath>
#include <filesystem>

namespace viewra::ui {

struct MainWindowTestPeer {
    static D2D1_RECT_F toolbar_btn_rect(const MainWindow& w, int btn_id) {
        return w.tb_rects_[static_cast<size_t>(btn_id)];
    }
    static int btn_info() { return MainWindow::BtnInfo; }
    static int pressed_tb(const MainWindow& w) { return w.pressed_tb_; }
    static bool info_panel_visible(const MainWindow& w) { return w.info_panel_.is_visible(); }
    static D2D1_RECT_F info_close_rect(const MainWindow& w) { return w.info_panel_.close_button_rect(); }
    static float scale(const MainWindow& w) {
        return (w.rt_.dpi > 0.0f ? w.rt_.dpi : 96.0f) / 96.0f;
    }
};

namespace {

LPARAM rect_center_lparam(const D2D1_RECT_F& r, float scale) {
    const int px = static_cast<int>(std::lround(((r.left + r.right) * 0.5f) * scale));
    const int py = static_cast<int>(std::lround(((r.top + r.bottom) * 0.5f) * scale));
    return MAKELPARAM(px, py);
}

TEST(MainWindowInputTest, ToolbarAndInfoCloseClicksSurviveSynchronousCaptureChanged) {
    RenderContext rc;
    ASSERT_TRUE(rc.initialize());

    const auto tmp_dir = std::filesystem::temp_directory_path() / L"viewra_ui_input_test";
    std::error_code ec;
    std::filesystem::create_directories(tmp_dir, ec);
    const auto settings_file = tmp_dir / L"settings.json";
    std::filesystem::remove(settings_file, ec);

    win32::SettingsManager settings(settings_file);
    ThemeManager theme_mgr(settings.theme_mode());
    win32::FileAssociationManager file_assoc;

    {
        MainWindow win(rc, settings, theme_mgr, file_assoc, nullptr, nullptr);
        ASSERT_TRUE(win.create_and_show(/*show=*/false));
        HWND hwnd = win.hwnd();
        ASSERT_NE(hwnd, nullptr);

        const float sc = MainWindowTestPeer::scale(win);
        const int btn_info = MainWindowTestPeer::btn_info();
        const D2D1_RECT_F info_btn = MainWindowTestPeer::toolbar_btn_rect(win, btn_info);
        ASSERT_GT(info_btn.right, info_btn.left);
        ASSERT_GT(info_btn.bottom, info_btn.top);
        const LPARAM info_lp = rect_center_lparam(info_btn, sc);

        // 1. Clicking Info toolbar button: SetCapture -> ReleaseCapture (fires WM_CAPTURECHANGED synchronously)
        // must NOT swallow the click!
        ASSERT_FALSE(MainWindowTestPeer::info_panel_visible(win));
        ::SendMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, info_lp);
        EXPECT_EQ(MainWindowTestPeer::pressed_tb(win), btn_info);
        EXPECT_EQ(::GetCapture(), hwnd);

        ::SendMessageW(hwnd, WM_LBUTTONUP, 0, info_lp);
        EXPECT_NE(::GetCapture(), hwnd);
        EXPECT_EQ(MainWindowTestPeer::pressed_tb(win), -1);
        EXPECT_TRUE(MainWindowTestPeer::info_panel_visible(win));

        // 2. Clicking InfoPanel's close (X) button must also survive ReleaseCapture -> WM_CAPTURECHANGED.
        const D2D1_RECT_F close_btn = MainWindowTestPeer::info_close_rect(win);
        ASSERT_GT(close_btn.right, close_btn.left);
        const LPARAM close_lp = rect_center_lparam(close_btn, sc);

        ::SendMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, close_lp);
        EXPECT_EQ(::GetCapture(), hwnd);
        ::SendMessageW(hwnd, WM_LBUTTONUP, 0, close_lp);
        EXPECT_NE(::GetCapture(), hwnd);
        EXPECT_FALSE(MainWindowTestPeer::info_panel_visible(win));

        // 3. Rapid double-click on a toolbar button (WM_LBUTTONDBLCLK + WM_LBUTTONUP) must still activate it.
        ::SendMessageW(hwnd, WM_LBUTTONDBLCLK, MK_LBUTTON, info_lp);
        EXPECT_EQ(MainWindowTestPeer::pressed_tb(win), btn_info);
        EXPECT_EQ(::GetCapture(), hwnd);
        ::SendMessageW(hwnd, WM_LBUTTONUP, 0, info_lp);
        EXPECT_NE(::GetCapture(), hwnd);
        EXPECT_TRUE(MainWindowTestPeer::info_panel_visible(win));

        // 4. Dragging off the button before release must NOT trigger the action.
        ::SendMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, info_lp);
        EXPECT_EQ(MainWindowTestPeer::pressed_tb(win), btn_info);
        ::SendMessageW(hwnd, WM_LBUTTONUP, 0, MAKELPARAM(4, 4));
        EXPECT_NE(::GetCapture(), hwnd);
        EXPECT_EQ(MainWindowTestPeer::pressed_tb(win), -1);
        EXPECT_TRUE(MainWindowTestPeer::info_panel_visible(win));

        // 5. External capture loss (WM_CAPTURECHANGED before WM_LBUTTONUP) must cancel the press cleanly.
        ::SendMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, info_lp);
        EXPECT_EQ(MainWindowTestPeer::pressed_tb(win), btn_info);
        ::SendMessageW(hwnd, WM_CAPTURECHANGED, 0, 0);
        EXPECT_EQ(MainWindowTestPeer::pressed_tb(win), -1);
        ::SendMessageW(hwnd, WM_LBUTTONUP, 0, info_lp);
        EXPECT_TRUE(MainWindowTestPeer::info_panel_visible(win));
    }

    std::filesystem::remove_all(tmp_dir, ec);
}

TEST(MainWindowInputTest, GpuPreviewBitmapDownscalesLargeRotatedImageWithoutCpuReadback) {
    RenderContext rc;
    ASSERT_TRUE(rc.initialize());

    // Create a hidden top-level host window to obtain a valid ID2D1DeviceContext5
    const auto tmp_dir = std::filesystem::temp_directory_path() / L"viewra_gpu_preview_test";
    std::error_code ec;
    std::filesystem::create_directories(tmp_dir, ec);
    win32::SettingsManager settings(tmp_dir / L"settings.json");
    ThemeManager theme_mgr(settings.theme_mode());
    win32::FileAssociationManager file_assoc;

    {
        MainWindow win(rc, settings, theme_mgr, file_assoc, nullptr, nullptr);
        ASSERT_TRUE(win.create_and_show(/*show=*/false));

        // Upload a 4000x3000 (12MP) image into an ImageCanvas and visually rotate 90 deg CW
        Microsoft::WRL::ComPtr<ID2D1DeviceContext5> dc;
        ASSERT_TRUE(SUCCEEDED(rc.d2d_device()->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &dc)));

        ImageBuffer large = ImageBuffer::allocate(4000, 3000, false);
        ASSERT_FALSE(large.empty());
        ImageCanvas canvas;
        canvas.set_bounds({0.0f, 0.0f, 1200.0f, 800.0f});
        canvas.set_image(dc.Get(), rc, large, true, false);
        canvas.rotate_visual_90(1); // effective size is now 3000x4000

        EXPECT_EQ(canvas.effective_width(), 3000);
        EXPECT_EQ(canvas.effective_height(), 4000);

        const auto t0 = std::chrono::steady_clock::now();
        auto preview = canvas.create_gpu_preview_bitmap(rc, 1920);
        const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();

        ASSERT_NE(preview, nullptr);
        const auto psz = preview->GetPixelSize();
        EXPECT_EQ(psz.width, 1440u);
        EXPECT_EQ(psz.height, 1920u);
        EXPECT_LT(ms, 500) << "GPU preview generation unexpectedly slow: " << ms << "ms";
    }

    std::filesystem::remove_all(tmp_dir, ec);
}

namespace {
UINT_PTR g_resize_test_timer = 0;

void CALLBACK resize_dialog_drive_timer(HWND, UINT, UINT_PTR id, DWORD) {
    HWND dlg = ::FindWindowW(L"ViewraResizeDialog", L"Resize Image");
    if (!dlg) return;
    ::KillTimer(nullptr, id);
    g_resize_test_timer = 0;

    // 1. Initial focus is Width ("1920" all-selected); type "800" -> Height syncs to 450
    ::SendMessageW(dlg, WM_CHAR, L'8', 0);
    ::SendMessageW(dlg, WM_CHAR, L'0', 0);
    ::SendMessageW(dlg, WM_CHAR, L'0', 0);

    // 2. Press Tab to move focus to Height (selects "450"), type "600" -> Width syncs to 1067
    ::SendMessageW(dlg, WM_KEYDOWN, VK_TAB, 0);
    ::SendMessageW(dlg, WM_CHAR, L'6', 0);
    ::SendMessageW(dlg, WM_CHAR, L'0', 0);
    ::SendMessageW(dlg, WM_CHAR, L'0', 0);

    // 3. Press Enter to commit
    ::SendMessageW(dlg, WM_KEYDOWN, VK_RETURN, 0);
}
} // namespace

TEST(MainWindowInputTest, ResizeDialogDirect2DInputsAcceptFocusTypingAndTabSync) {
    RenderContext rc;
    ASSERT_TRUE(rc.initialize());

    const auto tmp_dir = std::filesystem::temp_directory_path() / L"viewra_resize_input_test";
    std::error_code ec;
    std::filesystem::create_directories(tmp_dir, ec);
    win32::SettingsManager settings(tmp_dir / L"settings.json");
    ThemeManager theme_mgr(settings.theme_mode());

    g_resize_test_timer = ::SetTimer(nullptr, 0, 25, &resize_dialog_drive_timer);
    ASSERT_NE(g_resize_test_timer, 0u);

    auto res = show_resize_dialog(nullptr, rc, theme_mgr, 1920, 1080, true, L"");
    if (g_resize_test_timer != 0) {
        ::KillTimer(nullptr, g_resize_test_timer);
        g_resize_test_timer = 0;
    }

    EXPECT_EQ(res.mode, EditSaveMode::Overwrite);
    EXPECT_EQ(res.width, 1067);
    EXPECT_EQ(res.height, 600);

    std::filesystem::remove_all(tmp_dir, ec);
}

} // namespace
} // namespace viewra::ui
