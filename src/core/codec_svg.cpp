#include "core/codec_svg.hpp"

#include <lunasvg.h>

#include <algorithm>
#include <cmath>
#include <cstring>

namespace viewra {

SvgDecodedInfo decode_svg_memory(std::span<const uint8_t> bytes) {
    SvgDecodedInfo info;
    if (bytes.empty()) {
        info.error = "Unable to open SVG image: invalid or corrupted SVG.";
        return info;
    }

    auto doc = lunasvg::Document::loadFromData(
        reinterpret_cast<const char*>(bytes.data()), bytes.size());
    if (!doc) {
        info.error = "Unable to open SVG image: invalid or corrupted SVG.";
        return info;
    }

    double base_w = doc->width();
    double base_h = doc->height();
    if (!std::isfinite(base_w) || !std::isfinite(base_h) || base_w <= 0.0 || base_h <= 0.0) {
        auto box = doc->boundingBox();
        if (std::isfinite(box.w) && std::isfinite(box.h) && box.w > 0.0f && box.h > 0.0f) {
            base_w = static_cast<double>(box.w);
            base_h = static_cast<double>(box.h);
        } else {
            base_w = 512.0;
            base_h = 512.0;
        }
    }

    const double max_dim = std::max(base_w, base_h);
    double scale = 1.0;
    if (max_dim < 1024.0) {
        scale = 1024.0 / max_dim;
    } else if (max_dim > 4096.0) {
        scale = 4096.0 / max_dim;
    }

    const int render_w = std::clamp(static_cast<int>(std::llround(base_w * scale)), 1, 4096);
    const int render_h = std::clamp(static_cast<int>(std::llround(base_h * scale)), 1, 4096);

    auto bmp = doc->renderToBitmap(render_w, render_h, 0x00000000u);
    if (bmp.isNull() || bmp.width() <= 0 || bmp.height() <= 0) {
        info.error = "Unable to render SVG image.";
        return info;
    }

    // lunasvg::Bitmap stores premultiplied ARGB32 (little-endian bytes: B, G, R, A == PBGRA8888!)
    ImageBuffer buf = ImageBuffer::allocate(bmp.width(), bmp.height(), true);
    if (buf.empty()) {
        info.error = "Unable to allocate SVG pixel buffer.";
        return info;
    }
    for (int y = 0; y < bmp.height(); ++y) {
        std::memcpy(
            buf.pixels.data() + static_cast<size_t>(y) * buf.stride,
            bmp.data() + static_cast<size_t>(y) * bmp.stride(),
            static_cast<size_t>(bmp.width()) * 4
        );
    }

    const int orig_w = static_cast<int>(std::llround(base_w));
    const int orig_h = static_cast<int>(std::llround(base_h));
    if (orig_w != render_w || orig_h != render_h) {
        info.exif_info.push_back({
            "Vector ViewBox",
            std::to_string(orig_w) + " × " + std::to_string(orig_h)
        });
    }

    info.image = std::move(buf);
    return info;
}

} // namespace viewra
