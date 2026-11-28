#include "core/codec_jxl.hpp"
#include "core/codec_wic.hpp"
#include "core/exif.hpp"
#include "core/image_ops.hpp"

#include <windows.h>
#include <jxl/decode.h>
#include <jxl/decode_cxx.h>
#include <jxl/resizable_parallel_runner.h>
#include <jxl/resizable_parallel_runner_cxx.h>

#include <algorithm>
#include <cstring>

namespace viewra {
namespace {

bool ensure_jxl_dll_loaded() noexcept {
    static const bool loaded = []() noexcept -> bool {
        HMODULE m1 = ::LoadLibraryW(L"jxl.dll");
        HMODULE m2 = ::LoadLibraryW(L"jxl_threads.dll");
        return m1 != nullptr && m2 != nullptr;
    }();
    return loaded;
}

void parse_jxl_exif_box(
    const std::vector<uint8_t>& box_bytes,
    std::vector<uint8_t>& out_exif_tiff,
    std::vector<ExifEntry>* out_summary
) {
    if (box_bytes.size() <= 4) return;
    const uint32_t tiff_skip =
        (static_cast<uint32_t>(box_bytes[0]) << 24) |
        (static_cast<uint32_t>(box_bytes[1]) << 16) |
        (static_cast<uint32_t>(box_bytes[2]) << 8) |
        static_cast<uint32_t>(box_bytes[3]);
    const size_t tiff_off = 4 + static_cast<size_t>(tiff_skip);
    if (tiff_off >= box_bytes.size()) return;
    auto span = std::span<const uint8_t>(box_bytes).subspan(tiff_off);
    out_exif_tiff.assign(span.begin(), span.end());
    if (out_summary) {
        auto parsed = parse_exif_tiff(span);
        *out_summary = std::move(parsed.summary);
    }
}

ImageBuffer rgba_to_pbgra_with_icc(
    const std::vector<uint8_t>& rgba,
    int w,
    int h,
    bool may_alpha,
    std::span<const uint8_t> icc_profile
) {
    ImageBuffer buf = ImageBuffer::allocate(w, h, may_alpha);
    if (buf.empty()) return {};

    bool any_translucent = false;
    const size_t total = static_cast<size_t>(w) * static_cast<size_t>(h);
    for (size_t i = 0; i < total; ++i) {
        const uint8_t r = rgba[i * 4 + 0];
        const uint8_t g = rgba[i * 4 + 1];
        const uint8_t b = rgba[i * 4 + 2];
        const uint8_t a = may_alpha ? rgba[i * 4 + 3] : 255;
        buf.pixels[i * 4 + 0] = b;
        buf.pixels[i * 4 + 1] = g;
        buf.pixels[i * 4 + 2] = r;
        buf.pixels[i * 4 + 3] = a;
        if (a < 255) any_translucent = true;
    }
    buf.has_alpha = any_translucent;
    if (buf.has_alpha) {
        premultiply_bgra_inplace(buf);
    }
    if (!icc_profile.empty()) {
        apply_icc_to_srgb(buf, icc_profile);
    }
    return buf;
}

} // namespace

bool is_jxl_decoder_ready() {
    if (!ensure_jxl_dll_loaded()) return false;
    return JxlDecoderVersion() > 0;
}

void extract_jxl_metadata_only(
    std::span<const uint8_t> bytes,
    std::vector<uint8_t>& out_icc,
    std::vector<uint8_t>& out_exif_tiff
) {
    out_icc.clear();
    out_exif_tiff.clear();
    if (bytes.empty() || !ensure_jxl_dll_loaded()) return;

    auto dec = JxlDecoderMake(nullptr);
    if (!dec) return;
    if (JxlDecoderSubscribeEvents(dec.get(), JXL_DEC_COLOR_ENCODING | JXL_DEC_BOX) != JXL_DEC_SUCCESS) {
        return;
    }
    JxlDecoderSetDecompressBoxes(dec.get(), JXL_TRUE);
    JxlDecoderSetInput(dec.get(), bytes.data(), bytes.size());
    JxlDecoderCloseInput(dec.get());

    std::vector<uint8_t> exif_box;
    bool reading_exif = false;

    for (;;) {
        JxlDecoderStatus st = JxlDecoderProcessInput(dec.get());
        if (st == JXL_DEC_COLOR_ENCODING) {
            size_t icc_sz = 0;
            if (JxlDecoderGetICCProfileSize(dec.get(), JXL_COLOR_PROFILE_TARGET_DATA, &icc_sz) == JXL_DEC_SUCCESS &&
                icc_sz > 0 && icc_sz < 16 * 1024 * 1024) {
                out_icc.resize(icc_sz);
                if (JxlDecoderGetColorAsICCProfile(dec.get(), JXL_COLOR_PROFILE_TARGET_DATA, out_icc.data(), icc_sz) != JXL_DEC_SUCCESS) {
                    out_icc.clear();
                }
            }
        } else if (st == JXL_DEC_BOX) {
            if (reading_exif) {
                const size_t remaining = JxlDecoderReleaseBoxBuffer(dec.get());
                if (remaining <= exif_box.size()) exif_box.resize(exif_box.size() - remaining);
                parse_jxl_exif_box(exif_box, out_exif_tiff, nullptr);
                reading_exif = false;
            }
            JxlBoxType btype{};
            if (JxlDecoderGetBoxType(dec.get(), btype, JXL_TRUE) == JXL_DEC_SUCCESS &&
                std::memcmp(btype, "Exif", 4) == 0 && out_exif_tiff.empty()) {
                exif_box.resize(4096);
                if (JxlDecoderSetBoxBuffer(dec.get(), exif_box.data(), exif_box.size()) == JXL_DEC_SUCCESS) {
                    reading_exif = true;
                }
            }
        } else if (st == JXL_DEC_BOX_NEED_MORE_OUTPUT && reading_exif) {
            const size_t remaining = JxlDecoderReleaseBoxBuffer(dec.get());
            const size_t written = exif_box.size() - remaining;
            if (exif_box.size() >= 4 * 1024 * 1024) {
                reading_exif = false;
                continue;
            }
            exif_box.resize(exif_box.size() * 2);
            JxlDecoderSetBoxBuffer(dec.get(), exif_box.data() + written, exif_box.size() - written);
        } else if (st == JXL_DEC_SUCCESS || st == JXL_DEC_ERROR || st == JXL_DEC_NEED_MORE_INPUT) {
            if (reading_exif) {
                const size_t remaining = JxlDecoderReleaseBoxBuffer(dec.get());
                if (remaining <= exif_box.size()) exif_box.resize(exif_box.size() - remaining);
                parse_jxl_exif_box(exif_box, out_exif_tiff, nullptr);
            }
            break;
        }
    }
}

JxlDecodedInfo decode_jxl_memory(std::span<const uint8_t> bytes) {
    JxlDecodedInfo info;
    if (bytes.empty()) {
        info.error = "Unable to open JPEG XL image: file is empty.";
        return info;
    }
    if (!ensure_jxl_dll_loaded()) {
        info.error = "Unable to open JPEG XL image: jxl.dll codec library is missing.";
        return info;
    }

    auto runner = JxlResizableParallelRunnerMake(nullptr);
    auto dec = JxlDecoderMake(nullptr);
    if (!runner || !dec) {
        info.error = "Unable to initialize JPEG XL decoder.";
        return info;
    }

    if (JxlDecoderSetParallelRunner(dec.get(), JxlResizableParallelRunner, runner.get()) != JXL_DEC_SUCCESS) {
        info.error = "Unable to configure JPEG XL thread runner.";
        return info;
    }

    if (JxlDecoderSubscribeEvents(
            dec.get(),
            JXL_DEC_BASIC_INFO | JXL_DEC_COLOR_ENCODING | JXL_DEC_FULL_IMAGE | JXL_DEC_BOX) != JXL_DEC_SUCCESS) {
        info.error = "Unable to configure JPEG XL decoder events.";
        return info;
    }
    JxlDecoderSetDecompressBoxes(dec.get(), JXL_TRUE);
    JxlDecoderSetInput(dec.get(), bytes.data(), bytes.size());
    JxlDecoderCloseInput(dec.get());

    JxlBasicInfo basic{};
    bool got_basic = false;
    bool got_image = false;
    std::vector<uint8_t> rgba;
    std::vector<uint8_t> exif_box;
    bool reading_exif = false;
    const JxlPixelFormat pixel_fmt{4, JXL_TYPE_UINT8, JXL_NATIVE_ENDIAN, 0};

    auto finish_exif = [&]() {
        if (!reading_exif) return;
        const size_t remaining = JxlDecoderReleaseBoxBuffer(dec.get());
        if (remaining <= exif_box.size()) exif_box.resize(exif_box.size() - remaining);
        parse_jxl_exif_box(exif_box, info.raw_exif_tiff, &info.exif_info);
        reading_exif = false;
    };

    for (;;) {
        JxlDecoderStatus st = JxlDecoderProcessInput(dec.get());
        if (st == JXL_DEC_BASIC_INFO) {
            if (JxlDecoderGetBasicInfo(dec.get(), &basic) != JXL_DEC_SUCCESS) {
                info.error = "Unable to read JPEG XL basic info.";
                return info;
            }
            if (basic.xsize == 0 || basic.ysize == 0 ||
                basic.xsize > static_cast<uint32_t>(kMaxImageDimension) ||
                basic.ysize > static_cast<uint32_t>(kMaxImageDimension) ||
                static_cast<uint64_t>(basic.xsize) * static_cast<uint64_t>(basic.ysize) * 4ULL > kMaxImageBytes) {
                info.error = "JPEG XL image dimensions exceed safe memory limits.";
                return info;
            }
            JxlResizableParallelRunnerSetThreads(
                runner.get(),
                JxlResizableParallelRunnerSuggestThreads(basic.xsize, basic.ysize));
            info.is_animated = (basic.have_animation == JXL_TRUE);
            got_basic = true;
        } else if (st == JXL_DEC_COLOR_ENCODING) {
            size_t icc_sz = 0;
            if (JxlDecoderGetICCProfileSize(dec.get(), JXL_COLOR_PROFILE_TARGET_DATA, &icc_sz) == JXL_DEC_SUCCESS &&
                icc_sz > 0 && icc_sz < 16 * 1024 * 1024) {
                info.icc_profile.resize(icc_sz);
                if (JxlDecoderGetColorAsICCProfile(dec.get(), JXL_COLOR_PROFILE_TARGET_DATA,
                                                   info.icc_profile.data(), icc_sz) != JXL_DEC_SUCCESS) {
                    info.icc_profile.clear();
                }
            }
        } else if (st == JXL_DEC_NEED_IMAGE_OUT_BUFFER) {
            if (!got_basic) {
                info.error = "Invalid JPEG XL stream ordering.";
                return info;
            }
            size_t out_sz = 0;
            if (JxlDecoderImageOutBufferSize(dec.get(), &pixel_fmt, &out_sz) != JXL_DEC_SUCCESS ||
                out_sz > kMaxImageBytes) {
                info.error = "Invalid JPEG XL output buffer size.";
                return info;
            }
            rgba.resize(out_sz);
            if (JxlDecoderSetImageOutBuffer(dec.get(), &pixel_fmt, rgba.data(), rgba.size()) != JXL_DEC_SUCCESS) {
                info.error = "Unable to bind JPEG XL output buffer.";
                return info;
            }
        } else if (st == JXL_DEC_FULL_IMAGE) {
            got_image = true;
            if (info.is_animated) {
                // Stop after first frame; animation frames decoded separately in decode_jxl_animation_frames
                break;
            }
        } else if (st == JXL_DEC_BOX) {
            finish_exif();
            JxlBoxType btype{};
            if (JxlDecoderGetBoxType(dec.get(), btype, JXL_TRUE) == JXL_DEC_SUCCESS &&
                std::memcmp(btype, "Exif", 4) == 0 && info.raw_exif_tiff.empty()) {
                exif_box.resize(4096);
                if (JxlDecoderSetBoxBuffer(dec.get(), exif_box.data(), exif_box.size()) == JXL_DEC_SUCCESS) {
                    reading_exif = true;
                }
            }
        } else if (st == JXL_DEC_BOX_NEED_MORE_OUTPUT && reading_exif) {
            const size_t remaining = JxlDecoderReleaseBoxBuffer(dec.get());
            const size_t written = exif_box.size() - remaining;
            if (exif_box.size() >= 4 * 1024 * 1024) {
                reading_exif = false;
                continue;
            }
            exif_box.resize(exif_box.size() * 2);
            JxlDecoderSetBoxBuffer(dec.get(), exif_box.data() + written, exif_box.size() - written);
        } else if (st == JXL_DEC_SUCCESS) {
            finish_exif();
            break;
        } else {
            finish_exif();
            if (!got_image) {
                info.error = "Unable to decode JPEG XL image: corrupted or unsupported stream.";
                return info;
            }
            break;
        }
    }

    if (!got_basic || !got_image || rgba.size() < static_cast<size_t>(basic.xsize) * static_cast<size_t>(basic.ysize) * 4) {
        info.error = "Unable to decode JPEG XL image pixels.";
        return info;
    }

    const bool may_alpha = (basic.alpha_bits > 0);
    info.image = rgba_to_pbgra_with_icc(
        rgba, static_cast<int>(basic.xsize), static_cast<int>(basic.ysize), may_alpha, info.icc_profile);
    if (info.image.empty()) {
        info.error = "Unable to allocate JPEG XL output buffer.";
        return info;
    }
    info.color_mode = info.image.has_alpha ? "RGBA" : "RGB";
    return info;
}

std::vector<AnimationFrame> decode_jxl_animation_frames(
    std::span<const uint8_t> bytes,
    size_t max_total_bytes,
    bool* out_complete
) {
    if (out_complete) *out_complete = false;
    std::vector<AnimationFrame> frames;
    if (bytes.empty() || !ensure_jxl_dll_loaded()) return frames;

    auto runner = JxlResizableParallelRunnerMake(nullptr);
    auto dec = JxlDecoderMake(nullptr);
    if (!runner || !dec) return frames;
    if (JxlDecoderSetParallelRunner(dec.get(), JxlResizableParallelRunner, runner.get()) != JXL_DEC_SUCCESS) {
        return frames;
    }
    if (JxlDecoderSubscribeEvents(
            dec.get(),
            JXL_DEC_BASIC_INFO | JXL_DEC_COLOR_ENCODING | JXL_DEC_FRAME | JXL_DEC_FULL_IMAGE) != JXL_DEC_SUCCESS) {
        return frames;
    }
    JxlDecoderSetInput(dec.get(), bytes.data(), bytes.size());
    JxlDecoderCloseInput(dec.get());

    JxlBasicInfo basic{};
    bool got_basic = false;
    std::vector<uint8_t> icc;
    std::vector<uint8_t> rgba;
    const JxlPixelFormat pixel_fmt{4, JXL_TYPE_UINT8, JXL_NATIVE_ENDIAN, 0};
    uint32_t current_delay_ms = 100;
    size_t total_bytes = 0;
    bool hit_budget = false;

    for (;;) {
        JxlDecoderStatus st = JxlDecoderProcessInput(dec.get());
        if (st == JXL_DEC_BASIC_INFO) {
            if (JxlDecoderGetBasicInfo(dec.get(), &basic) != JXL_DEC_SUCCESS) break;
            if (basic.xsize == 0 || basic.ysize == 0 ||
                basic.xsize > static_cast<uint32_t>(kMaxImageDimension) ||
                basic.ysize > static_cast<uint32_t>(kMaxImageDimension)) {
                break;
            }
            JxlResizableParallelRunnerSetThreads(
                runner.get(),
                JxlResizableParallelRunnerSuggestThreads(basic.xsize, basic.ysize));
            got_basic = true;
        } else if (st == JXL_DEC_COLOR_ENCODING) {
            size_t icc_sz = 0;
            if (JxlDecoderGetICCProfileSize(dec.get(), JXL_COLOR_PROFILE_TARGET_DATA, &icc_sz) == JXL_DEC_SUCCESS &&
                icc_sz > 0 && icc_sz < 16 * 1024 * 1024) {
                icc.resize(icc_sz);
                if (JxlDecoderGetColorAsICCProfile(dec.get(), JXL_COLOR_PROFILE_TARGET_DATA, icc.data(), icc_sz) != JXL_DEC_SUCCESS) {
                    icc.clear();
                }
            }
        } else if (st == JXL_DEC_FRAME) {
            JxlFrameHeader fh{};
            if (JxlDecoderGetFrameHeader(dec.get(), &fh) == JXL_DEC_SUCCESS &&
                basic.have_animation == JXL_TRUE && basic.animation.tps_numerator > 0) {
                const double ms = (static_cast<double>(fh.duration) *
                                   static_cast<double>(basic.animation.tps_denominator) * 1000.0) /
                                  static_cast<double>(basic.animation.tps_numerator);
                current_delay_ms = (ms <= 10.0) ? 100u : static_cast<uint32_t>(std::lround(ms));
            } else {
                current_delay_ms = 100u;
            }
        } else if (st == JXL_DEC_NEED_IMAGE_OUT_BUFFER) {
            if (!got_basic) break;
            const size_t frame_bytes = static_cast<size_t>(basic.xsize) * static_cast<size_t>(basic.ysize) * 4;
            if (!frames.empty() && max_total_bytes > 0 && total_bytes + frame_bytes > max_total_bytes) {
                hit_budget = true;
                break;
            }
            size_t out_sz = 0;
            if (JxlDecoderImageOutBufferSize(dec.get(), &pixel_fmt, &out_sz) != JXL_DEC_SUCCESS ||
                out_sz > kMaxImageBytes) {
                break;
            }
            rgba.resize(out_sz);
            if (JxlDecoderSetImageOutBuffer(dec.get(), &pixel_fmt, rgba.data(), rgba.size()) != JXL_DEC_SUCCESS) {
                break;
            }
        } else if (st == JXL_DEC_FULL_IMAGE) {
            AnimationFrame af;
            af.image = rgba_to_pbgra_with_icc(
                rgba, static_cast<int>(basic.xsize), static_cast<int>(basic.ysize), basic.alpha_bits > 0, icc);
            if (af.image.empty()) {
                hit_budget = true;
                break;
            }
            af.delay_ms = current_delay_ms;
            total_bytes += af.image.byte_size();
            frames.push_back(std::move(af));
        } else {
            break;
        }
    }

    if (out_complete) *out_complete = !hit_budget;
    return frames;
}

} // namespace viewra
