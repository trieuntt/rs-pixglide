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

// Return true if the ICC profile represents standard sRGB (parses ICC v2/v4 desc/mluc + D50 XYZ primaries).
bool is_srgb_icc_profile(std::span<const uint8_t> icc_profile);

// Decode JPEG/PNG/BMP/TIFF/GIF/ICO from an in-memory buffer via WIC (zero disk file lock).
// When raw_straight_no_icc == true, preserves straight BGRA and skips ICC->sRGB conversion (for lossless rotation).
WicDecodedInfo decode_wic_memory(
    std::span<const uint8_t> bytes,
    std::wstring_view ext_hint,
    bool raw_straight_no_icc = false
);

// Lightweight metadata-only extractor (reads ICC & EXIF without decoding pixels).
void extract_wic_metadata_only(
    std::span<const uint8_t> bytes,
    std::wstring_view ext_hint,
    std::vector<uint8_t>& out_icc,
    std::vector<uint8_t>& out_exif_tiff
);

// Decode composited frames of an animated GIF from memory up to max_total_bytes (default 32 MiB).
std::vector<AnimationFrame> decode_gif_animation_frames(
    std::span<const uint8_t> bytes,
    size_t max_total_bytes = kAnimFrameCacheMaxBytes,
    bool* out_complete = nullptr
);

// Encode a PBGRA8888 (or straight BGRA when input_is_straight == true) ImageBuffer to PNG, JPEG, BMP, TIFF, GIF, or ICO bytes.
bool encode_wic_bytes(
    const ImageBuffer& img,
    std::wstring_view ext,
    int quality,
    std::span<const uint8_t> icc_profile,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error,
    bool input_is_straight = false
);

// Inspect frame count (>1 means animated GIF or multi-page TIFF) for WIC formats from memory bytes.
int probe_wic_frame_count(std::span<const uint8_t> bytes);

} // namespace viewra
