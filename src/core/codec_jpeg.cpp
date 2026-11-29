#include "core/codec_jpeg.hpp"
#include "core/codec_wic.hpp"
#include "core/exif.hpp"
#include "core/image_ops.hpp"

#include <turbojpeg.h>

#include <algorithm>
#include <array>
#include <cstring>
#include <memory>

namespace viewra {
namespace {

struct TjDeleter {
    void operator()(tjhandle h) const noexcept { if (h) tjDestroy(h); }
};

struct TjBufDeleter {
    void operator()(unsigned char* p) const noexcept { if (p) tjFree(p); }
};

using UniqueTj = std::unique_ptr<void, TjDeleter>;

uint16_t read_be16(const uint8_t* p) noexcept {
    return static_cast<uint16_t>((static_cast<uint16_t>(p[0]) << 8) | p[1]);
}

void write_be16(uint8_t* p, uint16_t v) noexcept {
    p[0] = static_cast<uint8_t>((v >> 8) & 0xFF);
    p[1] = static_cast<uint8_t>(v & 0xFF);
}

// Replace or strip Orientation in JPEG APP1 Exif segment to 1 after physical DCT rotation.
void normalize_jpeg_exif_orientation_inplace(std::vector<uint8_t>& jpeg) {
    if (jpeg.size() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8) return;
    size_t pos = 2;
    while (pos + 4 <= jpeg.size()) {
        if (jpeg[pos] != 0xFF) break;
        while (pos < jpeg.size() && jpeg[pos] == 0xFF) ++pos;
        if (pos >= jpeg.size()) break;
        const uint8_t marker = jpeg[pos++];
        if (marker == 0xDA || marker == 0xD9) break; // SOS or EOI
        if (marker == 0x01 || (marker >= 0xD0 && marker <= 0xD7)) continue;
        if (pos + 2 > jpeg.size()) break;
        const uint16_t seg_len = read_be16(jpeg.data() + pos);
        if (seg_len < 2 || pos + seg_len > jpeg.size()) break;
        if (marker == 0xE1 && seg_len >= 16 && std::memcmp(jpeg.data() + pos + 2, "Exif\0\0", 6) == 0) {
            const size_t tiff_off = pos + 8;
            const size_t tiff_len = seg_len - 8;
            auto norm = normalize_exif_orientation_to_1(std::span<const uint8_t>(jpeg.data() + tiff_off, tiff_len));
            if (norm.size() == tiff_len) {
                std::memcpy(jpeg.data() + tiff_off, norm.data(), tiff_len);
            }
            return;
        }
        pos += seg_len;
    }
}

void inject_jpeg_metadata_segments(
    std::vector<uint8_t>& jpeg,
    std::span<const uint8_t> icc_profile,
    std::span<const uint8_t> exif_tiff
) {
    if (jpeg.size() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8) return;

    std::vector<uint8_t> segments;
    if (!exif_tiff.empty()) {
        auto norm = normalize_exif_orientation_to_1(exif_tiff);
        if (!norm.empty() && norm.size() + 8 <= 65535) {
            const size_t base = segments.size();
            const uint16_t seg_len = static_cast<uint16_t>(norm.size() + 8);
            segments.resize(base + 2 + seg_len);
            segments[base + 0] = 0xFF;
            segments[base + 1] = 0xE1;
            write_be16(segments.data() + base + 2, seg_len);
            std::memcpy(segments.data() + base + 4, "Exif\0\0", 6);
            std::memcpy(segments.data() + base + 10, norm.data(), norm.size());
        }
    }

    if (!icc_profile.empty()) {
        // Split ICC profile into standard 65519-byte APP2 "ICC_PROFILE\0" chunks (max 255 chunks)
        constexpr size_t kMaxChunk = 65533 - 14;
        const size_t num_chunks = (icc_profile.size() + kMaxChunk - 1) / kMaxChunk;
        if (num_chunks >= 1 && num_chunks <= 255) {
            for (size_t i = 0; i < num_chunks; ++i) {
                const size_t offset = i * kMaxChunk;
                const size_t chunk_len = std::min(kMaxChunk, icc_profile.size() - offset);
                const uint16_t seg_len = static_cast<uint16_t>(chunk_len + 16);
                const size_t base = segments.size();
                segments.resize(base + 2 + seg_len);
                segments[base + 0] = 0xFF;
                segments[base + 1] = 0xE2;
                write_be16(segments.data() + base + 2, seg_len);
                std::memcpy(segments.data() + base + 4, "ICC_PROFILE\0", 12);
                segments[base + 16] = static_cast<uint8_t>(i + 1);
                segments[base + 17] = static_cast<uint8_t>(num_chunks);
                std::memcpy(segments.data() + base + 18, icc_profile.data() + offset, chunk_len);
            }
        }
    }

    if (!segments.empty()) {
        const size_t insert_off = jpeg_app1_insert_offset(jpeg);
        jpeg.insert(jpeg.begin() + static_cast<std::ptrdiff_t>(insert_off), segments.begin(), segments.end());
    }
}

int orientation_to_tjxop(int orientation) noexcept {
    switch (orientation) {
        case 2: return TJXOP_HFLIP;
        case 3: return TJXOP_ROT180;
        case 4: return TJXOP_VFLIP;
        case 5: return TJXOP_TRANSPOSE;
        case 6: return TJXOP_ROT90;
        case 7: return TJXOP_TRANSVERSE;
        case 8: return TJXOP_ROT270;
        default: return TJXOP_NONE;
    }
}

} // namespace

std::vector<uint8_t> extract_jpeg_icc_profile(std::span<const uint8_t> jpeg_bytes) {
    if (jpeg_bytes.size() < 4 || jpeg_bytes[0] != 0xFF || jpeg_bytes[1] != 0xD8) {
        return {};
    }

    struct Chunk {
        bool present = false;
        std::span<const uint8_t> data;
    };
    std::array<Chunk, 256> chunks{};
    int total_chunks = 0;

    size_t pos = 2;
    while (pos + 4 <= jpeg_bytes.size()) {
        if (jpeg_bytes[pos] != 0xFF) break;
        while (pos < jpeg_bytes.size() && jpeg_bytes[pos] == 0xFF) ++pos;
        if (pos >= jpeg_bytes.size()) break;
        const uint8_t marker = jpeg_bytes[pos++];
        if (marker == 0xDA || marker == 0xD9) break;
        if (marker == 0x01 || (marker >= 0xD0 && marker <= 0xD7)) continue;
        if (pos + 2 > jpeg_bytes.size()) break;
        const uint16_t seg_len = read_be16(jpeg_bytes.data() + pos);
        if (seg_len < 2 || pos + seg_len > jpeg_bytes.size()) break;

        if (marker == 0xE2 && seg_len > 16 &&
            std::memcmp(jpeg_bytes.data() + pos + 2, "ICC_PROFILE\0", 12) == 0) {
            const uint8_t seq = jpeg_bytes[pos + 14];
            const uint8_t count = jpeg_bytes[pos + 15];
            if (seq >= 1 && count >= 1 && seq <= count) {
                total_chunks = count;
                chunks[seq].present = true;
                chunks[seq].data = jpeg_bytes.subspan(pos + 16, seg_len - 16);
            }
        }
        pos += seg_len;
    }

    if (total_chunks <= 0) return {};
    size_t total_size = 0;
    for (int i = 1; i <= total_chunks; ++i) {
        if (!chunks[i].present) return {};
        total_size += chunks[i].data.size();
        if (total_size > 16 * 1024 * 1024) return {};
    }

    std::vector<uint8_t> icc;
    icc.reserve(total_size);
    for (int i = 1; i <= total_chunks; ++i) {
        icc.insert(icc.end(), chunks[i].data.begin(), chunks[i].data.end());
    }
    return icc;
}

JpegDecodedInfo decode_jpeg_memory(std::span<const uint8_t> bytes, bool raw_straight_no_icc) {
    JpegDecodedInfo info;
    if (bytes.size() < 3 || bytes[0] != 0xFF || bytes[1] != 0xD8) {
        info.error = "Invalid JPEG header.";
        return info;
    }

    UniqueTj dec(tjInitDecompress());
    if (!dec) {
        info.fallback_to_wic = true;
        info.error = "Unable to initialize TurboJPEG decompressor.";
        return info;
    }

    int width = 0, height = 0, subsamp = 0, colorspace = 0;
    if (tjDecompressHeader3(dec.get(), bytes.data(), static_cast<unsigned long>(bytes.size()),
                            &width, &height, &subsamp, &colorspace) != 0) {
        info.fallback_to_wic = true;
        info.error = tjGetErrorStr2(dec.get());
        return info;
    }

    if (width <= 0 || height <= 0 || width > kMaxImageDimension || height > kMaxImageDimension ||
        static_cast<uint64_t>(width) * static_cast<uint64_t>(height) * 4ULL > kMaxImageBytes) {
        info.error = "JPEG dimensions exceed safe memory limits.";
        return info;
    }

    // TurboJPEG does not directly convert CMYK/YCCK to BGRA; let WIC handle CMYK JPEGs cleanly
    if (colorspace == TJCS_CMYK || colorspace == TJCS_YCCK) {
        info.fallback_to_wic = true;
        return info;
    }

    ImageBuffer buf = ImageBuffer::allocate(width, height, false);
    if (buf.empty()) {
        info.error = "Unable to allocate pixel buffer for JPEG image.";
        return info;
    }

    if (tjDecompress2(dec.get(), bytes.data(), static_cast<unsigned long>(bytes.size()),
                      buf.pixels.data(), width, buf.stride, height, TJPF_BGRA, TJFLAG_ACCURATEDCT) != 0) {
        info.fallback_to_wic = true;
        info.error = tjGetErrorStr2(dec.get());
        return info;
    }

    // Extract ICC profile and convert to sRGB via lcms2
    info.icc_profile = extract_jpeg_icc_profile(bytes);
    if (!raw_straight_no_icc && !info.icc_profile.empty()) {
        apply_icc_to_srgb(buf, info.icc_profile);
    }

    // Extract EXIF and apply orientation
    info.raw_exif_tiff = extract_jpeg_exif_raw(bytes);
    auto ex = extract_jpeg_exif(bytes);
    info.exif_info = std::move(ex.summary);
    if (ex.orientation >= 2 && ex.orientation <= 8) {
        buf = apply_exif_orientation(buf, ex.orientation);
    }

    info.color_mode = (colorspace == TJCS_GRAY) ? "Grayscale" : "RGB";
    info.image = std::move(buf);
    return info;
}

bool encode_jpeg_bytes(
    const ImageBuffer& img,
    int quality,
    std::span<const uint8_t> icc_profile,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error
) {
    if (img.empty()) {
        error = "No image data to save.";
        return false;
    }

    ImageBuffer flat_owned;
    const ImageBuffer* src = &img;
    if (img.has_alpha) {
        flat_owned = flatten_alpha_white(img);
        if (flat_owned.empty()) {
            error = "Failed to flatten alpha channel for JPEG.";
            return false;
        }
        src = &flat_owned;
    }

    UniqueTj enc(tjInitCompress());
    if (!enc) {
        error = "Unable to initialize TurboJPEG compressor.";
        return false;
    }

    const int q = std::clamp(quality, 1, 100);
    const int subsamp = (q >= 95) ? TJSAMP_444 : TJSAMP_420;
    unsigned char* raw_buf = nullptr;
    unsigned long raw_size = 0;

    if (tjCompress2(enc.get(), src->pixels.data(), src->width, src->stride, src->height,
                    TJPF_BGRA, &raw_buf, &raw_size, subsamp, q, TJFLAG_ACCURATEDCT) != 0 ||
        !raw_buf || raw_size == 0) {
        error = tjGetErrorStr2(enc.get());
        if (raw_buf) tjFree(raw_buf);
        return false;
    }
    std::unique_ptr<unsigned char, TjBufDeleter> guard(raw_buf);

    out_bytes.assign(raw_buf, raw_buf + raw_size);
    inject_jpeg_metadata_segments(out_bytes, icc_profile, exif_tiff);
    return true;
}

bool rotate_jpeg_lossless_dct(
    std::span<const uint8_t> bytes,
    int steps_cw,
    std::vector<uint8_t>& out_bytes,
    std::string& error,
    bool* out_used_dct
) {
    if (out_used_dct) *out_used_dct = false;
    const int steps = ((steps_cw % 4) + 4) % 4;
    if (steps == 0) {
        out_bytes.assign(bytes.begin(), bytes.end());
        return true;
    }

    // Compute desired physical transform combining existing EXIF orientation + requested rotation
    const auto ex = extract_jpeg_exif(bytes);
    const int desired_ori = rotate_orientation_tag(ex.orientation, steps);
    const int op = orientation_to_tjxop(desired_ori);

    UniqueTj xform(tjInitTransform());
    if (xform) {
        tjtransform t{};
        t.op = op;
        // TJXOPT_PERFECT refuses to crop edge pixels on non-MCU-aligned dimensions
        t.options = TJXOPT_PERFECT;

        unsigned char* dst_buf = nullptr;
        unsigned long dst_size = 0;
        if (tjTransform(xform.get(), bytes.data(), static_cast<unsigned long>(bytes.size()),
                        1, &dst_buf, &dst_size, &t, 0) == 0 &&
            dst_buf && dst_size > 0) {
            std::unique_ptr<unsigned char, TjBufDeleter> guard(dst_buf);
            out_bytes.assign(dst_buf, dst_buf + dst_size);
            normalize_jpeg_exif_orientation_inplace(out_bytes);
            if (out_used_dct) *out_used_dct = true;
            return true;
        }
        if (dst_buf) tjFree(dst_buf);
    }

    // Seamless fallback for non-MCU-aligned dimensions (zero pixel cropping, zero quality loss)
    return patch_jpeg_exif_orientation(bytes, steps, out_bytes, error);
}

} // namespace viewra
