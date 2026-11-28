#pragma once

#include "core/types.hpp"

#include <cstdint>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace viewra {

struct WicDecodedInfo {
    ImageBuffer image;
    std::string image_format;
    std::string color_mode;
    bool is_animated = false;
    std::vector<ExifEntry> exif_info;
    std::vector<uint8_t> icc_profile;
    std::vector<uint8_t> raw_exif_tiff;
    std::string error;
};

// Apply embedded ICC profile -> sRGB conversion in-place using WIC IWICColorTransform.
void apply_icc_to_srgb(ImageBuffer& buf, std::span<const uint8_t> icc_profile);

// Return true if the ICC profile represents standard sRGB (prevents double-tagging on save).
bool is_srgb_icc_profile(std::span<const uint8_t> icc_profile);

// Decode JPEG/PNG/BMP/TIFF/GIF/ICO from an in-memory buffer via WIC (zero disk file lock).
WicDecodedInfo decode_wic_memory(std::span<const uint8_t> bytes, std::wstring_view ext_hint);

// Decode all composited frames of an animated GIF from memory.
std::vector<AnimationFrame> decode_gif_animation_frames(std::span<const uint8_t> bytes);

// Encode a PBGRA8888 ImageBuffer to PNG, JPEG, BMP, TIFF, GIF, or ICO bytes.
bool encode_wic_bytes(
    const ImageBuffer& img,
    std::wstring_view ext,
    int quality,
    std::span<const uint8_t> icc_srgb,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error
);

// Inspect frame count (>1 means animated) for WIC formats from memory bytes.
int probe_wic_frame_count(std::span<const uint8_t> bytes);

} // namespace viewra
