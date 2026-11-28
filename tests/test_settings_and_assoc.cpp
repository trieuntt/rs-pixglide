#include <gtest/gtest.h>
#include "win32/file_assoc.hpp"
#include "win32/settings.hpp"
#include "win32/win_utils.hpp"

#include <windows.h>

namespace {

struct ScopedRegCleanup {
    std::wstring path;
    ~ScopedRegCleanup() { ::RegDeleteTreeW(HKEY_CURRENT_USER, path.c_str()); }
};

} // namespace

TEST(SettingsAndAssoc, SettingsRoundTripAndLegacyGeometryFallback) {
    const std::wstring root = L"Software\\Viewra_UnitTest_Settings";
    ::RegDeleteTreeW(HKEY_CURRENT_USER, root.c_str());
    ScopedRegCleanup cleanup{root};

    viewra::win32::SettingsManager mgr(root);
    EXPECT_EQ(mgr.theme_mode(), "system");
    EXPECT_FALSE(mgr.remember_window_state());
    EXPECT_EQ(mgr.wheel_action(), "zoom");
    EXPECT_FALSE(mgr.loop_navigation());
    EXPECT_TRUE(mgr.confirm_delete());
    EXPECT_FALSE(mgr.window_placement().has_value());

    std::string observed_theme;
    mgr.on_theme_changed([&](const std::string& t) { observed_theme = t; });
    mgr.set_theme_mode("dark");
    EXPECT_EQ(observed_theme, "dark");
    EXPECT_EQ(mgr.theme_mode(), "dark");

    mgr.set_remember_window_state(true);
    mgr.set_wheel_action("navigate");
    mgr.set_loop_navigation(true);
    mgr.set_confirm_delete(false);
    mgr.set_last_directory(L"C:\\Ảnh\\Test");

    WINDOWPLACEMENT wp{};
    wp.length = sizeof(wp);
    wp.showCmd = SW_SHOWNORMAL;
    wp.rcNormalPosition = {100, 120, 1220, 860};
    mgr.set_window_placement(wp);

    viewra::win32::SettingsManager mgr2(root);
    EXPECT_EQ(mgr2.theme_mode(), "dark");
    EXPECT_TRUE(mgr2.remember_window_state());
    EXPECT_EQ(mgr2.wheel_action(), "navigate");
    EXPECT_TRUE(mgr2.loop_navigation());
    EXPECT_FALSE(mgr2.confirm_delete());
    EXPECT_EQ(mgr2.last_directory(), L"C:\\Ảnh\\Test");

    auto restored = mgr2.window_placement();
    ASSERT_TRUE(restored.has_value());
    EXPECT_EQ(restored->rcNormalPosition.left, 100);
    EXPECT_EQ(restored->rcNormalPosition.right, 1220);

    // Simulate legacy Qt QByteArray blob (no "VRW1" magic) -> must return nullopt cleanly
    HKEY hk = nullptr;
    ASSERT_EQ(::RegCreateKeyExW(HKEY_CURRENT_USER, (root + L"\\window").c_str(), 0, nullptr, 0, KEY_SET_VALUE, nullptr, &hk, nullptr), ERROR_SUCCESS);
    const uint8_t legacy_qt[16] = {0x01, 0xD9, 0xD0, 0xCB, 0x00, 0x03, 0x00, 0x00};
    ::RegSetValueExW(hk, L"geometry", 0, REG_BINARY, legacy_qt, sizeof(legacy_qt));
    ::RegCloseKey(hk);
    EXPECT_FALSE(mgr2.window_placement().has_value());
}

TEST(SettingsAndAssoc, FileAssociationsSyncAndPreserveForeignDefaults) {
    const std::wstring classes_root = L"Software\\Viewra_UnitTest_Classes";
    ::RegDeleteTreeW(HKEY_CURRENT_USER, classes_root.c_str());
    ScopedRegCleanup cleanup{classes_root};

    // Plant a foreign default on .bmp to ensure unchecking does not delete it
    HKEY hk = nullptr;
    ASSERT_EQ(::RegCreateKeyExW(HKEY_CURRENT_USER, (classes_root + L"\\.bmp").c_str(), 0, nullptr, 0, KEY_SET_VALUE, nullptr, &hk, nullptr), ERROR_SUCCESS);
    const std::wstring foreign = L"OtherApp.BMP";
    ::RegSetValueExW(hk, L"", 0, REG_SZ, reinterpret_cast<const BYTE*>(foreign.c_str()), static_cast<DWORD>((foreign.size() + 1) * sizeof(wchar_t)));
    ::RegCloseKey(hk);

    viewra::win32::FileAssociationManager fa(classes_root, L"C:\\Viewra\\Viewra.exe");
    auto [saved_a, saved_ow] = fa.apply_associations({L".png", L".heic"}, {L".png", L".webp"});
    EXPECT_EQ(saved_a.size(), 2u);
    EXPECT_EQ(saved_ow.size(), 2u);

    auto [got_a, got_ow] = fa.get_integration_state();
    EXPECT_TRUE(got_a.contains(L".png"));
    EXPECT_TRUE(got_a.contains(L".heic"));
    EXPECT_FALSE(got_a.contains(L".bmp"));
    EXPECT_TRUE(got_ow.contains(L".png"));
    EXPECT_TRUE(got_ow.contains(L".webp"));

    // Clear all -> foreign .bmp default must remain intact
    fa.apply_associations({}, {});
    auto [got_a2, got_ow2] = fa.get_integration_state();
    EXPECT_TRUE(got_a2.empty());
    EXPECT_TRUE(got_ow2.empty());

    ASSERT_EQ(::RegOpenKeyExW(HKEY_CURRENT_USER, (classes_root + L"\\.bmp").c_str(), 0, KEY_READ, &hk), ERROR_SUCCESS);
    wchar_t buf[64]{};
    DWORD sz = sizeof(buf);
    ASSERT_EQ(::RegQueryValueExW(hk, L"", nullptr, nullptr, reinterpret_cast<LPBYTE>(buf), &sz), ERROR_SUCCESS);
    ::RegCloseKey(hk);
    EXPECT_EQ(std::wstring(buf), foreign);
}
