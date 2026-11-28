#pragma once

#include <windows.h>

#include <functional>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace viewra::win32 {

inline constexpr std::wstring_view kAppOrganization = L"Viewra";
inline constexpr std::wstring_view kAppName = L"Viewra";
inline constexpr std::wstring_view kDefaultSettingsRoot = L"Software\\Viewra\\Viewra";

inline constexpr std::string_view kThemeSystem = "system";
inline constexpr std::string_view kThemeDark = "dark";
inline constexpr std::string_view kThemeLight = "light";

inline constexpr std::string_view kWheelZoom = "zoom";
inline constexpr std::string_view kWheelNavigate = "navigate";

class SettingsManager {
public:
    explicit SettingsManager(std::wstring reg_root = std::wstring(kDefaultSettingsRoot));

    [[nodiscard]] std::string theme_mode() const;
    void set_theme_mode(std::string_view mode);

    [[nodiscard]] bool remember_window_state() const;
    void set_remember_window_state(bool enabled);

    [[nodiscard]] std::optional<WINDOWPLACEMENT> window_placement() const;
    void set_window_placement(const WINDOWPLACEMENT& wp);

    [[nodiscard]] std::string wheel_action() const;
    void set_wheel_action(std::string_view action);

    [[nodiscard]] bool loop_navigation() const;
    void set_loop_navigation(bool enabled);

    [[nodiscard]] bool confirm_delete() const;
    void set_confirm_delete(bool enabled);

    [[nodiscard]] std::wstring last_directory() const;
    void set_last_directory(const std::wstring& dir);

    void on_theme_changed(std::function<void(const std::string&)> cb) { theme_cbs_.push_back(std::move(cb)); }
    void on_wheel_action_changed(std::function<void(const std::string&)> cb) { wheel_cbs_.push_back(std::move(cb)); }

private:
    std::wstring read_string(std::wstring_view subkey, std::wstring_view name, std::wstring_view def) const;
    void write_string(std::wstring_view subkey, std::wstring_view name, std::wstring_view value);
    bool read_bool(std::wstring_view subkey, std::wstring_view name, bool def) const;
    void write_bool(std::wstring_view subkey, std::wstring_view name, bool value);
    std::vector<uint8_t> read_binary(std::wstring_view subkey, std::wstring_view name) const;
    void write_binary(std::wstring_view subkey, std::wstring_view name, const void* data, size_t size);

    std::wstring full_key(std::wstring_view subkey) const;

    std::wstring root_;
    std::vector<std::function<void(const std::string&)>> theme_cbs_;
    std::vector<std::function<void(const std::string&)>> wheel_cbs_;
};

} // namespace viewra::win32
