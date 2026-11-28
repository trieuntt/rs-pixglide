#pragma once

#include "core/types.hpp"

#include <cstdint>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace viewra {

struct RawDecodedInfo {
    ImageBuffer image;
    std::string image_format = "RAW";
    std::string color_mode = "RGB";
    std::vector<ExifEntry> exif_info;
    std::string error;
};

// Check delay-loaded thread-safe LibRaw (raw_r.dll) runtime availability cleanly.
bool is_raw_decoder_ready();

// Return true if the lowercase file extension is a supported camera RAW format.
bool is_raw_extension(std::wstring_view lower_ext) noexcept;

// Decode camera RAW (.dng, .cr2, .cr3, .nef, .arw, .raf, .orf, .rw2, .pef, .srw) from memory.
// Uses embedded high-resolution JPEG preview when available for instant display, with full LibRaw demosaic fallback.
RawDecodedInfo decode_raw_memory(std::span<const uint8_t> bytes, std::wstring_view ext_hint);

} // namespace viewra
