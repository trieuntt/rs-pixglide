#include <gtest/gtest.h>

#include "ui/main_window.hpp"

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

} // namespace
} // namespace viewra::ui
