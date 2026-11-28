#pragma once

#include "core/types.hpp"

#include <cstdint>
#include <span>
#include <string>
#include <string_view>
#include <vector>

namespace viewra {

struct ExifData {
    int orientation = 1; // 1..8
    std::vector<ExifEntry> summary;
};

// Compute new EXIF Orientation tag after steps_cw * 90 deg clockwise turns.
int rotate_orientation_tag(int current, int steps_cw) noexcept;

// Human-readable orientation description matching Viewra spec.
std::string_view orientation_label(int orientation) noexcept;

// Parse raw TIFF EXIF bytes (starting at "II" or "MM", or preceded by "Exif\0\0").
ExifData parse_exif_tiff(std::span<const uint8_t> bytes);

// Extract EXIF from a JPEG byte stream (walks markers until SOS, parses APP1 "Exif\0\0").
ExifData extract_jpeg_exif(std::span<const uint8_t> jpeg_bytes);

// Extract raw TIFF EXIF payload (starting at "II"/"MM") from JPEG bytes if present.
std::vector<uint8_t> extract_jpeg_exif_raw(std::span<const uint8_t> jpeg_bytes);

// Losslessly rotate a JPEG by updating ONLY its EXIF Orientation tag (0x0112) without re-encoding pixels.
// If no APP1 Exif exists, inserts a minimal valid APP1 right after SOI.
bool patch_jpeg_exif_orientation(
    std::span<const uint8_t> jpeg_bytes,
    int steps_cw,
    std::vector<uint8_t>& out_jpeg,
    std::string& error
);

// Build a normalized copy of raw TIFF EXIF bytes with Orientation tag (0x0112) set to 1 (if present).
std::vector<uint8_t> normalize_exif_orientation_to_1(std::span<const uint8_t> tiff_bytes);

// Return the byte offset in a JPEG where a new APP1 Exif segment should be inserted
// (after SOI and any immediately-following JFIF APP0 segment to preserve JFIF 1.02 ordering).
size_t jpeg_app1_insert_offset(std::span<const uint8_t> jpeg_bytes) noexcept;

} // namespace viewra
