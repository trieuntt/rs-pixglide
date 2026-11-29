#include <gtest/gtest.h>

#include "core/image_loader.hpp"
#include "ui/edit_dialogs.hpp"
#include "ui/layered_popup.hpp"
#include "ui/main_window.hpp"
#include "ui/settings_dialog.hpp"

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

TEST(MainWindowInputTest, MultiSizeOpticalIconsSelectExactGridAndRenderCrisply) {
    // 1. Optical bucket selection hits exact 1:1 for all standard Windows DPI sizes (16/20/24/32/48)
    EXPECT_EQ(IconRenderer::select_optical_size(16), IconOpticalSize::Px16);
    EXPECT_EQ(IconRenderer::select_optical_size(20), IconOpticalSize::Px20);
    EXPECT_EQ(IconRenderer::select_optical_size(24), IconOpticalSize::Px24);
    EXPECT_EQ(IconRenderer::select_optical_size(32), IconOpticalSize::Px32);
    EXPECT_EQ(IconRenderer::select_optical_size(48), IconOpticalSize::Px48);

    RenderContext rc;
    ASSERT_TRUE(rc.initialize());

    Microsoft::WRL::ComPtr<ID2D1DeviceContext5> dc;
    ASSERT_TRUE(SUCCEEDED(rc.d2d_device()->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &dc)));

    constexpr IconId kAllIcons[] = {
        IconId::Prev, IconId::Next, IconId::ZoomOut, IconId::ZoomIn,
        IconId::RotateLeft, IconId::RotateRight, IconId::Edit, IconId::SaveAs,
        IconId::Resize, IconId::Crop, IconId::Transform, IconId::Explorer,
        IconId::Delete, IconId::Info, IconId::Fullscreen, IconId::ExitFullscreen,
        IconId::Settings, IconId::Close, IconId::ImagePlaceholder, IconId::Check, IconId::ChevronDown
    };
    constexpr int kSizes[] = {16, 20, 24, 32, 48};

    // Sheet layout: 21 columns x 5 rows (cell 56x56)
    constexpr int kCols = static_cast<int>(std::size(kAllIcons));
    constexpr int kRows = static_cast<int>(std::size(kSizes));
    constexpr int kCell = 56;
    constexpr uint32_t kW = kCols * kCell;
    constexpr uint32_t kH = kRows * kCell;

    D2D1_BITMAP_PROPERTIES1 props = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
        96.0f, 96.0f);
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> sheet;
    ASSERT_TRUE(SUCCEEDED(dc->CreateBitmap(D2D1::SizeU(kW, kH), nullptr, 0, &props, &sheet)));

    dc->SetTarget(sheet.Get());
    dc->SetDpi(96.0f, 96.0f);
    const auto& p = dark_palette();
    IconRenderer icons;

    dc->BeginDraw();
    dc->Clear(p.surface_toolbar);
    for (int r = 0; r < kRows; ++r) {
        const float sz = static_cast<float>(kSizes[r]);
        for (int c = 0; c < kCols; ++c) {
            const float x = static_cast<float>(c * kCell) + std::floor((kCell - sz) * 0.5f);
            const float y = static_cast<float>(r * kCell) + std::floor((kCell - sz) * 0.5f);
            icons.draw_icon(dc.Get(), kAllIcons[c], D2D1::RectF(x, y, x + sz, y + sz), p.icon_toolbar);
        }
    }
    ASSERT_TRUE(SUCCEEDED(dc->EndDraw()));

    ImageBuffer rendered = rc.readback_bitmap(dc.Get(), sheet.Get(), false);
    ASSERT_EQ(rendered.width, static_cast<int>(kW));
    ASSERT_EQ(rendered.height, static_cast<int>(kH));

    // Verify EVERY single cell (all 21 icons x 5 optical sizes = 105 variants) rendered non-empty pixels
    for (int r = 0; r < kRows; ++r) {
        for (int c = 0; c < kCols; ++c) {
            int lit = 0;
            for (int y = r * kCell; y < (r + 1) * kCell; ++y) {
                for (int x = c * kCell; x < (c + 1) * kCell; ++x) {
                    const uint8_t* px = rendered.pixels.data() + static_cast<size_t>(y) * rendered.stride + static_cast<size_t>(x) * 4;
                    if (px[0] > 120 || px[1] > 120 || px[2] > 120) ++lit;
                }
            }
            EXPECT_GT(lit, 8) << "Icon col=" << c << " size=" << kSizes[r] << " rendered empty/blank!";
        }
    }

    // Verify ZoomIn 16x16 '+' center pixel (6,6) is 100% solid and its 4 arms are symmetric!
    {
        const int c = 3; // ZoomIn
        const int r = 0; // 16x16
        const int ox = c * kCell + (kCell - 16) / 2;
        const int oy = r * kCell + (kCell - 16) / 2;
        auto luma = [&](int lx, int ly) -> int {
            const uint8_t* px = rendered.pixels.data() + static_cast<size_t>(oy + ly) * rendered.stride + static_cast<size_t>(ox + lx) * 4;
            return static_cast<int>(px[2]);
        };
        // Center of '+' at (6,6) and its 4 cardinal arms (5,6), (7,6), (6,5), (6,7) must be solid bright
        EXPECT_GT(luma(6, 6), 200);
        EXPECT_EQ(luma(5, 6), luma(7, 6));
        EXPECT_EQ(luma(6, 5), luma(6, 7));
        // Diagonal corners right next to '+' center must be clean dark background (zero smear!)
        EXPECT_LT(luma(5, 5), 60);
        EXPECT_LT(luma(7, 5), 60);
        EXPECT_LT(luma(5, 7), 60);
        EXPECT_LT(luma(7, 7), 60);
    }

    // Optional visual verification contact sheet dump
    wchar_t dump_path[MAX_PATH]{};
    DWORD dlen = ::GetEnvironmentVariableW(L"VIEWRA_DUMP_ICON_SHEET", dump_path, MAX_PATH);
    if (dlen > 0 && dlen < MAX_PATH) {
        save_image_to_path(rendered, std::filesystem::path(dump_path), 95);
    }
}

