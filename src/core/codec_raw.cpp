#include "core/codec_raw.hpp"
#include "core/codec_jpeg.hpp"
#include "core/image_ops.hpp"

#include <windows.h>
#include <libraw/libraw.h>

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <memory>

namespace viewra {
namespace {

bool ensure_raw_dll_loaded() noexcept {
    static const bool loaded = []() noexcept -> bool {
        HMODULE mod = ::LoadLibraryW(L"raw_r.dll");
        return mod != nullptr;
    }();
    return loaded;
}

std::string format_raw_ext_name(std::wstring_view ext_hint) {
    std::string s;
    for (wchar_t ch : ext_hint) {
        if (ch == L'.') continue;
        if (ch >= L'a' && ch <= L'z') s.push_back(static_cast<char>(ch - L'a' + L'A'));
        else if (ch < 128) s.push_back(static_cast<char>(ch));
    }
    return s.empty() ? "RAW" : s;
}

std::vector<ExifEntry> build_raw_exif_summary(const LibRaw& raw) {
    std::vector<ExifEntry> entries;
    const auto& id = raw.imgdata.idata;
    const auto& ot = raw.imgdata.other;
    const auto& ln = raw.imgdata.lens;

    std::string camera;
    if (id.make[0] != '\0') camera = id.make;
    if (id.model[0] != '\0') {
        std::string model = id.model;
        if (!camera.empty() && model.find(camera) == std::string::npos) {
            camera += " " + model;
        } else {
            camera = std::move(model);
        }
    }
    if (!camera.empty()) entries.push_back({"Camera", camera});
    if (ln.Lens[0] != '\0') entries.push_back({"Lens", ln.Lens});

    if (ot.timestamp > 0) {
        std::time_t tt = static_cast<std::time_t>(ot.timestamp);
        std::tm tm_local{};
        if (::localtime_s(&tm_local, &tt) == 0) {
            char buf[64]{};
            if (std::strftime(buf, sizeof(buf), "%Y:%m:%d %H:%M:%S", &tm_local) > 0) {
                entries.push_back({"Date Taken", buf});
            }
        }
    }

    char buf[64]{};
    if (ot.focal_len > 0.0f) {
        std::snprintf(buf, sizeof(buf), "%.1f mm", ot.focal_len);
        entries.push_back({"Focal Length", buf});
    }
    if (ot.aperture > 0.0f) {
        std::snprintf(buf, sizeof(buf), "f/%.1f", ot.aperture);
        entries.push_back({"Aperture", buf});
    }
    if (ot.shutter > 0.0f) {
        if (ot.shutter >= 1.0f) {
            std::snprintf(buf, sizeof(buf), "%.1f s", ot.shutter);
        } else {
            const int denom = std::max(1, static_cast<int>(std::lround(1.0 / static_cast<double>(ot.shutter))));
            std::snprintf(buf, sizeof(buf), "1/%d s", denom);
        }
        entries.push_back({"Exposure Time", buf});
    }
    if (ot.iso_speed > 0.0f) {
        std::snprintf(buf, sizeof(buf), "ISO %d", static_cast<int>(std::lround(ot.iso_speed)));
        entries.push_back({"ISO", buf});
    }

    if (raw.imgdata.sizes.raw_width > 0 && raw.imgdata.sizes.raw_height > 0) {
        std::snprintf(buf, sizeof(buf), "%u × %u px",
                      static_cast<unsigned>(raw.imgdata.sizes.raw_width),
                      static_cast<unsigned>(raw.imgdata.sizes.raw_height));
        entries.push_back({"RAW Sensor", buf});
    }
    return entries;
}

int libraw_flip_to_rot_steps(int flip) noexcept {
    // LibRaw sizes.flip values: 0=0°, 3=180°, 5=90° CCW (270° CW), 6=90° CW
    switch (flip) {
        case 6: return 1;
        case 3: return 2;
        case 5: return 3;
        default: return 0;
    }
}

} // namespace

bool is_raw_decoder_ready() {
    if (!ensure_raw_dll_loaded()) return false;
    return LibRaw::versionNumber() > 0;
}

bool is_raw_extension(std::wstring_view lower_ext) noexcept {
    return lower_ext == L".dng" || lower_ext == L".cr2" || lower_ext == L".cr3" ||
           lower_ext == L".nef" || lower_ext == L".arw" || lower_ext == L".raf" ||
           lower_ext == L".orf" || lower_ext == L".rw2" || lower_ext == L".pef" ||
           lower_ext == L".srw";
}

RawDecodedInfo decode_raw_memory(std::span<const uint8_t> bytes, std::wstring_view ext_hint) {
    RawDecodedInfo info;
    info.image_format = format_raw_ext_name(ext_hint);
    if (bytes.empty()) {
        info.error = "Unable to open RAW image: file is empty.";
        return info;
    }
    if (!ensure_raw_dll_loaded()) {
        info.error = "Unable to open RAW image: raw_r.dll codec library is missing.";
        return info;
    }

    auto raw = std::make_unique<LibRaw>();
    int ret = raw->open_buffer(bytes.data(), bytes.size());
    if (ret != LIBRAW_SUCCESS) {
        info.error = std::string("Unable to open RAW image: ") + libraw_strerror(ret);
        return info;
    }

    info.exif_info = build_raw_exif_summary(*raw);
    const int raw_w = static_cast<int>(raw->imgdata.sizes.width);
    const int raw_h = static_cast<int>(raw->imgdata.sizes.height);

    // 1. Fast path: use embedded high-res JPEG preview if it covers >=50% of sensor width or >=1600px
    if (raw->unpack_thumb() == LIBRAW_SUCCESS &&
        raw->imgdata.thumbnail.tformat == LIBRAW_THUMBNAIL_JPEG &&
        raw->imgdata.thumbnail.thumb && raw->imgdata.thumbnail.tlength > 128) {
        const int tw = static_cast<int>(raw->imgdata.thumbnail.twidth);
        const int th = static_cast<int>(raw->imgdata.thumbnail.theight);
        const int t_long = std::max(tw, th);
        const int r_long = std::max(raw_w, raw_h);
        if (t_long >= 1600 || (r_long > 0 && t_long * 2 >= r_long) || (tw == 0 && raw->imgdata.thumbnail.tlength >= 120 * 1024)) {
            auto jdec = decode_jpeg_memory(
                std::span<const uint8_t>(
                    reinterpret_cast<const uint8_t*>(raw->imgdata.thumbnail.thumb),
                    static_cast<size_t>(raw->imgdata.thumbnail.tlength)));
            if (!jdec.image.empty() && jdec.error.empty()) {
                // Only apply LibRaw flip if the embedded JPEG did not carry its own EXIF orientation
                const int j_long = std::max(jdec.image.width, jdec.image.height);
                if (j_long >= 1200 || (r_long > 0 && j_long * 2 >= r_long)) {
                    if (jdec.raw_exif_tiff.empty()) {
                        const int rot = libraw_flip_to_rot_steps(raw->imgdata.sizes.flip);
                        if (rot != 0) jdec.image = rotate_buffer_90(jdec.image, rot);
                    }
                    info.image = std::move(jdec.image);
                    info.color_mode = "RGB";
                    return info;
                }
            }
        }
    }

    // 2. Full RAW sensor demosaic fallback (camera white balance, sRGB output, 8-bit)
    raw->imgdata.params.use_camera_wb = 1;
    raw->imgdata.params.use_auto_wb = 0;
    raw->imgdata.params.output_bps = 8;
    raw->imgdata.params.output_color = 1; // sRGB
    raw->imgdata.params.user_qual = 2;    // PPG fast high-quality demosaic

    ret = raw->unpack();
    if (ret != LIBRAW_SUCCESS) {
        info.error = std::string("Unable to unpack RAW sensor data: ") + libraw_strerror(ret);
        return info;
    }
    ret = raw->dcraw_process();
    if (ret != LIBRAW_SUCCESS) {
        info.error = std::string("Unable to demosaic RAW image: ") + libraw_strerror(ret);
        return info;
    }

    int errcode = 0;
    libraw_processed_image_t* mem = raw->dcraw_make_mem_image(&errcode);
    if (!mem || errcode != LIBRAW_SUCCESS) {
        if (mem) LibRaw::dcraw_clear_mem(mem);
        info.error = std::string("Unable to finalize RAW image: ") + libraw_strerror(errcode);
        return info;
    }

    struct MemGuard {
        libraw_processed_image_t* p;
        ~MemGuard() { if (p) LibRaw::dcraw_clear_mem(p); }
    } guard{mem};

    if (mem->type != LIBRAW_IMAGE_BITMAP || mem->bits != 8 || mem->width == 0 || mem->height == 0) {
        info.error = "Unsupported processed RAW bitmap format.";
        return info;
    }

    ImageBuffer buf = ImageBuffer::allocate(static_cast<int>(mem->width), static_cast<int>(mem->height), false);
    if (buf.empty()) {
        info.error = "RAW image dimensions exceed safe memory limits.";
        return info;
    }

    const size_t total = static_cast<size_t>(mem->width) * static_cast<size_t>(mem->height);
    if (mem->colors == 3 && mem->data_size >= total * 3) {
        const uint8_t* src = mem->data;
        uint8_t* dst = buf.pixels.data();
        for (size_t i = 0; i < total; ++i) {
            dst[i * 4 + 0] = src[i * 3 + 2]; // B
            dst[i * 4 + 1] = src[i * 3 + 1]; // G
            dst[i * 4 + 2] = src[i * 3 + 0]; // R
            dst[i * 4 + 3] = 255;
        }
    } else if (mem->colors == 1 && mem->data_size >= total) {
        const uint8_t* src = mem->data;
        uint8_t* dst = buf.pixels.data();
        for (size_t i = 0; i < total; ++i) {
            const uint8_t v = src[i];
            dst[i * 4 + 0] = v;
            dst[i * 4 + 1] = v;
            dst[i * 4 + 2] = v;
            dst[i * 4 + 3] = 255;
        }
        info.color_mode = "Grayscale";
    } else {
        info.error = "Unexpected RAW channel count.";
        return info;
    }

    info.image = std::move(buf);
    return info;
}

} // namespace viewra
