#include "core/codec_heif.hpp"
#include "core/codec_wic.hpp"
#include "core/exif.hpp"
#include "core/image_ops.hpp"

#include <libheif/heif.h>

#include <algorithm>
#include <cstring>
#include <memory>

namespace viewra {
namespace {

struct HeifCtxDeleter {
    void operator()(heif_context* p) const noexcept { if (p) heif_context_free(p); }
};
struct HeifHandleDeleter {
    void operator()(heif_image_handle* p) const noexcept { if (p) heif_image_handle_release(p); }
};
struct HeifImgDeleter {
    void operator()(heif_image* p) const noexcept { if (p) heif_image_release(p); }
};

std::string detect_heif_brand_name(std::span<const uint8_t> bytes, std::wstring_view ext_hint) {
    if (bytes.size() >= 12 && std::memcmp(bytes.data() + 4, "ftyp", 4) == 0) {
        if (std::memcmp(bytes.data() + 8, "avif", 4) == 0 || std::memcmp(bytes.data() + 8, "avis", 4) == 0) {
            return "AVIF";
        }
        if (std::memcmp(bytes.data() + 8, "heic", 4) == 0 || std::memcmp(bytes.data() + 8, "heix", 4) == 0) {
            return "HEIC";
        }
    }
    auto lower = to_lower_ascii(ext_hint);
    if (lower == L".avif") return "AVIF";
    if (lower == L".heic") return "HEIC";
    return "HEIF";
}

} // namespace

bool is_heif_decoder_ready() {
    return heif_get_version_number() >= 0x01000000u &&
           heif_have_decoder_for_format(heif_compression_HEVC) != 0;
}

HeifDecodedInfo decode_heif_memory(std::span<const uint8_t> bytes, std::wstring_view ext_hint) {
    HeifDecodedInfo info;
    if (bytes.empty()) {
        info.error = "Unable to open HEIF/AVIF image: file is empty.";
        return info;
    }

    std::unique_ptr<heif_context, HeifCtxDeleter> ctx(heif_context_alloc());
    if (!ctx) {
        info.error = "Unable to allocate HEIF decoder context.";
        return info;
    }

    heif_error err = heif_context_read_from_memory_without_copy(ctx.get(), bytes.data(), bytes.size(), nullptr);
    if (err.code != heif_error_Ok) {
        info.error = std::string("Unable to open HEIF/AVIF image: ") + (err.message ? err.message : "invalid file");
        return info;
    }

    heif_image_handle* raw_handle = nullptr;
    err = heif_context_get_primary_image_handle(ctx.get(), &raw_handle);
    if (err.code != heif_error_Ok || !raw_handle) {
        info.error = std::string("Unable to read primary HEIF image: ") + (err.message ? err.message : "error");
        return info;
    }
    std::unique_ptr<heif_image_handle, HeifHandleDeleter> handle(raw_handle);

    // Extract ICC color profile if embedded
    const size_t icc_size = heif_image_handle_get_raw_color_profile_size(handle.get());
    if (icc_size > 0 && icc_size < 16 * 1024 * 1024) {
        info.icc_profile.resize(icc_size);
        heif_error icc_err = heif_image_handle_get_raw_color_profile(handle.get(), info.icc_profile.data());
        if (icc_err.code != heif_error_Ok) {
            info.icc_profile.clear();
        }
    }

    // Extract EXIF metadata block (ISO/IEC 23008-12 prefixes TIFF data with 4-byte BE offset)
    heif_item_id exif_id = 0;
    if (heif_image_handle_get_list_of_metadata_block_IDs(handle.get(), "Exif", &exif_id, 1) == 1) {
        const size_t meta_size = heif_image_handle_get_metadata_size(handle.get(), exif_id);
        if (meta_size > 4 && meta_size < 16 * 1024 * 1024) {
            std::vector<uint8_t> meta(meta_size);
            if (heif_image_handle_get_metadata(handle.get(), exif_id, meta.data()).code == heif_error_Ok) {
                uint32_t tiff_skip = (static_cast<uint32_t>(meta[0]) << 24) |
                                     (static_cast<uint32_t>(meta[1]) << 16) |
                                     (static_cast<uint32_t>(meta[2]) << 8) |
                                     static_cast<uint32_t>(meta[3]);
                const size_t tiff_off = 4 + static_cast<size_t>(tiff_skip);
                if (tiff_off < meta.size()) {
                    auto tiff_span = std::span<const uint8_t>(meta).subspan(tiff_off);
                    info.raw_exif_tiff.assign(tiff_span.begin(), tiff_span.end());
                    auto parsed = parse_exif_tiff(tiff_span);
                    info.exif_info = std::move(parsed.summary);
                }
            }
        }
    }

    const bool has_alpha = heif_image_handle_has_alpha_channel(handle.get()) != 0;
    heif_image* raw_img = nullptr;
    err = heif_decode_image(
        handle.get(),
        &raw_img,
        heif_colorspace_RGB,
        has_alpha ? heif_chroma_interleaved_RGBA : heif_chroma_interleaved_RGB,
        nullptr
    );
    if (err.code != heif_error_Ok || !raw_img) {
        info.error = std::string("Unable to decode HEIF/AVIF pixels: ") + (err.message ? err.message : "codec error");
        return info;
    }
    std::unique_ptr<heif_image, HeifImgDeleter> himg(raw_img);

    int src_stride = 0;
    const uint8_t* src_data = heif_image_get_plane_readonly(himg.get(), heif_channel_interleaved, &src_stride);
    const int w = heif_image_get_width(himg.get(), heif_channel_interleaved);
    const int h = heif_image_get_height(himg.get(), heif_channel_interleaved);
    if (!src_data || w <= 0 || h <= 0) {
        info.error = "Decoded HEIF image has invalid dimensions.";
        return info;
    }

    ImageBuffer buf = ImageBuffer::allocate(w, h, has_alpha);
    if (has_alpha) {
        for (int y = 0; y < h; ++y) {
            const uint8_t* srow = src_data + static_cast<size_t>(y) * src_stride;
            uint8_t* drow = buf.pixels.data() + static_cast<size_t>(y) * buf.stride;
            for (int x = 0; x < w; ++x) {
                drow[x * 4 + 0] = srow[x * 4 + 2]; // B
                drow[x * 4 + 1] = srow[x * 4 + 1]; // G
                drow[x * 4 + 2] = srow[x * 4 + 0]; // R
                drow[x * 4 + 3] = srow[x * 4 + 3]; // A
            }
        }
        premultiply_bgra_inplace(buf);
    } else {
        for (int y = 0; y < h; ++y) {
            const uint8_t* srow = src_data + static_cast<size_t>(y) * src_stride;
            uint8_t* drow = buf.pixels.data() + static_cast<size_t>(y) * buf.stride;
            for (int x = 0; x < w; ++x) {
                drow[x * 4 + 0] = srow[x * 3 + 2]; // B
                drow[x * 4 + 1] = srow[x * 3 + 1]; // G
                drow[x * 4 + 2] = srow[x * 3 + 0]; // R
                drow[x * 4 + 3] = 255;
            }
        }
    }

    if (!info.icc_profile.empty()) {
        apply_icc_to_srgb(buf, info.icc_profile);
    }

    info.image_format = detect_heif_brand_name(bytes, ext_hint);
    info.color_mode = buf.has_alpha ? "RGBA" : "RGB";
    info.image = std::move(buf);
    return info;
}

} // namespace viewra
