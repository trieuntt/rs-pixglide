#pragma once

#include "core/types.hpp"

#include <windows.h>

#include <filesystem>
#include <optional>
#include <string>
#include <string_view>

namespace viewra::win32 {

struct ClipboardReadResult {
    std::optional<std::filesystem::path> file_path;
    ImageBuffer image;
};

bool move_to_recycle_bin(const std::filesystem::path& path);
bool show_in_explorer(const std::filesystem::path& path);

std::optional<std::filesystem::path> open_image_file_dialog(HWND owner, const std::wstring& start_dir);
std::optional<std::filesystem::path> save_image_file_dialog(HWND owner, const std::filesystem::path* current_path);

bool copy_text_to_clipboard(HWND owner, std::wstring_view text);
bool copy_image_to_clipboard(HWND owner, const ImageBuffer& img);
ClipboardReadResult read_clipboard_image_or_file(HWND owner);

} // namespace viewra::win32
