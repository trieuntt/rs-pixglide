#pragma once

#include "core/types.hpp"

#include <cstdint>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace viewra {

struct HeifDecodedInfo {
    ImageBuffer image;
    std::string image_format;
    std::string color_mode;
    std::vector<ExifEntry> exif_info;
    std::vector<uint8_t> icc_profile;
    std::vector<uint8_t> raw_exif_tiff;
    std::string error;
};

// Decode HEIC/HEIF/AVIF from an in-memory buffer via delay-loaded libheif (libde265 + dav1d).
HeifDecodedInfo decode_heif_memory(std::span<const uint8_t> bytes, std::wstring_view ext_hint);

// Check libheif runtime availability (triggers delay-load cleanly without SEH crash if DLL missing).
bool is_heif_decoder_ready();

// Lightweight metadata-only extractor (reads ICC & EXIF without decoding HEVC/AV1 pixels).
void extract_heif_metadata_only(
    std::span<const uint8_t> bytes,
    std::vector<uint8_t>& out_icc,
    std::vector<uint8_t>& out_exif_tiff
);

} // namespace viewra
