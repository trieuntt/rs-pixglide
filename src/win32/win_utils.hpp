#pragma once

#include <windows.h>
#include <filesystem>
#include <string>
#include <string_view>

namespace viewra::win32 {

std::wstring utf8_to_wide(std::string_view s);
std::string wide_to_utf8(std::wstring_view ws);
DWORD get_windows_build_number();
std::filesystem::path get_current_exe_path();
std::filesystem::path get_user_home_dir();

struct UniqueHandle {
    HANDLE h = nullptr;
    UniqueHandle() = default;
    explicit UniqueHandle(HANDLE handle) : h(handle) {}
    ~UniqueHandle() { reset(); }
    UniqueHandle(const UniqueHandle&) = delete;
    UniqueHandle& operator=(const UniqueHandle&) = delete;
    UniqueHandle(UniqueHandle&& o) noexcept : h(o.h) { o.h = nullptr; }
    UniqueHandle& operator=(UniqueHandle&& o) noexcept {
        if (this != &o) { reset(); h = o.h; o.h = nullptr; }
        return *this;
    }
    void reset(HANDLE nh = nullptr) noexcept {
        if (h && h != INVALID_HANDLE_VALUE) ::CloseHandle(h);
        h = nh;
    }
    explicit operator bool() const noexcept { return h && h != INVALID_HANDLE_VALUE; }
    HANDLE get() const noexcept { return h; }
};

struct UniqueHKey {
    HKEY k = nullptr;
    UniqueHKey() = default;
    explicit UniqueHKey(HKEY key) : k(key) {}
    ~UniqueHKey() { reset(); }
    UniqueHKey(const UniqueHKey&) = delete;
    UniqueHKey& operator=(const UniqueHKey&) = delete;
    UniqueHKey(UniqueHKey&& o) noexcept : k(o.k) { o.k = nullptr; }
    UniqueHKey& operator=(UniqueHKey&& o) noexcept {
        if (this != &o) { reset(); k = o.k; o.k = nullptr; }
        return *this;
    }
    void reset(HKEY nk = nullptr) noexcept {
        if (k) ::RegCloseKey(k);
        k = nk;
    }
    explicit operator bool() const noexcept { return k != nullptr; }
    HKEY get() const noexcept { return k; }
    HKEY* put() noexcept { reset(); return &k; }
};

} // namespace viewra::win32
