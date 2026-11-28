#pragma once

#include "core/types.hpp"

#include <filesystem>
#include <span>
#include <string>
#include <utility>
#include <vector>

namespace viewra {

// Load and decode any of the 14 supported image formats synchronously (magic-byte first, zero disk lock).
LoadedImage load_image_sync(const std::filesystem::path& path);

// Decode all animation frames from in-memory GIF or WebP bytes.
std::vector<AnimationFrame> decode_animation_frames(
    std::span<const uint8_t> raw_bytes,
    std::wstring_view ext_hint
);

// Return (true, "") if path can be safely overwritten in place after pixel edits.
std::pair<bool, std::string> can_overwrite_in_place(const std::filesystem::path& path);

// Save a PBGRA8888 ImageBuffer atomically to dest (supports PNG, JPG/JPEG/JFIF, WEBP, BMP, TIF/TIFF, GIF, ICO).
std::pair<bool, std::string> save_image_to_path(
    const ImageBuffer& img,
    const std::filesystem::path& dest,
    int quality = 92,
    const std::filesystem::path* source_path = nullptr
);

// Persist a 90-deg increment rotation to disk losslessly and atomically.
std::pair<bool, std::string> save_rotation_lossless(
    const std::filesystem::path& path,
    int steps_cw
);

} // namespace viewra
