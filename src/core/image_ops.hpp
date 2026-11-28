#pragma once

#include "core/types.hpp"

#include <utility>

namespace viewra {

// Apply EXIF Orientation (1..8) to a PBGRA8888 ImageBuffer.
ImageBuffer apply_exif_orientation(const ImageBuffer& src, int orientation);

// Rotate buffer by steps_cw * 90 degrees clockwise.
ImageBuffer rotate_buffer_90(const ImageBuffer& src, int steps_cw);

// Flip buffer horizontally and/or vertically.
ImageBuffer flip_buffer(const ImageBuffer& src, bool flip_h, bool flip_v);

// Crop buffer to clamped pixel rectangle [x, y, w, h].
ImageBuffer crop_buffer(const ImageBuffer& src, int x, int y, int w, int h);

// High-quality separable Lanczos-3 resize clamped to [1..16384].
ImageBuffer resize_buffer_lanczos3(const ImageBuffer& src, int target_w, int target_h);

// Compute largest inscribed axis-aligned (width, height) after rotation with zero empty corners (1px inset).
std::pair<int, int> rotated_bounding_size(int width, int height, int rot90_steps = 0, double angle_deg = 0.0);

// Apply 90-deg turns, screen-space mirror/flip, and free angle (-180..+180 deg) with inscribed auto-crop.
ImageBuffer transform_buffer(
    const ImageBuffer& src,
    int rot90_steps,
    bool flip_horizontal,
    bool flip_vertical,
    double angle_deg
);

// Composite a premultiplied PBGRA8888 image onto opaque white (#FFFFFF) for non-alpha formats (JPEG/BMP).
ImageBuffer flatten_alpha_white(const ImageBuffer& src);

// Convert straight RGBA/BGRA <-> premultiplied PBGRA8888 in-place.
void premultiply_bgra_inplace(ImageBuffer& buf);
void unpremultiply_bgra_to_rgba(const ImageBuffer& src, std::vector<uint8_t>& out_rgba);
void unpremultiply_bgra_to_bgra(const ImageBuffer& src, std::vector<uint8_t>& out_bgra);

} // namespace viewra