TEST(MainWindowInputTest, HighZoomUsesSmoothCubicInterpolationWithoutPixelBlockiness) {
    EXPECT_EQ(ImageCanvas::select_interpolation_mode(0.5f, false), D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
    EXPECT_EQ(ImageCanvas::select_interpolation_mode(4.0f, false), D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
    EXPECT_EQ(ImageCanvas::select_interpolation_mode(8.0f, false), D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
    EXPECT_EQ(ImageCanvas::select_interpolation_mode(8.0f, true), D2D1_INTERPOLATION_MODE_LINEAR);

    RenderContext rc;
    ASSERT_TRUE(rc.initialize());
    Microsoft::WRL::ComPtr<ID2D1DeviceContext5> dc;
    ASSERT_TRUE(SUCCEEDED(rc.d2d_device()->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &dc)));

    // 4x4 step edge image (left half dark=40, right half bright=220) zoomed to 800% (32x32)
    ImageBuffer src = ImageBuffer::allocate(4, 4, false);
    for (int y = 0; y < 4; ++y) {
        for (int x = 0; x < 4; ++x) {
            uint8_t* p = src.pixels.data() + static_cast<size_t>(y) * src.stride + static_cast<size_t>(x) * 4;
            const uint8_t v = (x < 2) ? 40 : 220;
            p[0] = v; p[1] = v; p[2] = v; p[3] = 255;
        }
    }

    D2D1_BITMAP_PROPERTIES1 props = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
        96.0f, 96.0f);
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> target;
    ASSERT_TRUE(SUCCEEDED(dc->CreateBitmap(D2D1::SizeU(64, 64), nullptr, 0, &props, &target)));

    ImageCanvas canvas;
    canvas.set_bounds({0.0f, 0.0f, 64.0f, 64.0f});
    canvas.set_image(dc.Get(), rc, src, true, false);
    canvas.camera().set_zoom_factor(8.0); // 800% zoom

    dc->SetTarget(target.Get());
    dc->SetDpi(96.0f, 96.0f);
    dc->BeginDraw();
    canvas.paint(dc.Get(), dark_palette());
    ASSERT_TRUE(SUCCEEDED(dc->EndDraw()));

    ImageBuffer out = rc.readback_bitmap(dc.Get(), target.Get(), false);
    // Count smooth intermediate transition pixels along middle row (nearest-neighbor would produce 0!)
    int transition_px = 0;
    const uint8_t* row = out.pixels.data() + static_cast<size_t>(32) * out.stride;
    for (int x = 16; x < 48; ++x) {
        const uint8_t v = row[x * 4 + 2];
        if (v > 55 && v < 205) ++transition_px;
    }
    EXPECT_GE(transition_px, 4);
}

namespace {
UINT_PTR g_popup_test_timer = 0;
int g_popup_test_stage = 0;
bool g_popup_stayed_open_after_down = false;

void CALLBACK popup_menu_drive_timer(HWND, UINT, UINT_PTR id, DWORD) {
    HWND popup = ::FindWindowW(L"ViewraFluentPopupMenu", L"");
    if (!popup) {
        if (g_popup_test_stage > 0) {
            ::KillTimer(nullptr, id);
            g_popup_test_timer = 0;
        }
        return;
    }
    RECT cr{};
    ::GetClientRect(popup, &cr);
    const LPARAM mid = MAKELPARAM((cr.left + cr.right) / 2, (cr.top + cr.bottom) / 2);

    if (g_popup_test_stage == 0) {
        g_popup_test_stage = 1;
        ::SendMessageW(popup, WM_LBUTTONDOWN, MK_LBUTTON, mid);
        return;
    }
    // Second tick: popup must still be open waiting for WM_LBUTTONUP (no premature close on down)
    g_popup_stayed_open_after_down = (::IsWindow(popup) != FALSE);
    ::KillTimer(nullptr, id);
    g_popup_test_timer = 0;
    ::SendMessageW(popup, WM_LBUTTONUP, 0, mid);
}

UINT_PTR g_settings_test_timer = 0;
bool g_settings_orphan_opened_popup = false;

void CALLBACK settings_orphan_up_drive_timer(HWND, UINT, UINT_PTR id, DWORD) {
    HWND dlg = ::FindWindowW(L"ViewraSettingsDialog", L"Settings");
    if (!dlg) return;
    ::KillTimer(nullptr, id);
    g_settings_test_timer = 0;

    RECT cr{};
    ::GetClientRect(dlg, &cr);
    const float scale = static_cast<float>(::GetDpiForWindow(dlg)) / 96.0f;
    const int combo_x = cr.right - static_cast<int>(std::lround(90.0f * scale));

    // Simulate stray WM_LBUTTONUP events landing over Mouse Wheel Action combo & checkboxes
    // without any prior WM_LBUTTONDOWN on SettingsDialog.
    for (int dip_y = 140; dip_y <= 280; dip_y += 20) {
        const int py = static_cast<int>(std::lround(dip_y * scale));
        ::SendMessageW(dlg, WM_LBUTTONUP, 0, MAKELPARAM(combo_x, py));
        if (::FindWindowW(L"ViewraFluentPopupMenu", L"") != nullptr) {
            g_settings_orphan_opened_popup = true;
            break;
        }
    }
    ::SendMessageW(dlg, WM_KEYDOWN, VK_ESCAPE, 0);
}
} // namespace

TEST(MainWindowInputTest, PopupMenuCommitsOnMouseUpAndSettingsIgnoresOrphanMouseUp) {
    RenderContext rc;
    ASSERT_TRUE(rc.initialize());

    // 1. Popup menu must stay open on WM_LBUTTONDOWN and commit selection only on WM_LBUTTONUP
    // so the matching mouse-up is fully absorbed and never clicks through to controls underneath.
    g_popup_test_stage = 0;
    g_popup_stayed_open_after_down = false;
    g_popup_test_timer = ::SetTimer(nullptr, 0, 25, &popup_menu_drive_timer);
    ASSERT_NE(g_popup_test_timer, 0u);

    std::vector<PopupMenuItem> items = {
        {L"System", IconId::Edit, false, true, true},
        {L"Dark", IconId::Edit, false, true, false},
        {L"Light", IconId::Edit, false, true, false},
    };
    const int chosen = show_fluent_popup_menu(nullptr, rc, dark_palette(), items, POINT{200, 200}, false, 160);
    if (g_popup_test_timer != 0) {
        ::KillTimer(nullptr, g_popup_test_timer);
        g_popup_test_timer = 0;
    }
    EXPECT_TRUE(g_popup_stayed_open_after_down);
    EXPECT_EQ(chosen, 1);

    // 2. SettingsDialog must ignore any orphan WM_LBUTTONUP without a matching WM_LBUTTONDOWN.
    win32::SettingsManager settings(L"Software\\Viewra_Test_SettingsOrphanUp");
    const bool initial_loop = settings.loop_navigation();
    ThemeManager theme_mgr("dark");
    win32::FileAssociationManager assoc(L"Software\\Viewra_Test_SettingsOrphanUp_Assoc");

    g_settings_orphan_opened_popup = false;
    g_settings_test_timer = ::SetTimer(nullptr, 0, 25, &settings_orphan_up_drive_timer);
    ASSERT_NE(g_settings_test_timer, 0u);

    show_settings_dialog(nullptr, rc, theme_mgr, settings, assoc);
    if (g_settings_test_timer != 0) {
        ::KillTimer(nullptr, g_settings_test_timer);
        g_settings_test_timer = 0;
    }
    EXPECT_FALSE(g_settings_orphan_opened_popup);
    EXPECT_EQ(settings.loop_navigation(), initial_loop);

    ::RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\Viewra_Test_SettingsOrphanUp");
    ::RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\Viewra_Test_SettingsOrphanUp_Assoc");
}

} // namespace
} // namespace viewra::ui
