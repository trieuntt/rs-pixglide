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

WebpDecodedInfo decode_webp_memory(std::span<const uint8_t> bytes);
std::vector<AnimationFrame> decode_webp_animation_frames(std::span<const uint8_t> bytes);
int probe_webp_frame_count(std::span<const uint8_t> bytes);

bool encode_webp_bytes(
    const ImageBuffer& img,
    bool lossless,
    int quality,
    std::span<const uint8_t> icc_profile,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error
);

} // namespace viewra
