#pragma once

#include "core/types.hpp"

#include <cstdint>
#include <span>
#include <string>
#include <vector>

namespace viewra {

struct SvgDecodedInfo {
    ImageBuffer image;
    std::vector<ExifEntry> exif_info;
    std::string error;
};

// Render an SVG file from memory into a high-res PBGRA8888 ImageBuffer (max_dim clamped to [1024, 4096]).
SvgDecodedInfo decode_svg_memory(std::span<const uint8_t> bytes);

} // namespace viewra
