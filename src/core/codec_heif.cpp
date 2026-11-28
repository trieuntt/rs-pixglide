#include "core/codec_heif.hpp"
#include "core/codec_wic.hpp"
#include "core/exif.hpp"
#include "core/image_ops.hpp"

#include <windows.h>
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

// Verify delay-loaded heif.dll + transitive codecs are present before invoking any delay-load thunk.
// Prevents unhandled Win32 SEH 0xC06D007E crash while keeping heif.dll unloaded for non-HEIF images.
bool ensure_heif_dll_loaded() noexcept {
    static const bool loaded = []() noexcept -> bool {
        HMODULE mod = ::LoadLibraryW(L"heif.dll");
        return mod != nullptr;
    }();
    return loaded;
}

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

void extract_handle_icc_and_exif(
    heif_image_handle* handle,
    std::vector<uint8_t>& out_icc,
    std::vector<uint8_t>& out_exif_tiff,
    std::vector<ExifEntry>* out_summary
) {
    const size_t icc_size = heif_image_handle_get_raw_color_profile_size(handle);
    if (icc_size > 0 && icc_size < 16 * 1024 * 1024) {
        out_icc.resize(icc_size);
        heif_error icc_err = heif_image_handle_get_raw_color_profile(handle, out_icc.data());
        if (icc_err.code != heif_error_Ok) {
            out_icc.clear();
        }
    }

    heif_item_id exif_id = 0;
    if (heif_image_handle_get_list_of_metadata_block_IDs(handle, "Exif", &exif_id, 1) == 1) {
        const size_t meta_size = heif_image_handle_get_metadata_size(handle, exif_id);
        if (meta_size > 4 && meta_size < 16 * 1024 * 1024) {
            std::vector<uint8_t> meta(meta_size);
            if (heif_image_handle_get_metadata(handle, exif_id, meta.data()).code == heif_error_Ok) {
                uint32_t tiff_skip = (static_cast<uint32_t>(meta[0]) << 24) |
                                     (static_cast<uint32_t>(meta[1]) << 16) |
                                     (static_cast<uint32_t>(meta[2]) << 8) |
                                     static_cast<uint32_t>(meta[3]);
                const size_t tiff_off = 4 + static_cast<size_t>(tiff_skip);
                if (tiff_off < meta.size()) {
                    auto tiff_span = std::span<const uint8_t>(meta).subspan(tiff_off);
                    out_exif_tiff.assign(tiff_span.begin(), tiff_span.end());
                    if (out_summary) {
                        auto parsed = parse_exif_tiff(tiff_span);
                        *out_summary = std::move(parsed.summary);
                    }
                }
            }
        }
    }
}

} // namespace

bool is_heif_decoder_ready() {
    if (!ensure_heif_dll_loaded()) return false;
    return heif_get_version_number() >= 0x01000000u &&
           heif_have_decoder_for_format(heif_compression_HEVC) != 0;
}

void extract_heif_metadata_only(
    std::span<const uint8_t> bytes,
    std::vector<uint8_t>& out_icc,
    std::vector<uint8_t>& out_exif_tiff
) {
    out_icc.clear();
    out_exif_tiff.clear();
    if (bytes.empty() || !ensure_heif_dll_loaded()) return;

    std::unique_ptr<heif_context, HeifCtxDeleter> ctx(heif_context_alloc());
    if (!ctx) return;
    if (heif_context_read_from_memory_without_copy(ctx.get(), bytes.data(), bytes.size(), nullptr).code != heif_error_Ok) {
        return;
    }
    heif_image_handle* raw_handle = nullptr;
    if (heif_context_get_primary_image_handle(ctx.get(), &raw_handle).code != heif_error_Ok || !raw_handle) {
        return;
    }
    std::unique_ptr<heif_image_handle, HeifHandleDeleter> handle(raw_handle);
    extract_handle_icc_and_exif(handle.get(), out_icc, out_exif_tiff, nullptr);
}

HeifDecodedInfo decode_heif_memory(std::span<const uint8_t> bytes, std::wstring_view ext_hint) {
    HeifDecodedInfo info;
    if (bytes.empty()) {
        info.error = "Unable to open HEIF/AVIF image: file is empty.";
        return info;
    }
    if (!ensure_heif_dll_loaded()) {
        info.error = "Unable to open HEIF/AVIF image: heif.dll codec library is missing.";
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

    const int handle_w = heif_image_handle_get_width(handle.get());
    const int handle_h = heif_image_handle_get_height(handle.get());
    if (handle_w <= 0 || handle_h <= 0 || handle_w > kMaxImageDimension || handle_h > kMaxImageDimension ||
        static_cast<uint64_t>(handle_w) * static_cast<uint64_t>(handle_h) * 4ULL > kMaxImageBytes) {
        info.error = "HEIF/AVIF image dimensions exceed safe memory limits.";
        return info;
    }

    extract_handle_icc_and_exif(handle.get(), info.icc_profile, info.raw_exif_tiff, &info.exif_info);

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
    if (!src_data || w <= 0 || h <= 0 || src_stride < w * (has_alpha ? 4 : 3)) {
        info.error = "Decoded HEIF image has invalid dimensions.";
        return info;
    }

    ImageBuffer buf = ImageBuffer::allocate(w, h, has_alpha);
    if (buf.empty()) {
        info.error = "Unable to allocate pixel buffer for HEIF/AVIF image.";
        return info;
    }

    if (has_alpha) {
        bool any_translucent = false;
        for (int y = 0; y < h; ++y) {
            const uint8_t* srow = src_data + static_cast<size_t>(y) * src_stride;
            uint8_t* drow = buf.pixels.data() + static_cast<size_t>(y) * buf.stride;
            for (int x = 0; x < w; ++x) {
                drow[x * 4 + 0] = srow[x * 4 + 2]; // B
                drow[x * 4 + 1] = srow[x * 4 + 1]; // G
                drow[x * 4 + 2] = srow[x * 4 + 0]; // R
                const uint8_t a = srow[x * 4 + 3];
                drow[x * 4 + 3] = a;
                if (a < 255) any_translucent = true;
            }
        }
        if (heif_image_is_premultiplied_alpha(himg.get())) {
            buf.has_alpha = any_translucent;
        } else {
            premultiply_bgra_inplace(buf);
        }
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
