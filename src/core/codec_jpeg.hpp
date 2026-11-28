#pragma once

#include "core/types.hpp"

#include <cstdint>
#include <span>
#include <string>
#include <vector>

namespace viewra {

struct JpegDecodedInfo {
    ImageBuffer image;
    std::string color_mode = "RGB";
    std::vector<ExifEntry> exif_info;
    std::vector<uint8_t> icc_profile;
    std::vector<uint8_t> raw_exif_tiff;
    bool fallback_to_wic = false;
    std::string error;
};

// Extract reassembled ICC profile from JPEG APP2 ("ICC_PROFILE\0") markers.
std::vector<uint8_t> extract_jpeg_icc_profile(std::span<const uint8_t> jpeg_bytes);

// SIMD-accelerated JPEG decode directly to BGRA via libjpeg-turbo (TurboJPEG).
// Sets fallback_to_wic=true for exotic colorspaces (e.g. CMYK/YCCK) so caller can delegate to WIC.
JpegDecodedInfo decode_jpeg_memory(std::span<const uint8_t> bytes, bool raw_straight_no_icc = false);

// SIMD-accelerated JPEG encode from PBGRA/BGRA buffer with optional EXIF & ICC preservation.
bool encode_jpeg_bytes(
    const ImageBuffer& img,
    int quality,
    std::span<const uint8_t> icc_profile,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error
);

// True lossless DCT block rotation via TurboJPEG (TJXOPT_PERFECT) with EXIF Orientation normalized to 1.
// Automatically falls back to lossless EXIF Orientation patching if dimensions are not MCU-aligned.
bool rotate_jpeg_lossless_dct(
    std::span<const uint8_t> bytes,
    int steps_cw,
    std::vector<uint8_t>& out_bytes,
    std::string& error,
    bool* out_used_dct = nullptr
);

} // namespace viewra
