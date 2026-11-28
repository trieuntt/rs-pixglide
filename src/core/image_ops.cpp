#include "core/image_ops.hpp"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <numbers>
#include <vector>

namespace viewra {
namespace {

constexpr int kMinDim = 1;
constexpr int kMaxDim = 16384;

inline uint8_t clamp_u8(double v) noexcept {
    if (v <= 0.0) return 0;
    if (v >= 255.0) return 255;
    return static_cast<uint8_t>(v + 0.5);
}

inline double sinc(double x) noexcept {
    if (std::abs(x) < 1e-8) return 1.0;
    const double px = std::numbers::pi * x;
    return std::sin(px) / px;
}

inline double lanczos3(double x) noexcept {
    const double ax = std::abs(x);
    if (ax >= 3.0) return 0.0;
    return sinc(ax) * sinc(ax / 3.0);
}

inline double catmull_rom(double x) noexcept {
    const double ax = std::abs(x);
    if (ax < 1.0) {
        return (1.5 * ax - 2.5) * ax * ax + 1.0;
    }
    if (ax < 2.0) {
        return ((-0.5 * ax + 2.5) * ax - 4.0) * ax + 2.0;
    }
    return 0.0;
}

struct Tap {
    int start = 0;
    int count = 0;
    std::vector<float> weights;
};

std::vector<Tap> build_lanczos3_taps(int src_len, int dst_len) {
    std::vector<Tap> taps(static_cast<size_t>(dst_len));
    const double ratio = static_cast<double>(src_len) / static_cast<double>(dst_len);
    const double filter_scale = std::max(1.0, ratio);
    const double support = 3.0 * filter_scale;

    for (int i = 0; i < dst_len; ++i) {
        const double center = (static_cast<double>(i) + 0.5) * ratio - 0.5;
        int left = static_cast<int>(std::floor(center - support));
        int right = static_cast<int>(std::ceil(center + support));
        left = std::max(0, left);
        right = std::min(src_len - 1, right);

        Tap tap;
        tap.start = left;
        tap.count = std::max(1, right - left + 1);
        tap.weights.resize(static_cast<size_t>(tap.count));

        double sum = 0.0;
        for (int k = 0; k < tap.count; ++k) {
            const double d = (static_cast<double>(left + k) - center) / filter_scale;
            const double w = lanczos3(d);
            tap.weights[static_cast<size_t>(k)] = static_cast<float>(w);
            sum += w;
        }
        if (std::abs(sum) > 1e-8) {
            const float inv = static_cast<float>(1.0 / sum);
            for (float& w : tap.weights) w *= inv;
        } else {
            tap.weights[0] = 1.0f;
        }
        taps[static_cast<size_t>(i)] = std::move(tap);
    }
    return taps;
}

} // namespace

ImageBuffer rotate_buffer_90(const ImageBuffer& src, int steps_cw) {
    if (src.empty()) return {};
    const int steps = ((steps_cw % 4) + 4) % 4;
    if (steps == 0) return src;

    const int sw = src.width;
    const int sh = src.height;
    const int dw = (steps % 2 == 1) ? sh : sw;
    const int dh = (steps % 2 == 1) ? sw : sh;
    ImageBuffer dst = ImageBuffer::allocate(dw, dh, src.has_alpha);

    const auto* sp = reinterpret_cast<const uint32_t*>(src.pixels.data());
    auto* dp = reinterpret_cast<uint32_t*>(dst.pixels.data());

    if (steps == 1) { // 90 CW: (x, y) -> (sh - 1 - y, x)
        for (int y = 0; y < sh; ++y) {
            const uint32_t* row = sp + static_cast<size_t>(y) * sw;
            const int dx = sh - 1 - y;
            for (int x = 0; x < sw; ++x) {
                dp[static_cast<size_t>(x) * dw + dx] = row[x];
            }
        }
    } else if (steps == 2) { // 180: (x, y) -> (sw - 1 - x, sh - 1 - y)
        for (int y = 0; y < sh; ++y) {
            const uint32_t* srow = sp + static_cast<size_t>(y) * sw;
            uint32_t* drow = dp + static_cast<size_t>(sh - 1 - y) * dw;
            for (int x = 0; x < sw; ++x) {
                drow[sw - 1 - x] = srow[x];
            }
        }
    } else { // 270 CW (90 CCW): (x, y) -> (y, sw - 1 - x)
        for (int y = 0; y < sh; ++y) {
            const uint32_t* row = sp + static_cast<size_t>(y) * sw;
            for (int x = 0; x < sw; ++x) {
                dp[static_cast<size_t>(sw - 1 - x) * dw + y] = row[x];
            }
        }
    }
    return dst;
}

ImageBuffer flip_buffer(const ImageBuffer& src, bool flip_h, bool flip_v) {
    if (src.empty() || (!flip_h && !flip_v)) return src;
    ImageBuffer dst = ImageBuffer::allocate(src.width, src.height, src.has_alpha);
    const auto* sp = reinterpret_cast<const uint32_t*>(src.pixels.data());
    auto* dp = reinterpret_cast<uint32_t*>(dst.pixels.data());

    for (int y = 0; y < src.height; ++y) {
        const int dy = flip_v ? (src.height - 1 - y) : y;
        const uint32_t* srow = sp + static_cast<size_t>(y) * src.width;
        uint32_t* drow = dp + static_cast<size_t>(dy) * dst.width;
        if (!flip_h) {
            std::memcpy(drow, srow, static_cast<size_t>(src.stride));
        } else {
            for (int x = 0; x < src.width; ++x) {
                drow[src.width - 1 - x] = srow[x];
            }
        }
    }
    return dst;
}

ImageBuffer apply_exif_orientation(const ImageBuffer& src, int orientation) {
    switch (orientation) {
        case 2: return flip_buffer(src, true, false);
        case 3: return rotate_buffer_90(src, 2);
        case 4: return flip_buffer(src, false, true);
        case 5: return flip_buffer(rotate_buffer_90(src, 1), true, false);  // Transpose
        case 6: return rotate_buffer_90(src, 1);                            // 90 CW
        case 7: return flip_buffer(rotate_buffer_90(src, 3), true, false);  // Transverse
        case 8: return rotate_buffer_90(src, 3);                            // 90 CCW
        default: return src;
    }
}

ImageBuffer crop_buffer(const ImageBuffer& src, int x, int y, int w, int h) {
    if (src.empty()) return {};
    const int cx = std::clamp(x, 0, src.width - 1);
    const int cy = std::clamp(y, 0, src.height - 1);
    const int cw = std::clamp(w, 1, src.width - cx);
    const int ch = std::clamp(h, 1, src.height - cy);

    ImageBuffer dst = ImageBuffer::allocate(cw, ch, src.has_alpha);
    for (int row = 0; row < ch; ++row) {
        const uint8_t* sp = src.pixels.data() + static_cast<size_t>(cy + row) * src.stride + static_cast<size_t>(cx) * 4;
        uint8_t* dp = dst.pixels.data() + static_cast<size_t>(row) * dst.stride;
        std::memcpy(dp, sp, static_cast<size_t>(cw) * 4);
    }
    return dst;
}

ImageBuffer resize_buffer_lanczos3(const ImageBuffer& src, int target_w, int target_h) {
    if (src.empty()) return {};
    const int tw = std::clamp(target_w, kMinDim, kMaxDim);
    const int th = std::clamp(target_h, kMinDim, kMaxDim);
    if (src.width == tw && src.height == th) {
        return src;
    }

    // Pass 1: Horizontal resample (src.width x src.height) -> (tw x src.height) in float RGBA
    const auto x_taps = build_lanczos3_taps(src.width, tw);
    std::vector<float> tmp(static_cast<size_t>(tw) * static_cast<size_t>(src.height) * 4, 0.0f);

    for (int y = 0; y < src.height; ++y) {
        const uint8_t* srow = src.pixels.data() + static_cast<size_t>(y) * src.stride;
        float* drow = tmp.data() + static_cast<size_t>(y) * static_cast<size_t>(tw) * 4;
        for (int x = 0; x < tw; ++x) {
            const Tap& tap = x_taps[static_cast<size_t>(x)];
            float b = 0.0f, g = 0.0f, r = 0.0f, a = 0.0f;
            for (int k = 0; k < tap.count; ++k) {
                const float w = tap.weights[static_cast<size_t>(k)];
                const uint8_t* p = srow + static_cast<size_t>(tap.start + k) * 4;
                b += w * static_cast<float>(p[0]);
                g += w * static_cast<float>(p[1]);
                r += w * static_cast<float>(p[2]);
                a += w * static_cast<float>(p[3]);
            }
            drow[x * 4 + 0] = b;
            drow[x * 4 + 1] = g;
            drow[x * 4 + 2] = r;
            drow[x * 4 + 3] = a;
        }
    }

    // Pass 2: Vertical resample (tw x src.height) -> (tw x th) into PBGRA8888
    const auto y_taps = build_lanczos3_taps(src.height, th);
    ImageBuffer dst = ImageBuffer::allocate(tw, th, src.has_alpha);
    const size_t tmp_row_floats = static_cast<size_t>(tw) * 4;

    for (int y = 0; y < th; ++y) {
        const Tap& tap = y_taps[static_cast<size_t>(y)];
        uint8_t* drow = dst.pixels.data() + static_cast<size_t>(y) * dst.stride;
        for (int x = 0; x < tw; ++x) {
            float b = 0.0f, g = 0.0f, r = 0.0f, a = 0.0f;
            for (int k = 0; k < tap.count; ++k) {
                const float w = tap.weights[static_cast<size_t>(k)];
                const float* p = tmp.data() + static_cast<size_t>(tap.start + k) * tmp_row_floats + static_cast<size_t>(x) * 4;
                b += w * p[0];
                g += w * p[1];
                r += w * p[2];
                a += w * p[3];
            }
            const uint8_t out_a = src.has_alpha ? clamp_u8(a) : 255;
            // Keep premultiplied invariant: channel <= out_a
            const double max_c = static_cast<double>(out_a);
            drow[x * 4 + 0] = clamp_u8(std::min(static_cast<double>(b), max_c));
            drow[x * 4 + 1] = clamp_u8(std::min(static_cast<double>(g), max_c));
            drow[x * 4 + 2] = clamp_u8(std::min(static_cast<double>(r), max_c));
            drow[x * 4 + 3] = out_a;
        }
    }

    return dst;
}

std::pair<int, int> rotated_bounding_size(int width, int height, int rot90_steps, double angle_deg) {
    int w1 = ((rot90_steps % 2) != 0) ? height : width;
    int h1 = ((rot90_steps % 2) != 0) ? width : height;
    w1 = std::max(1, w1);
    h1 = std::max(1, h1);

    double norm_angle = std::fmod(angle_deg, 360.0);
    if (norm_angle < 0.0) norm_angle += 360.0;

    if (std::abs(norm_angle) < 1e-6 || std::abs(norm_angle - 360.0) < 1e-6 || std::abs(norm_angle - 180.0) < 1e-6) {
        return {w1, h1};
    }
    if (std::abs(norm_angle - 90.0) < 1e-6 || std::abs(norm_angle - 270.0) < 1e-6) {
        return {h1, w1};
    }

    const double rad = norm_angle * (std::numbers::pi / 180.0);
    const double cos_a = std::abs(std::cos(rad));
    const double sin_a = std::abs(std::sin(rad));
    const double sin_2a = 2.0 * sin_a * cos_a;
    const double cos_2a = std::abs(cos_a * cos_a - sin_a * sin_a);

    double crop_w = 0.0;
    double crop_h = 0.0;
    if (static_cast<double>(std::min(w1, h1)) <= sin_2a * static_cast<double>(std::max(w1, h1)) || cos_2a < 1e-6) {
        const double half_min = 0.5 * static_cast<double>(std::min(w1, h1));
        if (w1 < h1) {
            crop_w = half_min / cos_a;
            crop_h = half_min / sin_a;
        } else {
            crop_w = half_min / sin_a;
            crop_h = half_min / cos_a;
        }
    } else {
        const double signed_cos_2a = cos_a * cos_a - sin_a * sin_a;
        crop_w = (static_cast<double>(w1) * cos_a - static_cast<double>(h1) * sin_a) / signed_cos_2a;
        crop_h = (static_cast<double>(h1) * cos_a - static_cast<double>(w1) * sin_a) / signed_cos_2a;
    }

    const int out_w = std::max(1, static_cast<int>(std::floor(std::abs(crop_w) + 1e-6)) - 1);
    const int out_h = std::max(1, static_cast<int>(std::floor(std::abs(crop_h) + 1e-6)) - 1);
    return {out_w, out_h};
}

ImageBuffer transform_buffer(
    const ImageBuffer& src,
    int rot90_steps,
    bool flip_horizontal,
    bool flip_vertical,
    double angle_deg
) {
    if (src.empty()) return {};

    ImageBuffer img = rotate_buffer_90(src, rot90_steps);
    if (flip_horizontal || flip_vertical) {
        img = flip_buffer(img, flip_horizontal, flip_vertical);
    }

    const double clamped = std::clamp(angle_deg, -180.0, 180.0);
    double norm = std::fmod(clamped, 360.0);
    if (norm < 0.0) norm += 360.0;

    if (std::abs(norm) < 1e-6 || std::abs(norm - 360.0) < 1e-6) return img;
    if (std::abs(norm - 90.0) < 1e-6) return rotate_buffer_90(img, 1);
    if (std::abs(norm - 180.0) < 1e-6) return rotate_buffer_90(img, 2);
    if (std::abs(norm - 270.0) < 1e-6) return rotate_buffer_90(img, 3);

    const auto [out_w, out_h] = rotated_bounding_size(img.width, img.height, 0, clamped);
    ImageBuffer out = ImageBuffer::allocate(out_w, out_h, img.has_alpha);

    // Inverse rotate by -clamped around center (clockwise positive matches screen/Qt convention)
    const double rad = -clamped * (std::numbers::pi / 180.0);
    const double cos_a = std::cos(rad);
    const double sin_a = std::sin(rad);
    const double scx = static_cast<double>(img.width) * 0.5;
    const double scy = static_cast<double>(img.height) * 0.5;
    const double dcx = static_cast<double>(out_w) * 0.5;
    const double dcy = static_cast<double>(out_h) * 0.5;

    for (int dy = 0; dy < out_h; ++dy) {
        const double ry = (static_cast<double>(dy) + 0.5) - dcy;
        uint8_t* drow = out.pixels.data() + static_cast<size_t>(dy) * out.stride;
        for (int dx = 0; dx < out_w; ++dx) {
            const double rx = (static_cast<double>(dx) + 0.5) - dcx;
            const double sx = rx * cos_a - ry * sin_a + scx - 0.5;
            const double sy = rx * sin_a + ry * cos_a + scy - 0.5;

            const int ix = static_cast<int>(std::floor(sx));
            const int iy = static_cast<int>(std::floor(sy));
            const double fx = sx - static_cast<double>(ix);
            const double fy = sy - static_cast<double>(iy);

            double wx[4], wy[4];
            for (int k = 0; k < 4; ++k) {
                wx[k] = catmull_rom(fx - static_cast<double>(k - 1));
                wy[k] = catmull_rom(fy - static_cast<double>(k - 1));
            }

            double b = 0.0, g = 0.0, r = 0.0, a = 0.0;
            for (int ky = 0; ky < 4; ++ky) {
                const int py = std::clamp(iy + ky - 1, 0, img.height - 1);
                const uint8_t* srow = img.pixels.data() + static_cast<size_t>(py) * img.stride;
                const double w_y = wy[ky];
                for (int kx = 0; kx < 4; ++kx) {
                    const int px = std::clamp(ix + kx - 1, 0, img.width - 1);
                    const double w = w_y * wx[kx];
                    const uint8_t* p = srow + static_cast<size_t>(px) * 4;
                    b += w * p[0];
                    g += w * p[1];
                    r += w * p[2];
                    a += w * p[3];
                }
            }

            const uint8_t out_a = img.has_alpha ? clamp_u8(a) : 255;
            const double max_c = static_cast<double>(out_a);
            drow[dx * 4 + 0] = clamp_u8(std::min(b, max_c));
            drow[dx * 4 + 1] = clamp_u8(std::min(g, max_c));
            drow[dx * 4 + 2] = clamp_u8(std::min(r, max_c));
            drow[dx * 4 + 3] = out_a;
        }
    }
    return out;
}

ImageBuffer flatten_alpha_white(const ImageBuffer& src) {
    if (src.empty()) return {};
    ImageBuffer dst = ImageBuffer::allocate(src.width, src.height, false);
    const size_t total = static_cast<size_t>(src.width) * static_cast<size_t>(src.height);
    for (size_t i = 0; i < total; ++i) {
        const uint8_t* sp = &src.pixels[i * 4];
        uint8_t* dp = &dst.pixels[i * 4];
        if (!src.has_alpha || sp[3] == 255) {
            dp[0] = sp[0];
            dp[1] = sp[1];
            dp[2] = sp[2];
            dp[3] = 255;
        } else {
            // Premultiplied over opaque white: out = c_premul + (255 - alpha)
            const int inv_a = 255 - static_cast<int>(sp[3]);
            dp[0] = static_cast<uint8_t>(std::min(255, static_cast<int>(sp[0]) + inv_a));
            dp[1] = static_cast<uint8_t>(std::min(255, static_cast<int>(sp[1]) + inv_a));
            dp[2] = static_cast<uint8_t>(std::min(255, static_cast<int>(sp[2]) + inv_a));
            dp[3] = 255;
        }
    }
    return dst;
}

void premultiply_bgra_inplace(ImageBuffer& buf) {
    if (buf.empty()) return;
    const size_t total = static_cast<size_t>(buf.width) * static_cast<size_t>(buf.height);
    bool any_translucent = false;
    for (size_t i = 0; i < total; ++i) {
        uint8_t* p = &buf.pixels[i * 4];
        const uint32_t a = p[3];
        if (a < 255) {
            any_translucent = true;
            p[0] = static_cast<uint8_t>((static_cast<uint32_t>(p[0]) * a + 127) / 255);
            p[1] = static_cast<uint8_t>((static_cast<uint32_t>(p[1]) * a + 127) / 255);
            p[2] = static_cast<uint8_t>((static_cast<uint32_t>(p[2]) * a + 127) / 255);
        }
    }
    buf.has_alpha = any_translucent;
}

void unpremultiply_bgra_to_rgba(const ImageBuffer& src, std::vector<uint8_t>& out_rgba) {
    const size_t total = static_cast<size_t>(src.width) * static_cast<size_t>(src.height);
    out_rgba.resize(total * 4);
    for (size_t i = 0; i < total; ++i) {
        const uint8_t* sp = &src.pixels[i * 4];
        uint8_t* dp = &out_rgba[i * 4];
        const uint32_t a = src.has_alpha ? sp[3] : 255u;
        if (a == 0) {
            dp[0] = dp[1] = dp[2] = dp[3] = 0;
        } else if (a == 255) {
            dp[0] = sp[2]; // R
            dp[1] = sp[1]; // G
            dp[2] = sp[0]; // B
            dp[3] = 255;
        } else {
            dp[0] = static_cast<uint8_t>(std::min<uint32_t>(255, (static_cast<uint32_t>(sp[2]) * 255 + a / 2) / a));
            dp[1] = static_cast<uint8_t>(std::min<uint32_t>(255, (static_cast<uint32_t>(sp[1]) * 255 + a / 2) / a));
            dp[2] = static_cast<uint8_t>(std::min<uint32_t>(255, (static_cast<uint32_t>(sp[0]) * 255 + a / 2) / a));
            dp[3] = static_cast<uint8_t>(a);
        }
    }
}

void unpremultiply_bgra_to_bgra(const ImageBuffer& src, std::vector<uint8_t>& out_bgra) {
    const size_t total = static_cast<size_t>(src.width) * static_cast<size_t>(src.height);
    out_bgra.resize(total * 4);
    for (size_t i = 0; i < total; ++i) {
        const uint8_t* sp = &src.pixels[i * 4];
        uint8_t* dp = &out_bgra[i * 4];
        const uint32_t a = src.has_alpha ? sp[3] : 255u;
        if (a == 0) {
            dp[0] = dp[1] = dp[2] = dp[3] = 0;
        } else if (a == 255) {
            dp[0] = sp[0];
            dp[1] = sp[1];
            dp[2] = sp[2];
            dp[3] = 255;
        } else {
            dp[0] = static_cast<uint8_t>(std::min<uint32_t>(255, (static_cast<uint32_t>(sp[0]) * 255 + a / 2) / a));
            dp[1] = static_cast<uint8_t>(std::min<uint32_t>(255, (static_cast<uint32_t>(sp[1]) * 255 + a / 2) / a));
            dp[2] = static_cast<uint8_t>(std::min<uint32_t>(255, (static_cast<uint32_t>(sp[2]) * 255 + a / 2) / a));
            dp[3] = static_cast<uint8_t>(a);
        }
    }
}

} // namespace viewra
