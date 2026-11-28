#include "win32/win_utils.hpp"

#include <shlobj.h>

#include <vector>

namespace viewra::win32 {

std::wstring utf8_to_wide(std::string_view s) {
    if (s.empty()) return {};
    int len = ::MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (len <= 0) return {};
    std::wstring out(static_cast<size_t>(len), L'\0');
    ::MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), len);
    return out;
}

std::string wide_to_utf8(std::wstring_view ws) {
    if (ws.empty()) return {};
    int len = ::WideCharToMultiByte(CP_UTF8, 0, ws.data(), static_cast<int>(ws.size()), nullptr, 0, nullptr, nullptr);
    if (len <= 0) return {};
    std::string out(static_cast<size_t>(len), '\0');
    ::WideCharToMultiByte(CP_UTF8, 0, ws.data(), static_cast<int>(ws.size()), out.data(), len, nullptr, nullptr);
    return out;
}

DWORD get_windows_build_number() {
    static const DWORD cached_build = []() -> DWORD {
        using RtlGetVersionFn = LONG(WINAPI*)(OSVERSIONINFOEXW*);
        HMODULE ntdll = ::GetModuleHandleW(L"ntdll.dll");
        if (ntdll) {
            auto fn = reinterpret_cast<RtlGetVersionFn>(::GetProcAddress(ntdll, "RtlGetVersion"));
            if (fn) {
                OSVERSIONINFOEXW info{};
                info.dwOSVersionInfoSize = sizeof(info);
                if (fn(&info) == 0 && info.dwBuildNumber > 0) {
                    return info.dwBuildNumber;
                }
            }
        }
        return 19041;
    }();
    return cached_build;
}

std::filesystem::path get_current_exe_path() {
    std::wstring buf(32768, L'\0');
    DWORD len = ::GetModuleFileNameW(nullptr, buf.data(), static_cast<DWORD>(buf.size()));
    if (len == 0 || len >= buf.size()) return {};
    buf.resize(len);
    std::error_code ec;
    auto canonical = std::filesystem::weakly_canonical(std::filesystem::path(buf), ec);
    return ec ? std::filesystem::path(buf) : canonical;
}

std::filesystem::path get_user_home_dir() {
    PWSTR path = nullptr;
    if (SUCCEEDED(::SHGetKnownFolderPath(FOLDERID_Profile, 0, nullptr, &path)) && path) {
        std::filesystem::path res(path);
        ::CoTaskMemFree(path);
        return res;
    }
    std::error_code ec;
    auto cwd = std::filesystem::current_path(ec);
    return ec ? std::filesystem::path(L"C:\\") : cwd;
}

} // namespace viewra::win32
