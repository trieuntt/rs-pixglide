#pragma once

#include "core/types.hpp"

#include <cstdint>
#include <span>
#include <string>
#include <vector>

namespace viewra {

struct JxlDecodedInfo {
    ImageBuffer image;
    std::string color_mode = "RGB";
    bool is_animated = false;
    std::vector<ExifEntry> exif_info;
    std::vector<uint8_t> icc_profile;
    std::vector<uint8_t> raw_exif_tiff;
    std::string error;
};

// Check delay-loaded libjxl runtime availability cleanly without SEH crash.
bool is_jxl_decoder_ready();

// Decode static or first frame of JPEG XL (.jxl) from memory via delay-loaded libjxl.
JxlDecodedInfo decode_jxl_memory(std::span<const uint8_t> bytes);

// Decode composited frames of an animated JPEG XL up to max_total_bytes (default 32 MiB).
std::vector<AnimationFrame> decode_jxl_animation_frames(
    std::span<const uint8_t> bytes,
    size_t max_total_bytes = kAnimFrameCacheMaxBytes,
    bool* out_complete = nullptr
);

// Lightweight metadata-only extractor (reads ICC & EXIF box without decoding pixels).
void extract_jxl_metadata_only(
    std::span<const uint8_t> bytes,
    std::vector<uint8_t>& out_icc,
    std::vector<uint8_t>& out_exif_tiff
);

} // namespace viewra
