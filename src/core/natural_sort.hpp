#pragma once

#include <filesystem>
#include <string_view>
#include <vector>

namespace viewra {

// Windows Explorer-identical natural comparison using Shlwapi StrCmpLogicalW.
int natural_compare(std::wstring_view a, std::wstring_view b);

// Non-recursively scan a directory for the 14 supported image formats, sorted naturally by filename.
std::vector<std::filesystem::path> scan_directory(const std::filesystem::path& directory);

} // namespace viewra
