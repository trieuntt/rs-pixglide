#pragma once

#include "core/types.hpp"

#include <cstdint>
#include <span>
#include <string>
#include <vector>

namespace viewra {

struct WebpDecodedInfo {
    ImageBuffer image;
    std::string color_mode;
    bool is_animated = false;
    std::vector<ExifEntry> exif_info;
    std::vector<uint8_t> icc_profile;
    std::vector<uint8_t> raw_exif_tiff;
    std::string error;
};

WebpDecodedInfo decode_webp_memory(std::span<const uint8_t> bytes, bool raw_straight_no_icc = false);

// Decode animated WebP frames up to max_total_bytes (default 32 MiB RAM budget).
// Sets *out_complete = true if every frame of the animation fit within the budget.
std::vector<AnimationFrame> decode_webp_animation_frames(
    std::span<const uint8_t> bytes,
    size_t max_total_bytes = kAnimFrameCacheMaxBytes,
    bool* out_complete = nullptr
);

int probe_webp_frame_count(std::span<const uint8_t> bytes);

// Lightweight metadata-only extractor (reads ICCP/EXIF chunks without pixel decode).
void extract_webp_metadata_only(
    std::span<const uint8_t> bytes,
    std::vector<uint8_t>& out_icc,
    std::vector<uint8_t>& out_exif_tiff
);

bool encode_webp_bytes(
    const ImageBuffer& img,
    bool lossless,
    int quality,
    std::span<const uint8_t> icc_profile,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error,
    bool input_is_straight = false
);

} // namespace viewra
