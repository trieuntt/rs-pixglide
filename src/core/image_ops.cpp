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

inline uint8_t clamp_u8_f(float v) noexcept {
    if (v <= 0.0f) return 0;
    if (v >= 255.0f) return 255;
    return static_cast<uint8_t>(v + 0.5f);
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

inline float catmull_rom_f(float x) noexcept {
    const float ax = std::abs(x);
    if (ax < 1.0f) {
        return (1.5f * ax - 2.5f) * ax * ax + 1.0f;
    }
    if (ax < 2.0f) {
        return ((-0.5f * ax + 2.5f) * ax - 4.0f) * ax + 2.0f;
    }
    return 0.0f;
}

struct TapDesc {
    int start = 0;
    int count = 0;
    uint32_t offset = 0;
};

struct FlatTaps {
    std::vector<TapDesc> descs;
    std::vector<float> weights;
};

FlatTaps build_lanczos3_taps(int src_len, int dst_len) {
    FlatTaps out;
    out.descs.resize(static_cast<size_t>(dst_len));
    const double ratio = static_cast<double>(src_len) / static_cast<double>(dst_len);
    const double filter_scale = std::max(1.0, ratio);
    const double support = 3.0 * filter_scale;
    const size_t approx_taps = static_cast<size_t>(std::ceil(2.0 * support + 2.0));
    out.weights.reserve(static_cast<size_t>(dst_len) * approx_taps);

    for (int i = 0; i < dst_len; ++i) {
        const double center = (static_cast<double>(i) + 0.5) * ratio - 0.5;
        int left = std::max(0, static_cast<int>(std::floor(center - support)));
        int right = std::min(src_len - 1, static_cast<int>(std::ceil(center + support)));
        const int count = std::max(1, right - left + 1);
        const uint32_t offset = static_cast<uint32_t>(out.weights.size());

        out.descs[static_cast<size_t>(i)] = {left, count, offset};
        out.weights.resize(out.weights.size() + static_cast<size_t>(count));

        double sum = 0.0;
        for (int k = 0; k < count; ++k) {
            const double d = (static_cast<double>(left + k) - center) / filter_scale;
            const double w = lanczos3(d);
            out.weights[offset + static_cast<size_t>(k)] = static_cast<float>(w);
            sum += w;
        }
        if (std::abs(sum) > 1e-8) {
            const float inv = static_cast<float>(1.0 / sum);
            for (int k = 0; k < count; ++k) {
                out.weights[offset + static_cast<size_t>(k)] *= inv;
            }
        } else {
            out.weights[offset] = 1.0f;
        }
    }
    return out;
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
    if (dst.empty()) return {};

    const auto* sp = reinterpret_cast<const uint32_t*>(src.pixels.data());
    auto* dp = reinterpret_cast<uint32_t*>(dst.pixels.data());

    constexpr int kTile = 32;
    if (steps == 1) { // 90 CW: (x, y) -> (sh - 1 - y, x)
        for (int by = 0; by < sh; by += kTile) {
            const int y_end = std::min(sh, by + kTile);
            for (int bx = 0; bx < sw; bx += kTile) {
                const int x_end = std::min(sw, bx + kTile);
                for (int y = by; y < y_end; ++y) {
                    const uint32_t* row = sp + static_cast<size_t>(y) * sw;
                    const int dx = sh - 1 - y;
                    for (int x = bx; x < x_end; ++x) {
                        dp[static_cast<size_t>(x) * dw + dx] = row[x];
                    }
                }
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
        for (int by = 0; by < sh; by += kTile) {
            const int y_end = std::min(sh, by + kTile);
            for (int bx = 0; bx < sw; bx += kTile) {
                const int x_end = std::min(sw, bx + kTile);
                for (int y = by; y < y_end; ++y) {
                    const uint32_t* row = sp + static_cast<size_t>(y) * sw;
                    for (int x = bx; x < x_end; ++x) {
                        dp[static_cast<size_t>(sw - 1 - x) * dw + y] = row[x];
                    }
                }
            }
        }
    }
    return dst;
}

ImageBuffer flip_buffer(const ImageBuffer& src, bool flip_h, bool flip_v) {
    if (src.empty() || (!flip_h && !flip_v)) return src;
    ImageBuffer dst = ImageBuffer::allocate(src.width, src.height, src.has_alpha);
    if (dst.empty()) return {};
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
    if (dst.empty()) return {};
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

    ImageBuffer dst = ImageBuffer::allocate(tw, th, src.has_alpha);
    if (dst.empty()) return {};

    const FlatTaps x_taps = build_lanczos3_taps(src.width, tw);
    const FlatTaps y_taps = build_lanczos3_taps(src.height, th);

    // Choose pass order that minimizes intermediate memory & work
    const uint64_t h_first_pixels = static_cast<uint64_t>(tw) * static_cast<uint64_t>(src.height);
    const uint64_t v_first_pixels = static_cast<uint64_t>(src.width) * static_cast<uint64_t>(th);

    if (h_first_pixels <= v_first_pixels) {
        std::vector<float> tmp;
        try {
            tmp.resize(static_cast<size_t>(h_first_pixels) * 4u, 0.0f);
        } catch (const std::bad_alloc&) {
            return {};
        }

        // Pass 1: Horizontal (src.width x src.height) -> (tw x src.height)
        const size_t tmp_row_floats = static_cast<size_t>(tw) * 4u;
        for (int y = 0; y < src.height; ++y) {
            const uint8_t* srow = src.pixels.data() + static_cast<size_t>(y) * src.stride;
            float* drow = tmp.data() + static_cast<size_t>(y) * tmp_row_floats;
            for (int x = 0; x < tw; ++x) {
                const TapDesc& tap = x_taps.descs[static_cast<size_t>(x)];
                const float* wptr = x_taps.weights.data() + tap.offset;
                float b = 0.0f, g = 0.0f, r = 0.0f, a = 0.0f;
                const uint8_t* p = srow + static_cast<size_t>(tap.start) * 4u;
                for (int k = 0; k < tap.count; ++k, p += 4) {
                    const float w = wptr[k];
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

        // Pass 2: Vertical (tw x src.height) -> (tw x th), row-major (y -> k -> x) for L1 cache locality & SIMD
        std::vector<float> acc(tmp_row_floats, 0.0f);
        for (int y = 0; y < th; ++y) {
            const TapDesc& tap = y_taps.descs[static_cast<size_t>(y)];
            const float* wptr = y_taps.weights.data() + tap.offset;
            std::fill(acc.begin(), acc.end(), 0.0f);
            for (int k = 0; k < tap.count; ++k) {
                const float w = wptr[k];
                const float* srow = tmp.data() + static_cast<size_t>(tap.start + k) * tmp_row_floats;
                for (size_t i = 0; i < tmp_row_floats; ++i) {
                    acc[i] += w * srow[i];
                }
            }
            uint8_t* drow = dst.pixels.data() + static_cast<size_t>(y) * dst.stride;
            if (src.has_alpha) {
                for (int x = 0; x < tw; ++x) {
                    const uint8_t out_a = clamp_u8_f(acc[x * 4 + 3]);
                    const float max_c = static_cast<float>(out_a);
                    drow[x * 4 + 0] = clamp_u8_f(std::min(acc[x * 4 + 0], max_c));
                    drow[x * 4 + 1] = clamp_u8_f(std::min(acc[x * 4 + 1], max_c));
                    drow[x * 4 + 2] = clamp_u8_f(std::min(acc[x * 4 + 2], max_c));
                    drow[x * 4 + 3] = out_a;
                }
            } else {
                for (int x = 0; x < tw; ++x) {
                    drow[x * 4 + 0] = clamp_u8_f(acc[x * 4 + 0]);
                    drow[x * 4 + 1] = clamp_u8_f(acc[x * 4 + 1]);
                    drow[x * 4 + 2] = clamp_u8_f(acc[x * 4 + 2]);
                    drow[x * 4 + 3] = 255;
                }
            }
        }
    } else {
        // Vertical-first avoids huge intermediates on extreme aspect-ratio transforms
        const size_t tmp_row_floats = static_cast<size_t>(src.width) * 4u;
        std::vector<float> row_acc(tmp_row_floats, 0.0f);
        for (int y = 0; y < th; ++y) {
            const TapDesc& ytap = y_taps.descs[static_cast<size_t>(y)];
            const float* yw = y_taps.weights.data() + ytap.offset;
            std::fill(row_acc.begin(), row_acc.end(), 0.0f);
            for (int k = 0; k < ytap.count; ++k) {
                const float w = yw[k];
                const uint8_t* srow = src.pixels.data() + static_cast<size_t>(ytap.start + k) * src.stride;
                for (size_t i = 0; i < tmp_row_floats; ++i) {
                    row_acc[i] += w * static_cast<float>(srow[i]);
                }
            }
            uint8_t* drow = dst.pixels.data() + static_cast<size_t>(y) * dst.stride;
            for (int x = 0; x < tw; ++x) {
                const TapDesc& xtap = x_taps.descs[static_cast<size_t>(x)];
                const float* xw = x_taps.weights.data() + xtap.offset;
                float b = 0.0f, g = 0.0f, r = 0.0f, a = 0.0f;
                const float* p = row_acc.data() + static_cast<size_t>(xtap.start) * 4u;
                for (int k = 0; k < xtap.count; ++k, p += 4) {
                    const float w = xw[k];
                    b += w * p[0];
                    g += w * p[1];
                    r += w * p[2];
                    a += w * p[3];
                }
                const uint8_t out_a = src.has_alpha ? clamp_u8_f(a) : 255;
                const float max_c = static_cast<float>(out_a);
                drow[x * 4 + 0] = clamp_u8_f(std::min(b, max_c));
                drow[x * 4 + 1] = clamp_u8_f(std::min(g, max_c));
                drow[x * 4 + 2] = clamp_u8_f(std::min(r, max_c));
                drow[x * 4 + 3] = out_a;
            }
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

    const int steps = ((rot90_steps % 4) + 4) % 4;
    ImageBuffer tmp_img;
    const ImageBuffer* img_ptr = &src;
    if (steps != 0) {
        tmp_img = rotate_buffer_90(src, steps);
        if (tmp_img.empty()) return {};
        img_ptr = &tmp_img;
    }
    if (flip_horizontal || flip_vertical) {
        tmp_img = flip_buffer(*img_ptr, flip_horizontal, flip_vertical);
        if (tmp_img.empty()) return {};
        img_ptr = &tmp_img;
    }
    const ImageBuffer& img = *img_ptr;

    const double clamped = std::clamp(angle_deg, -180.0, 180.0);
    double norm = std::fmod(clamped, 360.0);
    if (norm < 0.0) norm += 360.0;

    if (std::abs(norm) < 1e-6 || std::abs(norm - 360.0) < 1e-6) {
        return (img_ptr == &tmp_img) ? std::move(tmp_img) : img;
    }
    if (std::abs(norm - 90.0) < 1e-6) return rotate_buffer_90(img, 1);
    if (std::abs(norm - 180.0) < 1e-6) return rotate_buffer_90(img, 2);
    if (std::abs(norm - 270.0) < 1e-6) return rotate_buffer_90(img, 3);

    const auto [out_w, out_h] = rotated_bounding_size(img.width, img.height, 0, clamped);
    ImageBuffer out = ImageBuffer::allocate(out_w, out_h, img.has_alpha);
    if (out.empty()) return {};

    // Inverse rotate by -clamped around center (clockwise positive matches screen convention)
    const double rad = -clamped * (std::numbers::pi / 180.0);
    const double cos_d = std::cos(rad);
    const double sin_d = std::sin(rad);
    const double scx = static_cast<double>(img.width) * 0.5;
    const double scy = static_cast<double>(img.height) * 0.5;
    const double dcx = static_cast<double>(out_w) * 0.5;
    const double dcy = static_cast<double>(out_h) * 0.5;
    const int max_x = img.width - 1;
    const int max_y = img.height - 1;
    const size_t src_stride = static_cast<size_t>(img.stride);
    const uint8_t* src_base = img.pixels.data();
    const bool has_alpha = img.has_alpha;

    for (int dy = 0; dy < out_h; ++dy) {
        const double ry = (static_cast<double>(dy) + 0.5) - dcy;
        const double rx0 = 0.5 - dcx;
        double sx = rx0 * cos_d - ry * sin_d + scx - 0.5;
        double sy = rx0 * sin_d + ry * cos_d + scy - 0.5;
        uint8_t* drow = out.pixels.data() + static_cast<size_t>(dy) * out.stride;

        for (int dx = 0; dx < out_w; ++dx, sx += cos_d, sy += sin_d) {
            const int ix = static_cast<int>(std::floor(sx));
            const int iy = static_cast<int>(std::floor(sy));
            const float fx = static_cast<float>(sx - static_cast<double>(ix));
            const float fy = static_cast<float>(sy - static_cast<double>(iy));

            const float wx0 = catmull_rom_f(fx + 1.0f);
            const float wx1 = catmull_rom_f(fx);
            const float wx2 = catmull_rom_f(fx - 1.0f);
            const float wx3 = catmull_rom_f(fx - 2.0f);

            const float wy[4] = {
                catmull_rom_f(fy + 1.0f),
                catmull_rom_f(fy),
                catmull_rom_f(fy - 1.0f),
                catmull_rom_f(fy - 2.0f),
            };

            float b = 0.0f, g = 0.0f, r = 0.0f, a = 0.0f;
            if (ix >= 1 && ix + 2 <= max_x && iy >= 1 && iy + 2 <= max_y) {
                // Fast interior path: zero per-tap clamping
                const uint8_t* row_ptr = src_base + static_cast<size_t>(iy - 1) * src_stride + static_cast<size_t>(ix - 1) * 4u;
                for (int ky = 0; ky < 4; ++ky, row_ptr += src_stride) {
                    const float w_y = wy[ky];
                    const float rb = wx0 * row_ptr[0] + wx1 * row_ptr[4] + wx2 * row_ptr[8] + wx3 * row_ptr[12];
                    const float rg = wx0 * row_ptr[1] + wx1 * row_ptr[5] + wx2 * row_ptr[9] + wx3 * row_ptr[13];
                    const float rr = wx0 * row_ptr[2] + wx1 * row_ptr[6] + wx2 * row_ptr[10] + wx3 * row_ptr[14];
                    b += w_y * rb;
                    g += w_y * rg;
                    r += w_y * rr;
                    if (has_alpha) {
                        const float ra = wx0 * row_ptr[3] + wx1 * row_ptr[7] + wx2 * row_ptr[11] + wx3 * row_ptr[15];
                        a += w_y * ra;
                    }
                }
            } else {
                const float wx[4] = {wx0, wx1, wx2, wx3};
                for (int ky = 0; ky < 4; ++ky) {
                    const int py = std::clamp(iy + ky - 1, 0, max_y);
                    const uint8_t* srow = src_base + static_cast<size_t>(py) * src_stride;
                    const float w_y = wy[ky];
                    for (int kx = 0; kx < 4; ++kx) {
                        const int px = std::clamp(ix + kx - 1, 0, max_x);
                        const float w = w_y * wx[kx];
                        const uint8_t* p = srow + static_cast<size_t>(px) * 4u;
                        b += w * p[0];
                        g += w * p[1];
                        r += w * p[2];
                        if (has_alpha) a += w * p[3];
                    }
                }
            }

            const uint8_t out_a = has_alpha ? clamp_u8_f(a) : 255;
            const float max_c = static_cast<float>(out_a);
            drow[dx * 4 + 0] = clamp_u8_f(std::min(b, max_c));
            drow[dx * 4 + 1] = clamp_u8_f(std::min(g, max_c));
            drow[dx * 4 + 2] = clamp_u8_f(std::min(r, max_c));
            drow[dx * 4 + 3] = out_a;
        }
    }
    return out;
}

ImageBuffer flatten_alpha_white(const ImageBuffer& src) {
    if (src.empty()) return {};
    ImageBuffer dst = ImageBuffer::allocate(src.width, src.height, false);
    if (dst.empty()) return {};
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
