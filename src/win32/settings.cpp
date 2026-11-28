#include "win32/settings.hpp"
#include "win32/win_utils.hpp"

#include <cstring>

namespace viewra::win32 {
namespace {

constexpr char kGeometryMagic[4] = {'V', 'R', 'W', '1'};

std::string normalize_theme(std::string_view v) {
    if (v == kThemeDark) return std::string(kThemeDark);
    if (v == kThemeLight) return std::string(kThemeLight);
    return std::string(kThemeSystem);
}

std::string normalize_wheel(std::string_view v) {
    if (v == kWheelNavigate) return std::string(kWheelNavigate);
    return std::string(kWheelZoom);
}

} // namespace

SettingsManager::SettingsManager(std::wstring reg_root)
    : root_(std::move(reg_root)) {}

std::wstring SettingsManager::full_key(std::wstring_view subkey) const {
    if (subkey.empty()) return root_;
    return root_ + L"\\" + std::wstring(subkey);
}

std::wstring SettingsManager::read_string(std::wstring_view subkey, std::wstring_view name, std::wstring_view def) const {
    std::wstring path = full_key(subkey);
    std::wstring wname(name);
    DWORD bytes = 0;
    if (::RegGetValueW(
            HKEY_CURRENT_USER, path.c_str(), wname.c_str(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            nullptr, nullptr, &bytes) != ERROR_SUCCESS ||
        bytes < sizeof(wchar_t)) {
        return std::wstring(def);
    }
    std::wstring buf((bytes + sizeof(wchar_t) - 1) / sizeof(wchar_t), L'\0');
    DWORD buf_bytes = static_cast<DWORD>(buf.size() * sizeof(wchar_t));
    if (::RegGetValueW(
            HKEY_CURRENT_USER, path.c_str(), wname.c_str(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            nullptr, buf.data(), &buf_bytes) != ERROR_SUCCESS) {
        return std::wstring(def);
    }
    buf.resize(buf_bytes / sizeof(wchar_t));
    while (!buf.empty() && buf.back() == L'\0') buf.pop_back();
    return buf;
}

void SettingsManager::write_string(std::wstring_view subkey, std::wstring_view name, std::wstring_view value) {
    UniqueHKey key;
    std::wstring path = full_key(subkey);
    if (::RegCreateKeyExW(HKEY_CURRENT_USER, path.c_str(), 0, nullptr, 0, KEY_SET_VALUE, nullptr, key.put(), nullptr) != ERROR_SUCCESS) {
        return;
    }
    std::wstring val(value);
    ::RegSetValueExW(
        key.get(), std::wstring(name).c_str(), 0, REG_SZ,
        reinterpret_cast<const BYTE*>(val.c_str()),
        static_cast<DWORD>((val.size() + 1) * sizeof(wchar_t)));
}

bool SettingsManager::read_bool(std::wstring_view subkey, std::wstring_view name, bool def) const {
    UniqueHKey key;
    std::wstring path = full_key(subkey);
    if (::RegOpenKeyExW(HKEY_CURRENT_USER, path.c_str(), 0, KEY_READ, key.put()) != ERROR_SUCCESS) {
        return def;
    }
    DWORD type = 0;
    DWORD bytes = 0;
    std::wstring wname(name);
    if (::RegQueryValueExW(key.get(), wname.c_str(), nullptr, &type, nullptr, &bytes) != ERROR_SUCCESS) {
        return def;
    }
    if (type == REG_DWORD && bytes == sizeof(DWORD)) {
        DWORD v = 0;
        if (::RegQueryValueExW(key.get(), wname.c_str(), nullptr, &type, reinterpret_cast<LPBYTE>(&v), &bytes) == ERROR_SUCCESS) {
            return v != 0;
        }
    } else if ((type == REG_SZ || type == REG_EXPAND_SZ) && bytes >= sizeof(wchar_t)) {
        std::wstring buf((bytes + sizeof(wchar_t) - 1) / sizeof(wchar_t), L'\0');
        DWORD buf_bytes = static_cast<DWORD>(buf.size() * sizeof(wchar_t));
        if (::RegQueryValueExW(key.get(), wname.c_str(), nullptr, &type, reinterpret_cast<LPBYTE>(buf.data()), &buf_bytes) == ERROR_SUCCESS) {
            buf.resize(buf_bytes / sizeof(wchar_t));
            while (!buf.empty() && buf.back() == L'\0') buf.pop_back();
            std::string s = wide_to_utf8(buf);
            for (char& c : s) {
                if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
            }
            if (s == "true" || s == "1" || s == "yes" || s == "on") return true;
            if (s == "false" || s == "0" || s == "no" || s == "off") return false;
        }
    }
    return def;
}

void SettingsManager::write_bool(std::wstring_view subkey, std::wstring_view name, bool value) {
    // Store as "true"/"false" REG_SZ for full compatibility with existing QSettings registry entries
    write_string(subkey, name, value ? L"true" : L"false");
}

std::vector<uint8_t> SettingsManager::read_binary(std::wstring_view subkey, std::wstring_view name) const {
    UniqueHKey key;
    std::wstring path = full_key(subkey);
    if (::RegOpenKeyExW(HKEY_CURRENT_USER, path.c_str(), 0, KEY_READ, key.put()) != ERROR_SUCCESS) {
        return {};
    }
    DWORD type = 0;
    DWORD bytes = 0;
    std::wstring wname(name);
    if (::RegQueryValueExW(key.get(), wname.c_str(), nullptr, &type, nullptr, &bytes) != ERROR_SUCCESS ||
        type != REG_BINARY || bytes == 0) {
        return {};
    }
    std::vector<uint8_t> out(bytes);
    DWORD buf_bytes = bytes;
    if (::RegQueryValueExW(key.get(), wname.c_str(), nullptr, &type, out.data(), &buf_bytes) != ERROR_SUCCESS) {
        return {};
    }
    out.resize(buf_bytes);
    return out;
}

void SettingsManager::write_binary(std::wstring_view subkey, std::wstring_view name, const void* data, size_t size) {
    UniqueHKey key;
    std::wstring path = full_key(subkey);
    if (::RegCreateKeyExW(HKEY_CURRENT_USER, path.c_str(), 0, nullptr, 0, KEY_SET_VALUE, nullptr, key.put(), nullptr) != ERROR_SUCCESS) {
        return;
    }
    ::RegSetValueExW(key.get(), std::wstring(name).c_str(), 0, REG_BINARY, reinterpret_cast<const BYTE*>(data), static_cast<DWORD>(size));
}

std::string SettingsManager::theme_mode() const {
    return normalize_theme(wide_to_utf8(read_string(L"appearance", L"theme", L"system")));
}

void SettingsManager::set_theme_mode(std::string_view mode) {
    const std::string norm = normalize_theme(mode);
    if (norm == theme_mode()) return;
    write_string(L"appearance", L"theme", utf8_to_wide(norm));
    for (auto& cb : theme_cbs_) {
        if (cb) cb(norm);
    }
}

bool SettingsManager::remember_window_state() const {
    return read_bool(L"window", L"remember_state", false);
}

void SettingsManager::set_remember_window_state(bool enabled) {
    if (enabled == remember_window_state()) return;
    write_bool(L"window", L"remember_state", enabled);
}

std::optional<WINDOWPLACEMENT> SettingsManager::window_placement() const {
    auto blob = read_binary(L"window", L"geometry");
    if (blob.size() != 4 + sizeof(WINDOWPLACEMENT)) {
        return std::nullopt; // Safely ignores untagged legacy Qt QByteArray geometry blobs
    }
    if (std::memcmp(blob.data(), kGeometryMagic, 4) != 0) {
        return std::nullopt;
    }
    WINDOWPLACEMENT wp{};
    std::memcpy(&wp, blob.data() + 4, sizeof(WINDOWPLACEMENT));
    if (wp.length != sizeof(WINDOWPLACEMENT)) {
        return std::nullopt;
    }
    return wp;
}

void SettingsManager::set_window_placement(const WINDOWPLACEMENT& wp) {
    std::vector<uint8_t> blob(4 + sizeof(WINDOWPLACEMENT));
    std::memcpy(blob.data(), kGeometryMagic, 4);
    WINDOWPLACEMENT copy = wp;
    copy.length = sizeof(WINDOWPLACEMENT);
    std::memcpy(blob.data() + 4, &copy, sizeof(WINDOWPLACEMENT));
    write_binary(L"window", L"geometry", blob.data(), blob.size());
}

std::string SettingsManager::wheel_action() const {
    return normalize_wheel(wide_to_utf8(read_string(L"interaction", L"wheel_action", L"zoom")));
}

void SettingsManager::set_wheel_action(std::string_view action) {
    const std::string norm = normalize_wheel(action);
    if (norm == wheel_action()) return;
    write_string(L"interaction", L"wheel_action", utf8_to_wide(norm));
    for (auto& cb : wheel_cbs_) {
        if (cb) cb(norm);
    }
}

bool SettingsManager::loop_navigation() const {
    return read_bool(L"navigation", L"loop", false);
}

void SettingsManager::set_loop_navigation(bool enabled) {
    if (enabled == loop_navigation()) return;
    write_bool(L"navigation", L"loop", enabled);
}

bool SettingsManager::confirm_delete() const {
    return read_bool(L"behavior", L"confirm_delete", true);
}

void SettingsManager::set_confirm_delete(bool enabled) {
    if (enabled == confirm_delete()) return;
    write_bool(L"behavior", L"confirm_delete", enabled);
}

std::wstring SettingsManager::last_directory() const {
    return read_string(L"session", L"last_directory", L"");
}

void SettingsManager::set_last_directory(const std::wstring& dir) {
    write_string(L"session", L"last_directory", dir);
}

} // namespace viewra::win32
