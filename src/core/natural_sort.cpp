#include "core/natural_sort.hpp"
#include "core/types.hpp"

#include <windows.h>
#include <shlwapi.h>

#include <algorithm>
#include <string>

namespace viewra {

int natural_compare(std::wstring_view a, std::wstring_view b) {
    std::wstring sa(a);
    std::wstring sb(b);
    return ::StrCmpLogicalW(sa.c_str(), sb.c_str());
}

std::vector<std::filesystem::path> scan_directory(const std::filesystem::path& directory) {
    std::vector<std::filesystem::path> result;
    if (directory.empty()) {
        return result;
    }

    std::wstring pattern = directory.wstring();
    if (!pattern.empty() && pattern.back() != L'\\' && pattern.back() != L'/') {
        pattern.push_back(L'\\');
    }
    pattern.push_back(L'*');

    WIN32_FIND_DATAW fd{};
    HANDLE hFind = ::FindFirstFileExW(
        pattern.c_str(),
        FindExInfoBasic,
        &fd,
        FindExSearchNameMatch,
        nullptr,
        FIND_FIRST_EX_LARGE_FETCH
    );
    if (hFind == INVALID_HANDLE_VALUE) {
        return result;
    }

    std::vector<std::wstring> names;
    do {
        if ((fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) {
            continue;
        }
        std::wstring_view name(fd.cFileName);
        const size_t dot = name.rfind(L'.');
        if (dot == std::wstring_view::npos) {
            continue;
        }
        if (is_supported_extension(name.substr(dot))) {
            names.emplace_back(name);
        }
    } while (::FindNextFileW(hFind, &fd));

    ::FindClose(hFind);

    // Zero-allocation comparator sorting raw filename strings before building paths
    std::sort(names.begin(), names.end(), [](const std::wstring& a, const std::wstring& b) {
        return ::StrCmpLogicalW(a.c_str(), b.c_str()) < 0;
    });

    result.reserve(names.size());
    for (const auto& name : names) {
        result.push_back(directory / name);
    }

    return result;
}

} // namespace viewra
